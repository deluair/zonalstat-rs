"""Regenerate parity checks and same-host weighted reduction timings."""

import hashlib
import http.server
import json
import os
import platform
import shutil
import socketserver
import statistics
import subprocess
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import rasterio
import rasterio.shutil
import scipy
import shapely as sh
from scipy.linalg.blas import ddot
from shapely.affinity import affine_transform

URL = "https://raw.githubusercontent.com/rasterio/rasterio/main/tests/data/RGB.byte.tif"
SHA = "d7cbe932c7ed74a627706a9e9df99f706df3e5abc7d45a49e9d00677a6b09eb4"
RUNS, REPEATS = 11, 256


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
        remote_check(path.read_bytes(), wkb, args, single)
        print(codec, "local and HTTP passed", flush=True)


def remote_check(data, wkb, args, single):
    requests = []

    class Ranges(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            start, end = map(
                int, self.headers["Range"].removeprefix("bytes=").split("-")
            )
            end = min(end, len(data) - 1)
            requests.append((start, end))
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{end}/{len(data)}")
            self.send_header("Content-Length", str(end - start + 1))
            self.end_headers()
            self.wfile.write(data[start : end + 1])

        def log_message(self, *args):
            pass

    with socketserver.TCPServer(("127.0.0.1", 0), Ranges) as server:
        threading.Thread(target=server.serve_forever, args=(0.02,), daemon=True).start()
        url = f"http://127.0.0.1:{server.server_address[1]}/image.tif"
        try:
            compare(command("target/release/zonalstat", url, wkb, *args), single)
        finally:
            server.shutdown()
    assert len(requests) >= 2 and all(b - a + 1 < len(data) for a, b in requests)


def benchmark(tmp, red, green, span):
    # A central window inset half a pixel on all sides.
    x, w = [a[256:384, 256:384].astype("<f8") for a in (red, green)]
    w[x == 0] = 0
    w[[0, -1], :] *= 0.5
    w[:, [0, -1]] *= 0.5
    x, w = x.ravel(), w.ravel()
    path = tmp / "spans.bin"
    path.write_bytes(x.tobytes() + w.tobytes())
    expected = [
        sum(map(int, w * 4)) * REPEATS / 4,
        sum(map(int, x * w * 4)) * REPEATS / 4,
    ]
    times = {}
    checksums = {}
    command("clang", "-O3", "benchmarks/reference.c", "-o", tmp / "reference")
    for name, exe in [("rust", "target/release/kernel"), ("clang", tmp / "reference")]:
        lines = command(exe, path, str(REPEATS), str(RUNS), str(span)).splitlines()
        assert len(lines) == RUNS
        times[name] = []
        for line in lines:
            ns, *checksum = map(float, line.split())
            assert checksum == expected
            checksums[name] = checksum
            times[name].append(int(ns))
    spans = list(zip(x.reshape(-1, span), w.reshape(-1, span)))
    for name, dot in [("numpy", np.dot), ("scipy", ddot)]:
        times[name] = []
        for run in range(-2, RUNS):
            mass = total = 0.0
            start = time.perf_counter_ns()
            for _ in range(REPEATS):
                for xs, ws in spans:
                    mass += ws.sum()
                    total += dot(xs, ws)
            elapsed = time.perf_counter_ns() - start
            assert [mass, total] == expected
            checksums[name] = [float(mass), float(total)]
            if run >= 0:
                times[name].append(elapsed)
    med = {k: statistics.median(v) for k, v in times.items()}
    cpu = (
        command("sysctl", "-n", "machdep.cpu.brand_string")
        if platform.system() == "Darwin"
        else platform.processor()
    )
    result = {
        "host": platform.platform(),
        "cpu": cpu,
        "rust": command("rustc", "-V"),
        "clang": command("clang", "--version").splitlines()[0],
        "python": platform.python_version(),
        "numpy": np.__version__,
        "scipy": scipy.__version__,
        "rasterio": rasterio.__version__,
        "gdal": rasterio.__gdal_version__,
        "shapely": sh.__version__,
        "pyarrow": pa.__version__,
        "source": URL,
        "sha256": SHA,
        "pixels": x.size,
        "span": span,
        "repeats": REPEATS,
        "warmups": 2,
        "runs": RUNS,
        "checksums_mass_sum": checksums,
        "samples_ns": times,
        "median_ns": med,
        "speedup_vs": {k: v / med["rust"] for k, v in med.items() if k != "rust"},
    }
    print(span, med, result["speedup_vs"], expected)
    return result


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d:
        tmp = Path(d)
        src = tmp / "sample.tif"
        if os.getenv("ZONAL_SAMPLE"):
            shutil.copyfile(os.environ["ZONAL_SAMPLE"], src)
        else:
            urllib.request.urlretrieve(URL, src)
        assert hashlib.sha256(src.read_bytes()).hexdigest() == SHA
        with rasterio.open(src) as ds:
            red, green = ds.read([1, 2])
            profile = ds.profile
        integration(tmp, red, green, profile)
        results = {
            name: benchmark(tmp, red, green, span)
            for name, span in [("rows", 128), ("tile", 128 * 128)]
        }
        Path("benchmarks/results.json").write_text(json.dumps(results, indent=2) + "\n")
