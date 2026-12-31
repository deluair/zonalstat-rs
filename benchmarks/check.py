"""Regenerate parity checks and same-host weighted reduction timings."""

import csv
import hashlib
import http.server
import json
import os
import platform
import shutil
import socketserver
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from datetime import UTC, datetime
from fractions import Fraction
from pathlib import Path

import exactextract
import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import rasterio
import rasterio.shutil
import scipy
import shapely as sh
from exactextract.feature import JSONFeatureSource
from exactextract.raster import RasterioRasterSource
from scipy.linalg.blas import ddot
from shapely.affinity import affine_transform

URL = "https://raw.githubusercontent.com/rasterio/rasterio/9b7ca10b75ca43ed2a27d79f38ab42c6e97124fe/tests/data/RGB.byte.tif"
SHA = "d7cbe932c7ed74a627706a9e9df99f706df3e5abc7d45a49e9d00677a6b09eb4"
SIPP = Path("data/sipp1991_401k.csv")
RGB = Path("data/RGB.byte.tif")
SIPP_SHA = "d4d4a8a4a06f7ebf89b9b9b96139ef0c2ca31178be728770d6c747f8dc8f51c4"
RUNS, REPEATS = 9, 24
CLI = "target/release/zonalstat"
KERNEL = "target/release/kernel"


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def oracle(zone, red, green=None):
    x, y, right, bottom = zone.bounds
    rows, cols = np.mgrid[
        max(0, int(y)) : min(red.shape[0], int(bottom) + 1),
        max(0, int(x)) : min(red.shape[1], int(right) + 1),
    ]
    areas = sh.area(sh.intersection(zone, sh.box(cols, rows, cols + 1, rows + 1)))
    values = red[rows, cols]
    if green is not None:
        areas *= green[rows, cols]
    bins = np.bincount(values.ravel(), areas.ravel())
    bins[0] = 0
    keys = np.flatnonzero(bins > 1e-8)
    w = bins[keys]
    total = w.sum()
    mean = np.average(keys, weights=w)
    return {
        "weight": total,
        "sum": keys @ w,
        "mean": mean,
        "variance": np.average((keys - mean) ** 2, weights=w),
        "histogram": np.column_stack((keys, w)),
        "quantiles": [[0.5, keys[np.searchsorted(w.cumsum(), total / 2)]]],
    }


def compare(line, expected):
    actual = json.loads(line)
    for key, value in expected.items():
        np.testing.assert_allclose(
            actual[key], value, rtol=1e-9, atol=1e-8, err_msg=key
        )


def integration(tmp, red, green, profile):
    transform = profile["transform"]
    zones = [
        sh.Polygon(
            [(212.25, 205.5), (302.75, 230), (270.3, 312.75), (257, 264), (220, 276)],
            [sh.box(235, 230, 245, 240).exterior],
        ),
        sh.MultiPolygon(
            [sh.box(605.125, 520, 620, 544.5), sh.box(700, 502.5, 801, 530)]
        ),
    ]
    wkbs = [
        sh.to_wkb(affine_transform(z, transform.to_shapely()), byte_order=i)
        for i, z in enumerate(zones)
    ]
    wkb, pqfile = tmp / "one.wkb", tmp / "zones.parquet"
    wkb.write_bytes(wkbs[0])
    geo = {
        "version": "1.1.0",
        "primary_column": "geom",
        "columns": {
            "geom": {
                "encoding": "WKB",
                "geometry_types": ["Polygon", "MultiPolygon"],
                "crs": profile["crs"].to_dict(projjson=True),
            }
        },
    }
    table = pa.table({"row": range(len(wkbs)), "geom": wkbs})
    pq.write_table(
        table.replace_schema_metadata({"geo": json.dumps(geo)}),
        pqfile,
        compression="zstd",
        row_group_size=1,
    )
    args = ["--quantile", "0.5", "--histogram"]
    single = oracle(zones[0], red)
    weighted = [oracle(z, red, green) for z in zones]
    pop = tmp / "green.tif"
    profile.update(count=1, tiled=True, blockxsize=128, blockysize=128)
    with rasterio.open(pop, "w", **profile, compress="DEFLATE") as dst:
        dst.write(green, 1)
    with rasterio.open(tmp / "red.tif", "w", **profile) as dst:
        dst.write(red, 1)
    strips = tmp / "strips.tif"
    with rasterio.open(
        strips,
        "w",
        **{**profile, "tiled": False, "blockysize": 8, "dtype": "float32"},
        compress="DEFLATE",
        predictor=3,
    ) as dst:
        dst.write(red.astype("float32"), 1)
    compare(command("target/release/zonalstat", strips, wkb, *args), single)
    for codec in ["DEFLATE", "ZSTD", "LERC", "LERC_DEFLATE", "LERC_ZSTD"]:
        path = tmp / f"{codec}.tif"
        rasterio.shutil.copy(
            tmp / "red.tif",
            path,
            driver="COG",
            compress=codec,
            blocksize=256,
            overviews="NONE",
        )
        compare(command("target/release/zonalstat", path, wkb, *args), single)
        lines = command(
            "target/release/zonalstat", path, pqfile, "--population", pop, *args
        ).splitlines()
        for i, (line, expected) in enumerate(zip(lines, weighted, strict=True)):
            assert json.loads(line)["row"] == i
            compare(line, expected)
        remote_check(path.read_bytes(), wkb, args, single, codec == "DEFLATE")
        print(codec, "local and HTTP passed", flush=True)


def remote_check(data, wkb, args, single, path_check):
    requests = []

    class Ranges(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            assert self.headers["Accept-Encoding"] == "identity"
            if requests:
                assert self.headers["If-Range"] == '"v1"'
            start, end = map(
                int, self.headers["Range"].removeprefix("bytes=").split("-")
            )
            end = min(end, len(data) - 1)
            requests.append((start, end))
            self.send_response(206)
            self.send_header("ETag", '"v2"' if change and len(requests) > 1 else '"v1"')
            self.send_header("Content-Range", f"bytes {start}-{end}/{len(data)}")
            self.send_header("Content-Length", str(end - start + 1))
            self.end_headers()
            self.wfile.write(data[start : end + 1])

        def log_message(self, *args):
            pass

    with socketserver.TCPServer(("127.0.0.1", 0), Ranges) as server:
        threading.Thread(target=server.serve_forever, args=(0.02,), daemon=True).start()
        url = f"http://127.0.0.1:{server.server_address[1]}/image.tif"
        change = False
        try:
            compare(command(CLI, url, wkb, *args), single)
            assert len(requests) >= 2
            if path_check:
                requests.clear()
                change = True
                failed = subprocess.run(
                    [CLI, url, wkb], check=False, capture_output=True
                )
                assert failed.returncode and b"consistent HTTP 206" in failed.stderr
        finally:
            server.shutdown()
    assert len(requests) >= 2 and all(b - a + 1 < len(data) for a, b in requests)


def tabular(tmp):
    with SIPP.open() as src:
        rows = list(csv.DictReader(src))
    assert len(rows) == 9915 and all(len(r) == 14 for r in rows)
    pairs = [(int(r["age"]), int(r["fsize"])) for r in rows]
    mass = sum(w for _, w in pairs)
    total = sum(x * w for x, w in pairs)
    mean = Fraction(total, mass)
    var = Fraction(sum(x * x * w for x, w in pairs), mass) - mean**2
    expected = {
        "count": len(rows),
        "weight": mass,
        "sum": total,
        "mean": float(mean),
        "variance": float(var),
        "min": min(x for x, _ in pairs),
        "max": max(x for x, _ in pairs),
    }
    expanded = sorted(x for x, w in pairs for _ in range(w))
    expected["quantiles"] = [[0.5, expanded[(mass - 1) // 2]]]
    for path in (SIPP, tmp / "households.json", tmp / "households.jsonl"):
        if path.suffix == ".json":
            path.write_text(json.dumps(rows))
        elif path.suffix == ".jsonl":
            path.write_text(
                "".join(json.dumps({"age": x, "fsize": w}) + "\n" for x, w in pairs)
            )
        output = json.loads(
            command(
                CLI, path, "--column", "age", "--weight", "fsize", "--quantile", "0.5"
            )
        )
        for key, value in expected.items():
            np.testing.assert_allclose(output[key], value, rtol=0, atol=1e-10)
    # A translated copy has the same variance even beyond unit-resolution sums.
    translated = tmp / "translated.csv"
    baseline = 2**52
    translated.write_text(
        "age,fsize\n"
        + "".join(f"{baseline + x},{w}\n" for x, w in pairs)
        + "NaN,1\n,1\n1,NA\n"
    )
    shifted = json.loads(
        command(CLI, translated, "--column", "age", "--weight", "fsize")
    )
    assert shifted["count"] == len(rows)
    assert shifted["mean"] == float(baseline + mean)
    assert abs(shifted["variance"] - float(var)) <= 1e-10
    return expected


def stress(tmp, red, green, profile):
    # Half-integer bounds round-trip through the scene's actual affine transform.
    outer = sh.box(76.5, 139.5, 715.5, 698.5)
    hole = sh.box(301.5, 299.5, 400.5, 419.5)
    zone = affine_transform(outer.difference(hole), profile["transform"].to_shapely())
    (tmp / "stress.wkb").write_bytes(zone.wkb)
    values, weights = tmp / "values.tif", tmp / "weights.tif"
    for path, array, nodata in [
        (values, red.astype("float32") / 256, 0),
        (weights, green, None),
    ]:
        with rasterio.open(
            path,
            "w",
            driver="GTiff",
            height=red.shape[0],
            width=red.shape[1],
            dtype=array.dtype,
            count=1,
            compress="deflate",
            tiled=True,
            blockxsize=128,
            blockysize=128,
            transform=profile["transform"],
            crs=profile["crs"],
            nodata=nodata,
        ) as dst:
            dst.write(array, 1)

    # Independent integer oracle in quarter cells. No geometry engine or float sums.
    def quarters(n, m):
        a = np.full((n, m), 4, dtype=np.int64)
        a[[0, -1], :] //= 2
        a[:, [0, -1]] //= 2
        return a

    dn = red[139:699, 76:716].astype(np.int64)
    q = quarters(*dn.shape)
    q[160:281, 225:325] -= quarters(121, 100)
    assert q.sum() == int(4 * (outer.area - hole.area))
    q *= green[139:699, 76:716]
    q[dn == 0] = 0
    m, s, s2 = [int(arr.sum()) for arr in (q, q * dn, q * dn * dn)]
    mu = Fraction(s, m * 256)
    var = Fraction(s2, m * 256**2) - mu**2
    expected = {
        "count": int(np.count_nonzero(q)),
        "weight": m / 4,
        "sum": s / 1024,
        "mean": float(mu),
        "variance": float(var),
    }
    bins = np.bincount(dn.ravel(), weights=q.ravel()).astype(np.int64)
    keys = np.flatnonzero(bins)
    expected["histogram"] = [[int(i) / 256, int(bins[i]) / 4] for i in keys]
    expected["quantiles"] = [
        [p, int(np.searchsorted(bins.cumsum(), p * m)) / 256]
        for p in (0.1, 0.5, 0.9, 1)
    ]
    out = json.loads(
        command(
            CLI,
            values,
            tmp / "stress.wkb",
            "--population",
            weights,
            "--histogram",
            "--quantile",
            "0.1",
            "--quantile",
            "0.5",
            "--quantile",
            "0.9",
            "--quantile",
            "1",
        )
    )
    for key, val in expected.items():
        np.testing.assert_allclose(out[key], val, rtol=0, atol=1e-10, err_msg=key)
    del expected["histogram"]
    x, w = dn.astype("<f8") / 256, q.astype("<f8") / 4
    path = tmp / "spans.bin"
    path.write_bytes(x.tobytes() + w.tobytes())
    feature = JSONFeatureSource(
        {"type": "Feature", "geometry": sh.geometry.mapping(zone), "properties": {}},
        srs_wkt=profile["crs"].to_wkt(),
    )

    def extract():
        with rasterio.open(values) as vals, rasterio.open(weights) as pop:
            ops = ["weighted_sum", "weighted_mean", "weighted_variance"]
            stats = exactextract.exact_extract(
                RasterioRasterSource(vals),
                feature,
                ops,
                weights=RasterioRasterSource(pop),
            )[0]["properties"]
            return [stats[k] for k in ops]

    full = summary(
        [expected[k] for k in ("sum", "mean", "variance")],
        {
            "rust": native(
                KERNEL, "extract", values, weights, str(RUNS), tmp / "stress.wkb"
            ),
            "exactextract": timed(extract),
        },
    )
    full["fields"] = ["sum", "mean", "variance"]
    full["variance_abs_error_raw_dn_squared"] = {
        k: v["abs_error"][2] * 256**2 for k, v in full["engines"].items()
    }
    return {
        "input_sha256": sha(path),
        "values_tiff_sha256": sha(values),
        "weights_tiff_sha256": sha(weights),
        "wkb_sha256": sha(tmp / "stress.wkb"),
        "window_rows_cols": list(x.shape),
        "pixels": x.size,
        "red_divisor": 256,
        "outer_xyxy": list(outer.bounds),
        "hole_xyxy": list(hole.bounds),
        "statistics": expected,
        "extraction": full,
        "reductions": {
            name: reduction(tmp, x, w, span, expected)
            for name, span in (("rows", 128), ("batch", x.size))
        },
    }


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def timed(func):
    samples = []
    for run in range(-2, RUNS):
        start = time.perf_counter_ns()
        result = func()
        elapsed = time.perf_counter_ns() - start
        if run >= 0:
            samples.append((elapsed, *result))
    return samples


def native(*args):
    return [tuple(map(float, line.split())) for line in command(*args).splitlines()]


def summary(expected, engines):
    report = {}
    for name, samples in engines.items():
        assert len(samples) == RUNS
        ns = [int(row[0]) for row in samples]
        assert min(ns) > 0
        checksum = list(map(float, samples[0][1:]))
        assert all(list(row[1:]) == checksum for row in samples)
        errors = [abs(a - b) for a, b in zip(checksum, expected, strict=True)]
        assert all(d <= 1e-10 for d in errors), (name, errors)
        report[name] = {
            "samples_ns": ns,
            "median_ms": statistics.median(ns) / 1e6,
            "checksum": checksum,
            "abs_error": errors,
        }
    for rec in report.values():
        rec["reference_over_rust"] = rec["median_ms"] / report["rust"]["median_ms"]
        rec["abs_diff_vs_rust"] = [
            abs(a - b)
            for a, b in zip(rec["checksum"], report["rust"]["checksum"], strict=True)
        ]
        assert max(rec["abs_diff_vs_rust"]) <= 1e-10
    return {"oracle": expected, "engines": report}


def reduction(tmp, x, w, span, stats):
    path = tmp / "spans.bin"
    args = (path, str(REPEATS), str(RUNS), str(span))
    spans = list(zip(x.reshape(-1, span), w.reshape(-1, span), strict=True))

    def reduce(dot):
        mass = total = 0.0
        for _ in range(REPEATS):
            for xs, ws in spans:
                mass += ws.sum()
                total += dot(xs, ws)
        return mass, total

    engines = {
        "rust": native(KERNEL, *args),
        "clang": native(tmp / "reference", *args),
        "numpy": timed(lambda: reduce(np.dot)),
        "scipy": timed(lambda: reduce(ddot)),
    }
    if shutil.which("Rscript"):
        engines["R"] = native("Rscript", "--vanilla", "benchmarks/reference.R", *args)
    report = summary([stats[k] * REPEATS for k in ("weight", "sum")], engines)
    report.update(span=span, repeats=REPEATS, fields=["weight", "sum"])
    return report


def run(tmp):
    assert sha(RGB) == SHA and sha(SIPP) == SIPP_SHA
    with rasterio.open(RGB) as ds:
        red, green = ds.read([1, 2])
        assert ds.shape == (718, 791) and ds.count == 3 and ds.nodata == 0
        profile = ds.profile
    integration(tmp, red, green, profile.copy())
    table = tabular(tmp)
    mac = platform.system() == "Darwin"
    cpu = (
        command("sysctl", "-n", "machdep.cpu.brand_string")
        if mac
        else platform.processor()
    )
    flags = [
        "-O3",
        "-mcpu=native"
        if platform.machine() in ("arm64", "aarch64")
        else "-march=native",
    ]
    command("clang", *flags, "benchmarks/reference.c", "-o", tmp / "reference")
    return {
        "timestamp_utc": datetime.now(UTC).isoformat(),
        "host": platform.platform(),
        "cpu": cpu,
        "logical_cpus": os.cpu_count(),
        "memory_bytes": int(command("sysctl", "-n", "hw.memsize"))
        if mac
        else os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES"),
        "rust": command("rustc", "-V"),
        "rustflags": os.getenv("RUSTFLAGS", ""),
        "clang": command("clang", "--version").splitlines()[0],
        "clang_flags": flags,
        "python": platform.python_version(),
        "numpy": np.__version__,
        "scipy": scipy.__version__,
        "exactextract": exactextract.__version__,
        "rasterio": rasterio.__version__,
        "gdal": rasterio.__gdal_version__,
        "shapely": sh.__version__,
        "pyarrow": pa.__version__,
        "R": command("Rscript", "--version") if shutil.which("Rscript") else None,
        "runs": RUNS,
        "warmups": 2,
        "rgb_source": URL,
        "sipp_source": "https://raw.githubusercontent.com/VC2015/DMLonGitHub/b91cbf96c01eccd73367fbd6601ecdd7aa78403b/sipp1991.dta",
        "sha256": {str(RGB): SHA, str(SIPP): SIPP_SHA},
        "sipp_age_weighted_by_fsize": table,
        "stress": stress(tmp, red, green, profile),
    }


def groups(results):
    stress = results["stress"]
    return {
        "128-pixel spans": stress["reductions"]["rows"],
        "Whole window": stress["reductions"]["batch"],
        "TIFF extraction": stress["extraction"],
    }


def timing_table(results):
    names = {
        "rust": "Rust",
        "clang": "Clang",
        "numpy": "NumPy",
        "scipy": "SciPy",
        "exactextract": "exactextract",
        "R": "R",
    }
    lines = [
        "| Workload | Engine | Median ms | Reference / Rust | Max absolute difference vs Rust |",
        "| --- | --- | ---: | ---: | ---: |",
    ]
    for label, group in groups(results).items():
        for name, rec in group["engines"].items():
            lines.append(
                f"| {label} | {names[name]} | {rec['median_ms']:.6f} | {rec['reference_over_rust']:.3f}× | {max(rec['abs_diff_vs_rust']):.4g} |"
            )
    return "\n".join(lines)


def receipt(results, record):
    path = Path("benchmarks/results.json")
    readme = Path("README.md")
    start = "<!-- timings -->"
    end = "<!-- /timings -->"
    before, section = readme.read_text().split(start)
    old, after = section.split(end)
    if record:
        path.write_text(json.dumps(results, indent=2, allow_nan=False) + "\n")
        readme.write_text(
            before + start + "\n" + timing_table(results) + "\n" + end + after
        )
        return
    saved = json.loads(path.read_text())
    assert saved["runs"] == RUNS and saved["sha256"] == results["sha256"]
    assert saved["sipp_age_weighted_by_fsize"] == results["sipp_age_weighted_by_fsize"]
    for key in (
        "statistics",
        "input_sha256",
        "pixels",
        "window_rows_cols",
        "outer_xyxy",
        "hole_xyxy",
    ):
        assert saved["stress"][key] == results["stress"][key], key
    for name, group in groups(saved).items():
        assert group["oracle"] == groups(results)[name]["oracle"]
        # Recompute each recorded median, speed ratio and difference from the raw receipts.
        samples = {
            k: [(ns, *r["checksum"]) for ns in r["samples_ns"]]
            for k, r in group["engines"].items()
        }
        assert summary(group["oracle"], samples)["engines"] == group["engines"]
    assert old.strip() == timing_table(saved), (
        "README timing table differs from results.json"
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d:
        results = run(Path(d))
    print(timing_table(results))
    receipt(results, "--record" in sys.argv)
