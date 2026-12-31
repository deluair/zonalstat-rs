# zonalstat-rs

Compute fractional pixel statistics for polygons over local GeoTIFFs or HTTP COGs. The Rust library reads the base image block by block. The CLI emits one JSON object per zone in file order. Neither requires GDAL or GEOS at runtime.

## CLI

Build with stable Rust and a native build toolchain for the compression and TLS dependencies.

```sh
cargo build --release --bin zonalstat
target/release/zonalstat data/sipp1991_401k.csv --column age --weight fsize --quantile 0.5
target/release/zonalstat values.tif districts.parquet --quantile 0.5 --histogram
target/release/zonalstat "$COG_URL" basin.wkb --population population.tif
```

Supply one binary Polygon or MultiPolygon in a `.wkb` file, or local GeoParquet with a WKB primary column. Both rasters accept paths or HTTP(S) URLs. Use the zero-based `row` field to join results to the input. Repeat `--quantile` for multiple probabilities. Histograms contain sorted `[value, weight]` pairs and quantiles contain `[probability, value]` pairs.

For an observation table or pre-intersected cells, use `--column VALUE` immediately after the path. Add `--weight NAME` for nonnegative weights and `--coverage NAME` for fractions in [0, 1]. Both default to one. The library exposes the same operation as `zonalstat_core::table(path, value, weight, coverage, distribution)`.

CSV requires a header. JSON accepts an array of objects or a stream of objects in `.json`, `.jsonl` or `.ndjson`. Use CSV or JSON Lines for bounded input memory. A JSON array is loaded together. Each selected field must be present. Empty cells, NA, N/A, null and nonfinite samples are skipped. Quote NaN in JSON or use JSON null. Malformed numeric strings are errors. Each table produces one output row.

## Library

Add `zonalstat-core` from `crates/zonalstat-core` and `anyhow` to your dependencies.

```rust
use zonalstat_core::{geoparquet, Raster};

fn main() -> anyhow::Result<()> {
    let mut values = Raster::open("values.tif")?;
    let mut people = Raster::open("population.tif")?;
    geoparquet("districts.parquet", |wkb| {
        let stats = values.extract(wkb, Some(&mut people), true)?;
        println!("{:?} {:?}", stats.mean(), stats.quantile(0.9));
        Ok(())
    })
}
```

Use `None` for coverage alone. Set the last argument to `false` to skip the distribution when only moments are needed.

## Coverage and statistics

Transform rings to unit pixel coordinates and normalize their signs by ring role. For each edge crossing a row, integrate `clamp(x(y) − column, 0, 1)` over the clipped vertical interval with the edge's orientation. The integral is a sum of rectangles and trapezoids. A difference array handles full prefixes. Summing signed contributions subtracts holes and gives the planar intersection fraction `fᵢ` without sampling.

For a valid pixel with value `xᵢ`, use `wᵢ = fᵢ` or `wᵢ = fᵢ pᵢ` for population counts `pᵢ`. This assumes uniform population within a cell.

| Output | Definition |
| --- | --- |
| count | Number of valid observations with positive weight |
| min, max | Extrema on that support |
| weight | W = Σ wᵢ |
| sum | S = Σ wᵢ xᵢ |
| mean | μ = S / W |
| variance | Σ wᵢ (xᵢ − μ)² / W, merged from centered span moments |
| histogram | Total weight at each distinct value |
| quantile | First observed value with cumulative weight ≥ qW, for 0 ≤ q ≤ 1 |

Each span estimates its own mean and accumulates the residuals around it. The merge tracks centered second moments and compensates additions to the center and weighted totals. Requested quantiles share one ordered histogram scan.

Nonfinite samples and GDAL nodata are excluded. Sparse TIFF blocks with zero offset and length contribute nodata when defined and zero otherwise. Negative population on covered valid cells is an error. Empty zones return zero weight and sum, an empty histogram and null extrema, mean, variance and quantiles.

## Limits

- Use valid, nonoverlapping 2D polygon parts in the raster CRS. The engine does not validate topology, reproject vectors or compute geodesic areas. Use an equal-area grid for physical area comparisons.
- Supply single-band BlackIsZero rasters with positive pixel scales and one tiepoint, north up. Paired rasters must agree on dimensions, transform, GeoKey directory, GeoDoubleParams and GeoAsciiParams. Tile sizes can differ. External masks, separate mask IFDs and scale/offset metadata are ignored.
- DEFLATE, Zstd, LERC, LERC_DEFLATE and LERC_ZSTD are exercised by local verification. Lossy inputs retain their encoded precision. Remote servers must return consistent 206 responses. Use immutable objects when strong ETags are unavailable.
- Memory includes block indexes, a decoded block per raster, decoder buffers, a polygon, active edges and two scratch spans of at most 1,024 doubles each. A single-strip source can require the entire strip. The block guard is 32 Mi pixels and decoder limits also apply. Exact histograms and quantiles add memory proportional to distinct values in the current zone. Spatially order zones to improve block reuse.
- Geometry and values use binary64. Fractions at or below 32 machine epsilons are treated as zero to suppress cancellation residue. Large integers above 2⁵³ can lose precision.

## Empirical results

[Input snapshots, provenance and SHA-256](data/MANIFEST.md) are committed alongside the [measurements](benchmarks/results.json). [The verification script](benchmarks/check.py) independently computes integer totals and rational moments for both datasets.

The 1991 SIPP research extract records the age of each household head. Weighting that age by household size gives larger households proportionally more influence. This describes the sample and uses no survey expansion factors.

| Households | Sum of household sizes | Weighted age sum | Mean age (years) | Median (years) | Variance (years²) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 9,915 | 28,415 | 1,161,264 | 40.867992 | 40 | 94.098745 |

The spatial workload reads 640 × 560 pixels from Rasterio's RGB scene. The outer rectangle runs from (76.5, 139.5) to (715.5, 698.5) in pixel coordinates. It excludes the rectangle from (301.5, 299.5) to (400.5, 419.5). Half-integer edges round-trip through the source transform and give exact quarter-cell weights. The green band exercises the population input numerically. It carries no demographic meaning.

| Candidate pixels | Positive weights | Weight | Weighted sum | Mean | Median | Variance |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 358,400 | 305,783 | 20,358,930.75 | 6,901,126.4697265625 | 0.338972933 | 0.15625 | 0.115289340 |

Red values use digital numbers divided by 256, an exact binary scaling that keeps the absolute tolerance in fractional intensity units. The 10th and 90th percentiles are 0.046875 and 0.99609375. The verifier checks all occupied histogram bins and four quantiles.

## Same-host measurements

The recorded run used an Apple M5 Max, native Rust release code, Clang `-O3 -mcpu=native` and single-threaded BLAS settings. Medians cover nine in-process runs after two warmups. The ratio is engine time divided by Rust time. Values above one favor Rust. Rscript was absent on this host.

<!-- timings -->
| Workload | Engine | Median ms | Reference / Rust | Max absolute difference vs Rust |
| --- | --- | ---: | ---: | ---: |
| 128-pixel spans | Rust | 1.205250 | 1.000× | 0 |
| 128-pixel spans | Clang | 1.213417 | 1.007× | 0 |
| 128-pixel spans | NumPy | 25.501625 | 21.159× | 0 |
| 128-pixel spans | SciPy | 15.217958 | 12.626× | 0 |
| Whole window | Rust | 1.190416 | 1.000× | 0 |
| Whole window | Clang | 1.186458 | 0.997× | 0 |
| Whole window | NumPy | 1.225167 | 1.029× | 0 |
| Whole window | SciPy | 1.219291 | 1.024× | 0 |
| TIFF extraction | Rust | 4.557000 | 1.000× | 0 |
| TIFF extraction | exactextract | 7.218083 | 1.584× | 4.025e-15 |
<!-- /timings -->

The reduction timers cover 24 passes over the same 358,400 pairs of binary64 values and weights per run. Rust and C sum eight lanes at a time in 64-element blocks with the same final reduction order. NumPy and SciPy use a weight sum and a dot product per span. All four returned **488,614,338** total weight and **165,627,035.2734375** weighted sum, exactly matching the integer oracle. The short-span advantage comes largely from Python call overhead. With one call sequence per window, all four medians were within 4% of each other. The Rust and Clang rankings varied across runs.

Extraction times include reopening two local DEFLATE TIFFs, decoding, intersection, weighted sum, mean and variance. Rust processes WKB and the Python exactextract binding uses Rasterio and a GeoJSON feature. Both start with the vector input in memory. Neither timer includes process startup, fixture creation, histograms or quantiles. Repeated local reads benefit from the filesystem cache. These measurements do not estimate public-network latency.

The absolute parity gate is 1e-10 in the benchmark units. In **raw squared digital numbers**, the variance errors against the integer oracle were 1.27e-11 for Rust and 2.51e-10 for exactextract. The latter exceeds that absolute threshold on the raw scale. The separate Shapely checks for arbitrary slopes use 1e-8 absolute and 1e-9 relative tolerance.

## Local verification

Run `./scripts/verify.sh` with Rust, rustfmt, Clippy, Clang and uv. It checks repository hygiene, builds and tests release code, exercises the five codecs locally and over loopback HTTP, compares CSV and JSON results, reruns the benchmarks and verifies the stored timing table. Dependencies may require a first download. Both empirical inputs are local. When Rscript is on PATH, the reduction benchmarks include base R.

Use `./scripts/verify.sh --record` to replace the timing receipts and README table on a new host. Review the host description and interpretation before publishing a new run.
