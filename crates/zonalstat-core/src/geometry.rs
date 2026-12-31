use crate::raster::Grid;
use anyhow::{Result, ensure};
use std::io::{Cursor, Read};

pub(crate) struct Edge {
    x: f64,
    y: f64,
    end: f64,
    slope: f64,
    sign: f64,
}
pub struct Zone {
    pub(crate) edges: Vec<Edge>,
    pub(crate) bounds: [u32; 4],
}

struct Wkb<'a> {
    input: Cursor<&'a [u8]>,
    little: bool,
}
impl Wkb<'_> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut v = [0; N];
        self.input.read_exact(&mut v)?;
        if !self.little {
            v.reverse()
        }
        Ok(v)
    }
    fn integer(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }
    fn number(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.bytes()?))
    }
    fn part(&mut self, g: &Grid, z: &mut Zone, child: bool) -> Result<()> {
        let order = self.bytes::<1>()?[0];
        ensure!(order <= 1, "invalid WKB byte order");
        self.little = order == 1;
        let ty = self.integer()?;
        let n = self.integer()?;
        if ty == 6 && !child {
            for _ in 0..n {
                self.part(g, z, true)?
            }
            return Ok(());
        }
        ensure!(ty == 3, "expected 2D Polygon or MultiPolygon WKB");
        let mut ring = Vec::new();
        for r in 0..n {
            ring.clear();
            let count = self.integer()?;
            ensure!(count >= 4, "short ring");
            for _ in 0..count {
                let x = (self.number()? - g.x) / g.dx;
                let y = (g.y - self.number()?) / g.dy;
                ensure!(x.is_finite() && y.is_finite(), "nonfinite coordinate");
                ring.push((x, y));
                z.bounds[0] = z.bounds[0].min(x as u32);
                z.bounds[1] = z.bounds[1].min(y as u32);
                z.bounds[2] = z.bounds[2].max(x.ceil() as u32).min(g.w);
                z.bounds[3] = z.bounds[3].max(y.ceil() as u32).min(g.h);
            }
            let (ox, oy) = ring[0];
            ensure!(ring.last() == ring.first(), "unclosed ring");
            let area: f64 = ring
                .windows(2)
                .map(|p| (p[0].0 - ox) * (p[1].1 - oy) - (p[1].0 - ox) * (p[0].1 - oy))
                .sum();
            ensure!(area.is_finite() && area != 0., "degenerate ring");
            let sign = if r == 0 {
                area.signum()
            } else {
                -area.signum()
            };
            for p in ring.windows(2) {
                let ((x, y), (u, v)) = (p[0], p[1]);
                if y == v {
                    continue;
                }
                let slope = (u - x) / (v - y);
                ensure!(slope.is_finite(), "unrepresentable edge slope");
                if y.min(v) >= g.h as f64 || y.max(v) <= 0. {
                    continue;
                }
                let (x, y, end, sign) = if y < v {
                    (x, y, v, sign)
                } else {
                    (u, v, y, -sign)
                };
                z.edges.push(Edge {
                    x,
                    y,
                    end,
                    slope,
                    sign,
                });
            }
        }
        Ok(())
    }
}
impl Zone {
    pub(crate) fn parse(g: &Grid, wkb: &[u8]) -> Result<Self> {
        let mut z = Self {
            edges: Vec::new(),
            bounds: [g.w, g.h, 0, 0],
        };
        let mut w = Wkb {
            input: Cursor::new(wkb),
            little: true,
        };
        w.part(g, &mut z, false)?;
        ensure!(w.input.position() == wkb.len() as u64, "trailing WKB bytes");
        z.edges.sort_unstable_by(|a, b| a.y.total_cmp(&b.y));
        Ok(z)
    }
    /// Fill a horizontal span with polygon areas in unit pixel coordinates.
    pub fn coverage(&self, x: u32, y: u32, row: &mut [f64]) {
        Self::integrate(self.edges.iter(), x, y, row);
    }
    pub(crate) fn integrate<'a>(
        edges: impl Iterator<Item = &'a Edge>,
        x: u32,
        y: u32,
        row: &mut [f64],
    ) {
        row.fill(0.);
        let y = y as f64;
        let mut full = 0.;
        let mut partial = false;
        for e in edges {
            if e.y >= y + 1. {
                break;
            }
            if e.end <= y {
                continue;
            }
            let top = y.max(e.y);
            let bottom = (y + 1.).min(e.end);
            let a = (e.x - x as f64) + (top - e.y) * e.slope;
            let b = (e.x - x as f64) + (bottom - e.y) * e.slope;
            let (lo, hi) = (a.min(b), a.max(b));
            if hi <= 0. {
                continue;
            }
            let d = e.sign * (bottom - top);
            // Integrate clamp(edge_x - column, 0, 1) over the clipped edge.
            // A difference array records the full prefix and partial trapezoids.
            let first = lo as usize;
            full += d;
            if first >= row.len() {
                continue;
            }
            partial = true;
            let mut prev = d;
            let stop = row.len().min(hi.ceil() as usize);
            for (j, v) in row.iter_mut().enumerate().take(stop).skip(first) {
                let left = (lo - j as f64).clamp(0., 1.);
                let right = (hi - j as f64).clamp(0., 1.);
                let frac = if hi == lo {
                    left
                } else {
                    ((right - left) * (left + right) * 0.5 + (hi - (j as f64 + 1.)).max(0.))
                        / (hi - lo)
                };
                let part = d * frac;
                *v += part - prev;
                prev = part;
            }
            if stop < row.len() {
                row[stop] -= prev
            }
        }
        let fraction = |f: f64| {
            if f <= 32. * f64::EPSILON {
                0.
            } else {
                f.min(1.)
            }
        };
        if partial {
            for v in row {
                full += *v;
                *v = fraction(full);
            }
        } else {
            row.fill(fraction(full));
        }
    }
}

pub(crate) struct Sweep<'a> {
    pending: &'a [Edge],
    band: Vec<&'a Edge>,
    next: usize,
    active: Vec<&'a Edge>,
}
impl<'a> Sweep<'a> {
    pub fn new(zone: &'a Zone) -> Self {
        Self {
            pending: &zone.edges,
            band: Vec::new(),
            next: 0,
            active: Vec::new(),
        }
    }
    pub fn band(&mut self, top: u32, bottom: u32) {
        self.band.retain(|e| e.end > top as f64);
        let n = self.pending.partition_point(|e| e.y < bottom as f64);
        self.band
            .extend(self.pending[..n].iter().filter(|e| e.end > top as f64));
        self.pending = &self.pending[n..];
    }
    pub fn is_empty(&self) -> bool {
        self.band.is_empty()
    }
    pub fn restart(&mut self) {
        self.next = 0;
        self.active.clear();
    }
    pub fn coverage(&mut self, x: u32, y: u32, row: &mut [f64]) {
        self.active.retain(|e| e.end > y as f64);
        while let Some(&edge) = self.band.get(self.next) {
            if edge.y >= y as f64 + 1. {
                break;
            }
            if edge.end > y as f64 {
                self.active.push(edge)
            }
            self.next += 1;
        }
        Zone::integrate(self.active.iter().copied(), x, y, row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagonal_conserves_triangle_area_across_spans() {
        let z = Zone {
            edges: vec![
                Edge {
                    x: 2.,
                    y: 0.,
                    slope: -1.,
                    end: 2.,
                    sign: 1.,
                },
                Edge {
                    x: 0.,
                    y: 0.,
                    slope: 0.,
                    end: 2.,
                    sign: -1.,
                },
            ],
            bounds: [0, 0, 2, 2],
        };
        let mut row = [0.; 3];
        z.coverage(0, 0, &mut row);
        assert_eq!(row, [1., 0.5, 0.]);
        z.coverage(0, 1, &mut row);
        assert_eq!(row, [0.5, 0., 0.]);
        z.coverage(1, 0, &mut row);
        assert_eq!(row, [0.5, 0., 0.]);
    }
}
