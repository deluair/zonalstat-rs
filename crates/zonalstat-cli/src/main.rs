use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    env, fs,
    io::{self, Write},
};
use zonalstat_core::{Raster, Stats, geoparquet, table};

const USAGE: &str = "zonalstat VALUE.tif ZONES.parquet|ZONE.wkb [--population WEIGHTS.tif] [--quantile Q]... [--histogram]
zonalstat TABLE.csv|TABLE.json|TABLE.jsonl --column NAME [--weight NAME] [--coverage NAME] [--quantile Q]... [--histogram]";
fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let path = args.next().context(USAGE)?;
    if path == "--help" {
        println!("{USAGE}");
        return Ok(());
    }
    let zones = args.next().context(USAGE)?;
    let column = if zones == "--column" {
        Some(args.next().context(USAGE)?)
    } else {
        None
    };
    let mut weight = None;
    let mut coverage = None;
    let mut population = None;
    let mut qs = Vec::new();
    let mut hist = false;
    while let Some(opt) = args.next() {
        match opt.as_str() {
            "--weight" if column.is_some() && weight.is_none() => {
                weight = Some(args.next().context(USAGE)?)
            }
            "--coverage" if column.is_some() && coverage.is_none() => {
                coverage = Some(args.next().context(USAGE)?)
            }
            "--population" if column.is_none() => {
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
    let distribution = hist || !qs.is_empty();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut index = 0u64;
    let mut emit = |s: Stats, index: u64| -> Result<()> {
        let mut v = json!({
            "row": index, "count": s.count(), "min": s.min(), "max": s.max(),
            "weight": s.weight(), "sum": s.sum(), "mean": s.mean(), "variance": s.variance()
        });
        if hist {
            v["histogram"] = json!(s.histogram().collect::<Vec<_>>())
        }
        if !qs.is_empty() {
            v["quantiles"] = json!(qs.iter().zip(s.quantiles(&qs)).collect::<Vec<_>>())
        }
        writeln!(out, "{v}")?;
        Ok(())
    };
    if let Some(column) = column {
        emit(
            table(
                &path,
                &column,
                weight.as_deref(),
                coverage.as_deref(),
                distribution,
            )?,
            0,
        )?;
    } else {
        let mut raster = Raster::open(&path)?;
        let mut visit = |bytes: &[u8]| -> Result<()> {
            let s = raster
                .extract(bytes, population.as_mut(), distribution)
                .with_context(|| format!("zone {index}"))?;
            emit(s, index)?;
            index += 1;
            Ok(())
        };
        if zones.ends_with(".wkb") {
            visit(&fs::read(zones)?)?
        } else {
            geoparquet(&zones, visit)?
        }
    }
    out.flush()?;
    Ok(())
}
