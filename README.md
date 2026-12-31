# zonalstat-rs

Compute fractional pixel statistics for polygons over local GeoTIFFs or HTTP COGs. The Rust library reads the base image block by block. The CLI emits one JSON object per zone in file order. Neither requires GDAL or GEOS at runtime.

## CLI

Build with stable Rust and a native build toolchain for the compression and TLS dependencies.

```sh
cargo build --release --bin zonalstat
target/release/zonalstat values.tif districts.parquet --quantile 0.5 --histogram
target/release/zonalstat "$COG_URL" basin.wkb --population population.tif
```

Supply one binary Polygon or MultiPolygon in a `.wkb` file, or local GeoParquet with a WKB primary column. Both rasters accept paths or HTTP(S) URLs. Use the zero-based `row` field to join results to the input. Repeat `--quantile` for multiple probabilities. Histograms contain sorted `[value, weight]` pairs and quantiles contain `[probability, value]` pairs.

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
| weight | W = Σ wᵢ |
| sum | S = Σ wᵢ xᵢ |
| mean | μ = S / W |
| variance | Σ wᵢ (xᵢ − μ)² / W, merged from centered span moments |
| histogram | Total weight at each distinct value |
| quantile | First observed value with cumulative weight ≥ qW, for 0 ≤ q ≤ 1 |

Nonfinite samples and GDAL nodata are excluded. Negative population on covered valid cells is an error. Empty zones return zero weight and sum, an empty histogram and null mean, variance and quantiles.

## Limits

- Use valid, nonoverlapping 2D polygon parts in the raster CRS. The engine does not validate topology, reproject vectors or compute geodesic areas. Use an equal-area grid for physical area comparisons.
- Supply single-band BlackIsZero rasters with positive pixel scales and one tiepoint, north up. Paired rasters must match dimensions, transform and GeoKey directory and double parameters. Tile sizes can differ. External masks, separate mask IFDs and scale/offset metadata are ignored.
- DEFLATE, Zstd, LERC, LERC_DEFLATE and LERC_ZSTD are exercised by local verification. Lossy inputs retain their encoded precision. Remote servers must return consistent 206 responses. Use immutable objects when strong ETags are unavailable.
- Memory includes block indexes, a decoded block per raster, decoder buffers, a polygon and row scratch space. A single-strip source can require the entire strip. The block guard is 32 Mi pixels and decoder limits also apply. Exact histograms and quantiles add memory proportional to distinct values in the current zone. Spatially order zones to improve block reuse.
- Geometry and values use binary64. Fractions at or below 32 machine epsilons are treated as zero to suppress cancellation residue. Large integers above 2⁵³ can lose precision.

## Local verification

Run `scripts/verify.sh` with Rust, rustfmt, Clippy, Clang and uv. It checks for hosted workflows, builds and tests the workspace, compares extraction against Shapely intersections, and regenerates the benchmark results. It downloads [Rasterio's RGB sample](https://github.com/rasterio/rasterio/blob/main/tests/data/RGB.byte.tif) unless `ZONAL_SAMPLE` points to a local copy. Both paths verify the SHA-256 digest.

## Weighted reduction benchmark

[Raw samples, checksums and tool versions](benchmarks/results.json) were recorded on an Apple M5 Max. Each timed run reduces the same 128 × 128 window 256 times. Red-band values use green-band weights with a half-pixel inset on each side. The green band exercises the second input numerically and has no demographic interpretation.

The table shows median nanoseconds over 11 runs after two warmups. Ratios divide reference time by Rust time. Timers cover the in-process weight and weighted-sum kernel only. They exclude startup, I/O, geometry, decompression, variance and distributions.

| Span | Rust | Clang -O3 | NumPy | SciPy |
| --- | ---: | ---: | ---: | ---: |
| 128 pixels | 478,625 | 576,000 (1.20×) | 12,848,250 (26.84×) | 7,939,000 (16.59×) |
| 16,384 pixels | 473,250 | 493,000 (1.04×) | 815,375 (1.72×) | 748,708 (1.58×) |

All four implementations returned weight 355,001,216 and weighted sum 56,341,232,128 per run. The short spans match the row-oriented extraction loop and include one Python call sequence per row. Batching the full tile amortizes that cost. These timings cannot predict end-to-end extraction speed.
