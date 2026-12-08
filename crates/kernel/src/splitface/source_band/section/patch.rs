//! Small tensor-box enclosure for paired carrier charts.

use solidcore_record::brep::{Face, Surface};

use super::super::{I, atlas::Chart};

pub(super) struct Net<'a> {
    chart: &'a Chart,
    points: &'a [Vec<[f64; 4]>],
}

impl<'a> Net<'a> {
    pub(super) fn new(face: &'a Face, chart: &'a Chart) -> Option<Self> {
        let Surface::RationalSpline { homogeneous, .. } = face.parameters() else { return None };
        Some(Self { chart, points: homogeneous })
    }

    fn h(&self, u: usize, v: usize) -> [f64; 4] {
        if self.chart.angular_axis == 0 { self.points[u][v] } else { self.points[v][u] }
    }

    /// `knots` may be the paired chart's knots: the same local span fractions
    /// evaluate this net. Closed clipping at a knot encloses both candidates.
    pub(super) fn enclose(&self, knots: [f64; 5], u: [f64; 2], v: [f64; 2]) -> Option<[I; 3]> {
        let axial = self.chart.axial_knots;
        if !(knots[0] <= u[0] && u[0] <= u[1] && u[1] <= knots[4] && axial[0] <= v[0] && v[0] <= v[1] && v[1] <= axial[1]) {
            return None;
        }
        let v = [unit(v[0], axial)?, unit(v[1], axial)?];
        let mut result = [I { lo: f64::INFINITY, hi: f64::NEG_INFINITY }; 3];
        for cell in 0..4 {
            let range = [knots[cell], knots[cell + 1]];
            let [lo, hi] = [u[0].max(range[0]), u[1].min(range[1])];
            if lo > hi {
                continue;
            }
            let (a, b) = (unit(lo, range)?, unit(hi, range)?);
            for (s, t) in [(a, a), (a, b), (b, b)] {
                for v in v {
                    let eval = |d: usize, row| {
                        let [h0, h1, h2] = [0, 1, 2].map(|k| I::point(self.h(2 * cell + k, row)[d]));
                        lerp(lerp(h0, h1, s)?, lerp(h1, h2, s)?, t)
                    };
                    // Restricted quadratic × linear homogeneous Bernstein coefficients.
                    // Their positive weights make the dehomogenized convex hull valid.
                    let coeff = |d| lerp(eval(d, 0)?, eval(d, 1)?, v);
                    let w = coeff(3)?;
                    for (j, hull) in result.iter_mut().enumerate() {
                        let x = coeff(j)?.div_pos(w)?;
                        hull.lo = hull.lo.min(x.lo);
                        hull.hi = hull.hi.max(x.hi);
                    }
                }
            }
        }
        result.iter().all(|p| p.lo.is_finite() && p.hi.is_finite()).then_some(result)
    }
}

pub(super) fn unit(x: f64, [lo, hi]: [f64; 2]) -> Option<I> {
    if x == lo {
        Some(I::point(0.0))
    } else if x == hi {
        Some(I::point(1.0))
    } else {
        let lo = I::point(lo);
        I::point(x).sub(lo)?.div_pos(I::point(hi).sub(lo)?)
    }
}

pub(super) fn lerp(a: I, b: I, t: I) -> Option<I> {
    a.add(b.sub(a)?.mul(t)?)
}
