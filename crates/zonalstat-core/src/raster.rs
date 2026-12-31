use crate::remote::{Remote, Source};
use anyhow::{Result, bail, ensure};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
use tiff::{
    decoder::{ChunkType, Decoder, DecodingResult as D},
    tags::Tag::*,
};

#[derive(PartialEq)]
pub(crate) struct Grid {
    pub w: u32,
    pub h: u32,
    pub x: f64,
    pub y: f64,
    pub dx: f64,
    pub dy: f64,
    keys: Vec<u16>,
    params: Vec<f64>,
}
struct Lerc {
    offset: Vec<u64>,
    size: Vec<u64>,
    codec: u32,
}
pub struct Raster {
    dec: Decoder<Box<dyn Source>>,
    lerc: Option<Lerc>,
    nodata: Option<f64>,
    pub(crate) grid: Grid,
    pub(crate) bw: u32,
    pub(crate) bh: u32,
    cached: Option<u32>,
    data: Vec<f64>,
}
impl Raster {
    pub fn open(path: &str) -> Result<Self> {
        let src: Box<dyn Source> = if path.starts_with("https://") || path.starts_with("http://") {
            Box::new(Remote::open(path)?)
        } else {
            Box::new(File::open(path)?)
        };
        let mut dec = Decoder::new(src)?;
        ensure!(
            dec.find_tag_unsigned::<u32>(SamplesPerPixel)?.unwrap_or(1) == 1
                && dec.get_tag_u32(PhotometricInterpretation)? == 1,
            "expected one BlackIsZero band"
        );
        let (w, h) = dec.dimensions()?;
        let (bw, bh) = dec.chunk_dimensions();
        ensure!(
            bw > 0 && bh > 0 && bw as u64 * bh as u64 <= 32 * 1024 * 1024,
            "unsupported block dimensions"
        );
        ensure!(
            dec.find_tag(ModelTransformationTag)?.is_none()
                && dec.find_tag_unsigned::<u32>(Orientation)?.unwrap_or(1) == 1,
            "expected north-up raster"
        );
        let s = dec.get_tag_f64_vec(ModelPixelScaleTag)?;
        let t = dec.get_tag_f64_vec(ModelTiepointTag)?;
        ensure!(
            s.len() >= 2
                && t.len() == 6
                && s[0] > 0.
                && s[1] > 0.
                && s.iter().chain(&t).all(|v| v.is_finite()),
            "invalid geotransform"
        );
        let keys = dec
            .find_tag_unsigned_vec::<u16>(GeoKeyDirectoryTag)?
            .unwrap_or_default();
        let point = if keys
            .get(4..)
            .unwrap_or_default()
            .as_chunks::<4>()
            .0
            .contains(&[1025, 0, 1, 2])
        {
            0.5
        } else {
            0.0
        };
        let params = dec
            .find_tag(GeoDoubleParamsTag)?
            .map(|v| v.into_f64_vec())
            .transpose()?
            .unwrap_or_default();
        let grid = Grid {
            w,
            h,
            x: t[3] - (t[0] + point) * s[0],
            y: t[4] + (t[1] + point) * s[1],
            dx: s[0],
            dy: s[1],
            keys,
            params,
        };
        let nodata = dec
            .find_tag(GdalNodata)?
            .map(|v| {
                Ok::<_, anyhow::Error>(
                    v.into_string()?
                        .trim_matches(char::from(0))
                        .trim()
                        .parse::<f64>()?,
                )
            })
            .transpose()?;
        let nodata = if dec.find_tag_unsigned::<u32>(SampleFormat)? == Some(3)
            && dec.find_tag_unsigned::<u32>(BitsPerSample)? == Some(32)
        {
            nodata.map(|v| v as f32 as f64)
        } else {
            nodata
        };
        let lerc = if dec.find_tag_unsigned::<u32>(Compression)? == Some(34887) {
            let (a, b) = match dec.get_chunk_type() {
                ChunkType::Tile => (TileOffsets, TileByteCounts),
                ChunkType::Strip => (StripOffsets, StripByteCounts),
            };
            let codec = dec
                .find_tag_unsigned_vec::<u32>(Unknown(50674))?
                .and_then(|v| v.get(1).copied())
                .unwrap_or(0);
            Some(Lerc {
                offset: dec.get_tag_u64_vec(a)?,
                size: dec.get_tag_u64_vec(b)?,
                codec,
            })
        } else {
            None
        };
        Ok(Self {
            dec,
            lerc,
            grid,
            nodata,
            bw,
            bh,
            cached: None,
            data: vec![],
        })
    }
    pub(crate) fn block(&mut self, x: u32, y: u32) -> Result<&[f64]> {
        let i = y / self.bh * self.grid.w.div_ceil(self.bw) + x / self.bw;
        if self.cached != Some(i) {
            let (w, h) = self.dec.chunk_data_dimensions(i);
            let mut data = if let Some(l) = &self.lerc {
                let n = l.size[i as usize];
                ensure!(n <= 256 << 20, "oversized LERC block");
                let src = self.dec.inner();
                src.seek(SeekFrom::Start(l.offset[i as usize]))?;
                let mut raw = vec![0; n as usize];
                src.read_exact(&mut raw)?;
                let mut unpacked = Vec::new();
                match l.codec {
                    0 => unpacked = raw,
                    1 => {
                        flate2::read::ZlibDecoder::new(&raw[..])
                            .take(256 << 20)
                            .read_to_end(&mut unpacked)?;
                    }
                    2 => {
                        zstd::Decoder::new(&raw[..])?
                            .take(256 << 20)
                            .read_to_end(&mut unpacked)?;
                    }
                    _ => bail!("unknown LERC wrapper"),
                }
                let info = lerc_reader::get_blob_info(&unpacked)?;
                ensure!(
                    info.width as u32 == self.bw
                        && [h, self.bh].contains(&(info.height as u32))
                        && info.depth == 1,
                    "unexpected LERC shape"
                );
                let a = lerc_reader::decode_ndarray_f64(&unpacked)?;
                let mask = lerc_reader::decode_mask_ndarray(&unpacked)?;
                let mut out = Vec::with_capacity(w as usize * h as usize);
                for j in 0..h as usize {
                    for k in j * self.bw as usize..j * self.bw as usize + w as usize {
                        out.push(
                            if mask.as_ref().is_some_and(|m| m.as_slice().unwrap()[k] == 0) {
                                f64::NAN
                            } else {
                                a.as_slice().unwrap()[k]
                            },
                        );
                    }
                }
                out
            } else {
                macro_rules! convert {
                    ($v:expr) => {
                        $v.into_iter().map(|x| x as f64).collect()
                    };
                }
                match self.dec.read_chunk(i)? {
                    D::U8(v) => convert!(v),
                    D::I8(v) => convert!(v),
                    D::U16(v) => convert!(v),
                    D::I16(v) => convert!(v),
                    D::U32(v) => convert!(v),
                    D::I32(v) => convert!(v),
                    D::U64(v) => convert!(v),
                    D::I64(v) => convert!(v),
                    D::F32(v) => convert!(v),
                    D::F64(v) => v,
                    D::F16(v) => v.into_iter().map(|x| x.to_f64()).collect(),
                }
            };
            ensure!(
                data.len() == w as usize * h as usize,
                "invalid decoded block length"
            );
            if let Some(nd) = self.nodata {
                for v in &mut data {
                    if *v == nd {
                        *v = f64::NAN
                    }
                }
            }
            self.data = data;
            self.cached = Some(i);
        }
        Ok(&self.data)
    }
}
