# Empirical inputs

Verified on 2026-12-31. Hashes are SHA-256 over the files as committed.

| File | Rows | Columns | Bands | Bytes | SHA-256 |
| --- | ---: | ---: | ---: | ---: | --- |
| [RGB.byte.tif](RGB.byte.tif) | 718 | 791 | 3 | 1,745,956 | `d7cbe932c7ed74a627706a9e9df99f706df3e5abc7d45a49e9d00677a6b09eb4` |
| [sipp1991_401k.csv](sipp1991_401k.csv) | 9,915 | 14 | n/a | 510,098 | `d4d4a8a4a06f7ebf89b9b9b96139ef0c2ca31178be728770d6c747f8dc8f51c4` |

## Rasterio RGB sample

VERIFIED against the [upstream TIFF](https://raw.githubusercontent.com/rasterio/rasterio/9b7ca10b75ca43ed2a27d79f38ab42c6e97124fe/tests/data/RGB.byte.tif) at Rasterio revision `9b7ca10b75ca43ed2a27d79f38ab42c6e97124fe`. The local copy is byte-identical. The base image contains 567,938 pixels per band, unsigned byte samples, a zero nodata tag and an EPSG:32618 grid. The vintage is the pinned repository snapshot. The acquisition date could not be confirmed from the image metadata.

[The benchmark](../benchmarks/check.py) creates temporary single-band TIFFs with the original grid. Red divided by 256 is exactly representable in binary32. Green supplies numerical weights, with zero contributing no mass. The window and hole are controlled geometry in pixel coordinates, independent of any administrative boundary. No resampling or pixel replication is used to enlarge the window.

## 1991 Survey of Income and Program Participation

VERIFIED against [VC2015's public research extract](https://raw.githubusercontent.com/VC2015/DMLonGitHub/b91cbf96c01eccd73367fbd6601ecdd7aa78403b/sipp1991.dta) at revision `b91cbf96c01eccd73367fbd6601ecdd7aa78403b`. The source Stata file has SHA-256 `1123d5f0abf6adae1d8e200f756d2a22b0ce0ce30cb228e69342a0098e57b4b2`. The staged `/tmp/sota-data/sipp1991_401k.csv` was copied unchanged. A pandas read with categorical conversion disabled matched all column names, row order and numeric values. The row count excludes the header.

The [DoubleML study description](https://docs.doubleml.org/stable/examples/py_double_ml_pension.html) identifies the 1991 survey and the 1990 reference year. Stata labels identify `age` as household head age and `fsize` as household size. Using the latter as a frequency weight describes this sample only. The table has no coordinates and is used separately from the imagery.
