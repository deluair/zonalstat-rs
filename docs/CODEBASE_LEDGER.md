# Codebase ledger

## 2026-12-30 · Verified locally on macOS arm64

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
- [Benchmark receipts](../benchmarks/results.json) record exact agreement with integer-derived checksums for the Rust, Clang, NumPy and SciPy reductions. Full extraction throughput and public-network latency remain unmeasured.
- Resolved during verification: tiny cancellation residues created spurious histogram keys, and HTTP response intervals used the request delimiter. See [limits](../README.md#limits) for the coverage cutoff and input constraints.
