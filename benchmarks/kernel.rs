use anyhow::{Result, ensure};
use std::{env, fs, hint::black_box, time::Instant};
use zonalstat_core::{Raster, reduce};

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    ensure!(
        args.len() >= 4,
        "expected input repeats runs span, or extract values weights runs wkb"
    );
    if args[0] == "extract" {
        ensure!(args.len() == 5, "missing WKB");
        let wkb = fs::read(&args[4])?;
        for i in 0..args[3].parse::<usize>()? + 2 {
            let start = Instant::now();
            let stats = {
                let mut values = Raster::open(&args[1])?;
                let mut weights = Raster::open(&args[2])?;
                values.extract(&wkb, Some(&mut weights), false)?
            };
            let ns = start.elapsed().as_nanos();
            if i >= 2 {
                println!(
                    "{ns} {} {} {}",
                    stats.sum(),
                    stats.mean().unwrap(),
                    stats.variance().unwrap()
                );
            }
        }
        return Ok(());
    }
    let bytes = fs::read(&args[0])?;
    let repeats = args[1].parse::<usize>()?;
    let runs = args[2].parse::<usize>()?;
    let span = args[3].parse::<usize>()?;
    ensure!(
        span > 0 && bytes.len().is_multiple_of(16 * span),
        "incomplete spans"
    );
    let data: Vec<_> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    let (x, w) = data.split_at(data.len() / 2);
    for i in 0..runs + 2 {
        let start = Instant::now();
        let mut total = (0., 0.);
        for _ in 0..repeats {
            for (xs, ws) in black_box(x)
                .chunks_exact(span)
                .zip(black_box(w).chunks_exact(span))
            {
                let (m, s) = reduce(xs, ws);
                total.0 += m;
                total.1 += s;
            }
        }
        let ns = start.elapsed().as_nanos();
        if i >= 2 {
            println!("{ns} {} {}", total.0, total.1)
        }
    }
    Ok(())
}
