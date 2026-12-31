//! Streaming, planar fractional zonal statistics.
mod geometry;
mod raster;
mod remote;
use anyhow::{Result, bail, ensure};
pub use geometry::Zone;
use parquet::{
    file::reader::{FileReader, SerializedFileReader},
    record::Field,
    schema::types::Type,
};
pub use raster::Raster;
use std::{collections::BTreeMap, fs::File};

/// Return (sum of weights, weighted sum). Both spans must be finite.
#[inline]
pub fn reduce(values: &[f64], weights: &[f64]) -> (f64, f64) {
    assert_eq!(values.len(), weights.len());
    let mut mass = [0.; 8];
    let mut sums = [0.; 8];
    let (xs, xt) = values.as_chunks::<8>();
    let (ws, wt) = weights.as_chunks::<8>();
    for (x, w) in xs.iter().zip(ws) {
        for j in 0..8 {
            mass[j] += w[j];
            #[cfg(any(target_feature = "fma", target_arch = "aarch64"))]
            {
                sums[j] = x[j].mul_add(w[j], sums[j]);
            }
            #[cfg(not(any(target_feature = "fma", target_arch = "aarch64")))]
            {
                sums[j] += x[j] * w[j];
            }
        }
    }
    let fold = |a: [f64; 8]| ((a[0] + a[4]) + (a[2] + a[6])) + ((a[1] + a[5]) + (a[3] + a[7]));
    let mut m = fold(mass);
    let mut s = fold(sums);
    for (&x, &w) in xt.iter().zip(wt) {
        m += w;
        s += x * w
    }
    (m, s)
}

#[derive(PartialEq)]
struct Value(f64);
impl Eq for Value {}
impl PartialOrd for Value {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Value {
    fn cmp(&self, rhs: &Self) -> std::cmp::Ordering {
        self.0.partial_cmp(&rhs.0).unwrap()
    }
}
#[derive(Default)]
pub struct Stats {
    mass: f64,
    sum: f64,
    center: f64,
    m2: f64,
    bins: Option<BTreeMap<Value, f64>>,
}
impl Stats {
    pub fn weight(&self) -> f64 {
        self.mass
    }
    pub fn sum(&self) -> f64 {
        self.sum
    }
    pub fn mean(&self) -> Option<f64> {
        (self.mass > 0.).then(|| self.sum / self.mass)
    }
    pub fn variance(&self) -> Option<f64> {
        (self.mass > 0.).then(|| (self.m2 / self.mass).max(0.))
    }
    pub fn histogram(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.bins.iter().flatten().map(|(x, w)| (x.0, *w))
    }
    pub fn quantile(&self, q: f64) -> Option<f64> {
        if !(0.0..=1.0).contains(&q) {
            return None;
        }
        let mut seen = 0.;
        let mut last = None;
        for (v, w) in self.histogram() {
            seen += w;
            last = Some(v);
            if seen >= q * self.mass {
                break;
            }
        }
        last
    }
    fn update(&mut self, x: &[f64], w: &[f64]) {
        let (m, s) = reduce(x, w);
        if m == 0. {
            return;
        }
        let center = s / m;
        let mut squares = [0.; 8];
        for (i, (&v, &weight)) in x.iter().zip(w).enumerate() {
            let d = v - center;
            squares[i % 8] += weight * d * d;
        }
        let delta = center - self.center;
        let mass = self.mass + m;
        self.m2 += squares.iter().sum::<f64>() + delta * delta * (self.mass / mass) * m;
        self.center += delta * (m / mass);
        self.mass = mass;
        self.sum += s;
        if let Some(bins) = &mut self.bins {
            for (&v, &weight) in x.iter().zip(w) {
                if weight > 0. {
                    *bins.entry(Value(v)).or_default() += weight
                }
            }
        }
    }
}
impl Raster {
    pub fn zone(&self, wkb: &[u8]) -> Result<Zone> {
        Zone::parse(&self.grid, wkb)
    }
    /// Accumulate valid pixel contributions, optionally multiplied by a second grid.
    pub fn extract(
        &mut self,
        wkb: &[u8],
        mut population: Option<&mut Raster>,
        distribution: bool,
    ) -> Result<Stats> {
        if let Some(p) = &population {
            ensure!(self.grid == p.grid, "raster grids or geokeys differ")
        }
        let z = self.zone(wkb)?;
        let [x0, y0, x1, y1] = z.bounds;
        let mut stats = Stats {
            bins: distribution.then(BTreeMap::new),
            ..Stats::default()
        };
        if x0 >= x1 || y0 >= y1 {
            return Ok(stats);
        }
        let (bw, bh) = (self.bw, self.bh);
        let len = bw.min(x1 - x0) as usize;
        let mut weights = vec![0.; len];
        let mut clean = vec![0.; len];
        let mut sweep = geometry::Sweep::new(&z);
        for by in (y0 / bh * bh..y1).step_by(bh as usize) {
            for bx in (x0 / bw * bw..x1).step_by(bw as usize) {
                let stride = bw.min(self.grid.w - bx);
                let mut left = x0.max(bx);
                let right = (bx + stride).min(x1);
                while left < right {
                    let n = population
                        .as_ref()
                        .map_or(right - left, |p| (right - left).min(p.bw - left % p.bw))
                        as usize;
                    let w = &mut weights[..n];
                    let mut block = None;
                    sweep.restart(&z);
                    for y in by.max(y0)..by.saturating_add(bh).min(y1) {
                        sweep.coverage(left, y, w);
                        if !w.iter().any(|&v| v > 0.) {
                            continue;
                        }
                        if block.is_none() {
                            block = Some(self.block(bx, by)?)
                        }
                        let start = ((y - by) * stride + left - bx) as usize;
                        let row = &block.unwrap()[start..start + n];
                        let values = &mut clean[..n];
                        for ((v, weight), &sample) in values.iter_mut().zip(w.iter_mut()).zip(row) {
                            if sample.is_finite() {
                                *v = sample
                            } else {
                                *weight = 0.;
                                *v = 0.
                            }
                        }
                        if let Some(p) = population.as_deref_mut() {
                            let width = p.bw.min(p.grid.w - left / p.bw * p.bw);
                            let offset = ((y % p.bh) * width + left % p.bw) as usize;
                            let pop = p.block(left, y)?;
                            for (weight, &count) in w.iter_mut().zip(&pop[offset..offset + n]) {
                                if !count.is_finite() {
                                    *weight = 0.
                                } else if *weight > 0. {
                                    ensure!(count >= 0., "negative population");
                                    *weight *= count
                                }
                            }
                        }
                        stats.update(values, w);
                    }
                    left += n as u32;
                }
            }
        }
        ensure!(
            stats.mass.is_finite() && stats.sum.is_finite() && stats.m2.is_finite(),
            "aggregate overflow"
        );
        Ok(stats)
    }
}

/// Stream the primary WKB geometry column in file order.
pub fn geoparquet(path: &str, mut visit: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let file = SerializedFileReader::new(File::open(path)?)?;
    let meta = file.metadata().file_metadata();
    let geo = meta
        .key_value_metadata()
        .and_then(|v| v.iter().find(|k| k.key == "geo"))
        .and_then(|k| k.value.as_deref())
        .ok_or_else(|| anyhow::anyhow!("missing GeoParquet metadata"))?;
    let obj: serde_json::Value = serde_json::from_str(geo)?;
    let name = obj["primary_column"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing primary column"))?;
    ensure!(
        obj["columns"][name]["encoding"] == "WKB",
        "expected WKB encoding"
    );
    let schema = meta.schema();
    let col = schema
        .get_fields()
        .iter()
        .find(|f| f.name() == name)
        .ok_or_else(|| anyhow::anyhow!("missing geometry column"))?;
    let proj = Type::group_type_builder(schema.name())
        .with_fields(vec![col.clone()])
        .build()?;
    for row in file.get_row_iter(Some(proj))? {
        let row = row?;
        match row.get_column_iter().next() {
            Some((_, Field::Bytes(bytes))) => visit(bytes.data())?,
            _ => bail!("null or non-binary geometry"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_distribution_is_undefined() {
        let s = Stats::default();
        assert_eq!((s.weight(), s.sum()), (0., 0.));
        assert_eq!(
            (s.mean(), s.variance(), s.quantile(0.5)),
            (None, None, None)
        );
    }

    #[test]
    fn weighted_moments_are_invariant_to_partitioning() {
        let x = [1., 2., 3., 4., 5., 6., 7., 8., 9.];
        let w = [0.5, 1., 1., 1., 1., 1., 1., 1., 0.5];
        for split in 0..=x.len() {
            let mut s = Stats {
                bins: Some(BTreeMap::new()),
                ..Stats::default()
            };
            s.update(&x[..split], &w[..split]);
            s.update(&x[split..], &w[split..]);
            assert_eq!(s.mean(), Some(5.));
            assert!((s.variance().unwrap() - 5.5).abs() < 1e-13);
            assert_eq!(s.quantile(0.5), Some(5.));
            assert_eq!(s.quantile(1.), Some(9.));
        }
    }
}
