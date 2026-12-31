# Codebase ledger

## 2026-12-31 · Streaming extraction and empirical validation

### Verified implementation

- `geometry.rs` retains edges that overlap the current block row. Each horizontal span restarts from that band. Constant spans skip the prefix scan. GeoParquet features with explicit nonplanar edges are rejected.
- `raster.rs` compares ASCII parameters as well as grid and numeric keys. Zero-offset, zero-length TIFF blocks follow declared nodata or default to zero. LERC data and the validity mask come from the same decode. The decompression guard rejects overlong output.
- `remote.rs` bounds the response body to the expected interval, rejects nonidentity encoding and checks a returned ETag against the strong validator. The loopback verifier exercises If-Range and a changed ETag. Use immutable source objects if the server supplies no validator.
- `lib.rs` caps each scratch span at 1,024 samples. Eight-lane reductions process groups of 64 then handle vector and scalar tails. Compensated totals, mixed-sign fallback and span-local centering protect against cancellation. Merge from the heavier side to avoid anchoring later spans to a low-weight outlier. Quantiles share an ordered pass and q = 1 uses the final occupied key.
- `table.rs` shares the raster accumulator. CSV and JSON Lines stream records, JSON arrays buffer one array. Zero weights do not enter counts, extrema or bins. The CLI emits one row per table or one row per input geometry.
- [Data manifest](../data/MANIFEST.md) records both input digests and pinned sources. A direct comparison with the Stata source confirmed all 9,915 rows and 14 columns. The full RGB image contains 567,938 pixels per band. Household records and image pixels are separate workloads.

### Verification receipts

- `./scripts/verify.sh` exited 0 using the local uv cache, native release build, strict Clippy, Rust tests, Shapely comparisons and five local and loopback COG codecs. No hosted CI. The verifier recomputes [recorded medians, ratios and errors](../benchmarks/results.json) and checks the README table. Use `--record` for an intentional timing refresh.
- The 358,400-pixel stress window uses quarter-cell arithmetic for independent histogram, quantile and moment checks. Rust, Clang, NumPy and SciPy returned identical weight and weighted sum in all recorded reductions. The exactextract comparison includes local file open and decode. Both engines pass 1e-10 absolute tolerance on red/256. Exactextract's variance error rescaled to squared digital numbers is 2.51e-10. Timings vary across runs, especially for whole-window reductions.
- Manual checks covered sparse tiles with and without nodata, outside support, missing samples, invalid coverage, negative weights, cancellation, repeated and unsorted quantiles, and tiny weights at the upper endpoint. Translating SIPP ages by 2⁵² exposed a mean-rounding error. The corrected path is checked against the translated rational mean and unchanged variance. Independent rational checks also verified that a negligible first outlier no longer distorts variance within or across spans.
- Open limits include separate mask IFDs, scale/offset metadata, reprojection, topology validation and geodesic area. The benchmark uses a controlled polygon over real imagery. Public HTTP latency and R performance were unmeasured on this host. See [limits](../README.md#limits).

## 2026-12-30 · Initial verification on macOS arm64

| Module | Responsibility and invariants |
| --- | --- |
| `crates/zonalstat-core/src/geometry.rs` | Decode little- or big-endian 2D WKB. Sort edges by entry row, retain active edges, integrate signed trapezoids and clamp coverage to [0, 1]. |
| `raster.rs` | Read the first TIFF image, derive the grid, decode strips or tiles and apply nodata. LERC blocks use their validity masks and optional zlib or Zstd wrapper. |
| `remote.rs` | Implement seekable HTTP reads in windows up to 64 KiB. Check status, interval, object length and body size. Send If-Range when a strong ETag is available. |
| `lib.rs` | Project the primary WKB column, split spans at both grids' block boundaries, merge weighted central moments and optionally index distinct values in sorted order. |
| `crates/zonalstat-cli/src/main.rs` | Emit JSON Lines in input order. Row indexes are zero-based. |

### Verification receipts

- `scripts/verify.sh` exited 0. Release tests covered diagonal area conservation, empty support and partition invariance. Formatting and strict Clippy passed. No hosted workflow was present.
- [Integration checks](../benchmarks/check.py) compared per-cell Shapely intersections with local and loopback HTTP reads of DEFLATE, ZSTD, LERC, LERC_DEFLATE and LERC_ZSTD COGs. Local checks also covered floating-point strips, holes, multipart WKB, dual grids with different block sizes and GeoParquet row groups. Absolute tolerance was 1e-8 and relative tolerance was 1e-9.
- The original benchmark measured a repeated 128 × 128 window. The 2026-12-31 receipts supersede it.
- Resolved during verification: tiny cancellation residues created spurious histogram keys, and HTTP response intervals used the request delimiter. See [limits](../README.md#limits) for the coverage cutoff and input constraints.
