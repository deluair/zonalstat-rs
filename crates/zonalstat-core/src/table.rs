use crate::Stats;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{fs::File, io::BufReader, path::Path};

fn number(raw: &str) -> Result<f64> {
    let text = raw.trim();
    if text.is_empty()
        || text.eq_ignore_ascii_case("na")
        || text.eq_ignore_ascii_case("null")
        || text.eq_ignore_ascii_case("n/a")
    {
        return Ok(f64::NAN);
    }
    Ok(text.parse()?)
}

/// Reduce a table of observations or pre-intersected pixels as a single zone.
pub fn table(
    path: &str,
    value: &str,
    weight: Option<&str>,
    coverage: Option<&str>,
    distribution: bool,
) -> Result<Stats> {
    let file = File::open(path)?;
    let names = [Some(value), weight, coverage];
    let mut stats = Stats::new(distribution);
    let mut xs = [0.; 512];
    let mut ws = [0.; 512];
    let mut n = 0;
    let mut push = |[x, w, f]: [f64; 3]| -> Result<()> {
        if !x.is_finite() || !w.is_finite() || !f.is_finite() {
            return Ok(());
        }
        ensure!((0.0..=1.0).contains(&f), "coverage outside [0,1]");
        if f == 0. || w == 0. {
            return Ok(());
        }
        ensure!(w > 0., "negative weight");
        xs[n] = x;
        ws[n] = w * f;
        n += 1;
        if n == xs.len() {
            stats.update(&xs, &ws);
            n = 0;
        }
        Ok(())
    };
    match Path::new(path).extension().and_then(|s| s.to_str()) {
        Some("csv") => {
            let mut reader = csv::Reader::from_reader(file);
            let headers = reader.headers()?;
            let mut indices = [None; 3];
            for (index, name) in indices.iter_mut().zip(names) {
                if let Some(name) = name {
                    let mut matches = headers.iter().enumerate().filter(|(_, h)| *h == name);
                    *index = Some(
                        matches
                            .next()
                            .with_context(|| format!("missing column {name}"))?
                            .0,
                    );
                    ensure!(matches.next().is_none(), "duplicate column {name}");
                }
            }
            let mut row = csv::StringRecord::new();
            while reader.read_record(&mut row)? {
                let line = row.position().unwrap().line();
                let mut values = [1.; 3];
                for (v, i) in values.iter_mut().zip(indices) {
                    if let Some(i) = i {
                        *v = number(&row[i]).with_context(|| format!("line {line}, column {i}"))?;
                    }
                }
                push(values).with_context(|| format!("line {line}"))?;
            }
        }
        Some("json" | "jsonl" | "ndjson") => {
            let stream =
                serde_json::Deserializer::from_reader(BufReader::new(file)).into_iter::<Value>();
            let mut visit = |row: &Value| -> Result<()> {
                let mut values = [1.; 3];
                for (v, name) in values.iter_mut().zip(names) {
                    if let Some(name) = name {
                        *v = match row
                            .get(name)
                            .with_context(|| format!("missing field {name}"))?
                        {
                            Value::Null => f64::NAN,
                            Value::String(text) => number(text)?,
                            val => val
                                .as_f64()
                                .with_context(|| format!("expected numeric {name}"))?,
                        }
                    }
                }
                push(values)
            };
            for record in stream {
                match record? {
                    Value::Array(rows) => {
                        for row in &rows {
                            visit(row)?;
                        }
                    }
                    row => visit(&row)?,
                }
            }
        }
        _ => bail!("expected .csv, .json, .jsonl or .ndjson"),
    }
    stats.update(&xs[..n], &ws[..n]);
    stats.finish()
}
