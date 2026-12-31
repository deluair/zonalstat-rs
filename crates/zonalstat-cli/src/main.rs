use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    env, fs,
    io::{self, Write},
};
use zonalstat_core::{Raster, geoparquet};

const USAGE: &str = "zonalstat VALUE.tif ZONES.parquet|ZONE.wkb [--population WEIGHTS.tif] [--quantile Q]... [--histogram]";
fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let path = args.next().context(USAGE)?;
    if path == "--help" {
        println!("{USAGE}");
        return Ok(());
    }
    let zones = args.next().context(USAGE)?;
    let mut population = None;
    let mut qs = Vec::new();
    let mut hist = false;
    while let Some(opt) = args.next() {
        match opt.as_str() {
            "--population" => {
                ensure!(population.is_none(), "duplicate population");
                population = Some(Raster::open(&args.next().context(USAGE)?)?)
            }
            "--quantile" => {
                let q = args.next().context(USAGE)?.parse::<f64>()?;
                ensure!((0.0..=1.0).contains(&q), "quantile outside [0,1]");
                qs.push(q)
            }
            "--histogram" => hist = true,
            _ => anyhow::bail!("{USAGE}"),
        }
    }
    let mut raster = Raster::open(&path)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut index = 0u64;
    let mut emit = |bytes: &[u8]| -> Result<()> {
        let s = raster
            .extract(bytes, population.as_mut(), hist || !qs.is_empty())
            .with_context(|| format!("zone {index}"))?;
        let mut v = json!({"row":index,"weight":s.weight(),"sum":s.sum(),"mean":s.mean(),"variance":s.variance()});
        if hist {
            v["histogram"] = json!(s.histogram().collect::<Vec<_>>())
        }
        if !qs.is_empty() {
            v["quantiles"] = json!(qs.iter().map(|&q| (q, s.quantile(q))).collect::<Vec<_>>())
        }
        writeln!(out, "{v}")?;
        index += 1;
        Ok(())
    };
    if zones.ends_with(".wkb") {
        emit(&fs::read(zones)?)?
    } else {
        geoparquet(&zones, emit)?
    }
    out.flush()?;
    Ok(())
}
