//! Local generated-edge lift proof. No source-atlas association or containment claim.

use solidcore_record::brep::{Curve, Curve2, Edge, Face, OrientedEdge, Surface};

use super::{I, quadratic_domain, span_bounds};

// Quadratic angular × linear axial composed with a cubic, cross-multiplied by a quadratic.
const MAX_DEGREE: usize = 11;
const MAX_DEPTH: usize = 14;
const MAX_NODES: usize = 1024;

/// Bound the actual pcurve lift versus its 3D edge in the same active edge parameter.
/// The caller supplies the edge referenced by the use; this routine does not audit incidence.
/// `record_budget` is the original record tolerance or a tighter caller limit.
/// Angular U and V are normalized locally; this does not certify loop orientation or
/// match the generated atlas to the selected native source. Shell orientation is not inferred.
pub(in crate::splitface) fn lift_bound(face: &Face, use_: &OrientedEdge, edge: &Edge, record_budget: f64) -> Option<f64> {
    if ![edge.tolerance, record_budget].into_iter().all(|x| x.is_finite() && x > 0.0) {
        return None;
    }
    let budget = record_budget.min(edge.tolerance);
    if !matches!(face.surface, Surface::Cylinder { .. }) {
        return None;
    }
    let Surface::RationalSpline { u_knots, v_knots, homogeneous } = face.parameters() else { return None };
    let full = |angular: &[f64], axial: &[f64]| {
        let &[a, _, _, b] = axial else { return None };
        let domain = [quadratic_domain(angular)?, [a, b]];
        span_bounds(angular, axial, domain)?;
        Some(domain)
    };
    let (angular, axis, dom) = if let Some(dom) = full(u_knots, v_knots) { (u_knots, 0, dom) } else { (v_knots, 1, full(v_knots, u_knots)?) };
    let (rows, cols) = if axis == 0 { (9, 2) } else { (2, 9) };
    if homogeneous.len() != rows
        || homogeneous.iter().any(|r| r.len() != cols)
        || !homogeneous.iter().flatten().all(|p| p[3] > 0.0 && p.iter().all(|x| x.is_finite()))
    {
        return None;
    }
    let h = |a: usize, b: usize| if axis == 0 { homogeneous[a][b] } else { homogeneous[b][a] };
    let cells: [Cell; 4] = std::array::from_fn(|s| {
        let k = [0, 3, 5, 7, 11];
        Cell { angular: [angular[k[s]], angular[k[s + 1]]], net: std::array::from_fn(|i| h(2 * s + i / 2, i % 2)) }
    });
    let Curve2::Spline { knots, points } = &use_.pcurve else { return None };
    let [lo, hi] = edge.interval;
    if !matches!(points.len(), 2 | 13)
        || !(lo.is_finite() && hi.is_finite() && lo < hi)
        || !points.iter().all(|p| (0..2).all(|d| dom[d][0] <= p[d ^ axis] && p[d ^ axis] <= dom[d][1]))
    {
        return None;
    }
    let (degree, breaks, count, physical, edge_degree, physical_domain) = match edge.parameters() {
        Curve::Line { start, end } if points.len() == 2 && knots == &[lo, lo, hi, hi] => {
            if points[0][axis] != points[1][axis] || points[0][1 - axis] == points[1][1 - axis] {
                return None;
            }
            let [x, y, z] = *start;
            let [a, b, c] = *end;
            (1, [lo, hi, 0.0, 0.0, 0.0], 1, [[x, y, z, 1.0], [a, b, c, 1.0], [0.0; 4]], 1, [0.0, 1.0])
        }
        Curve::RationalSpline { knots: edge_knots, homogeneous } if points.len() == 13 && knots.len() == 17 && homogeneous.len() == 3 => {
            let &[a, a1, a2, b, b1, b2] = edge_knots.as_slice() else { return None };
            let [k1, k2, k3] = [knots[4], knots[7], knots[10]];
            if !(a.is_finite() && b.is_finite() && a <= lo && hi <= b && [a1, a2, b1, b2] == [a, a, b, b])
                || knots != &[lo, lo, lo, lo, k1, k1, k1, k2, k2, k2, k3, k3, k3, hi, hi, hi, hi]
                || !(lo < k1 && k1 < k2 && k2 < k3 && k3 < hi)
            {
                return None;
            }
            let increasing = points[0][axis] < points[12][axis];
            if !points.windows(2).all(|p| if increasing { p[0][axis] < p[1][axis] } else { p[0][axis] > p[1][axis] }) {
                return None;
            }
            (3, [lo, k1, k2, k3, hi], 4, homogeneous.as_slice().try_into().ok()?, 2, [a, b])
        }
        _ => return None,
    };
    let physical = &physical[..=edge_degree];
    if !physical.iter().all(|p| p[3] > 0.0 && p.iter().all(|x| x.is_finite())) {
        return None;
    }
    let weight = physical.iter().map(|p| p[3]).fold(f64::INFINITY, f64::min);
    let physical: [Poly; 4] = std::array::from_fn(|d| Poly::from_values(physical.iter().map(|p| p[d])));
    let mut remaining = MAX_NODES;
    let mut bound: f64 = 0.0;
    for (i, b) in breaks[..=count].windows(2).enumerate() {
        let p = &points[degree * i..=degree * (i + 1)];
        let uv = [Poly::from_values(p.iter().map(|p| p[axis])), Poly::from_values(p.iter().map(|p| p[1 - axis]))];
        let first = coordinate(I::point(b[0]), physical_domain)?;
        let last = coordinate(I::point(b[1]), physical_domain)?;
        let [x, y, z, w] = physical;
        let xyz = [x.restrict(first, last)?, y.restrict(first, last)?, z.restrict(first, last)?, w.restrict(first, last)?];
        bound = bound.max(verify(Node { uv, xyz }, &cells, dom[1], weight, budget, MAX_DEPTH, &mut remaining)?);
    }
    Some(bound)
}

struct Cell {
    angular: [f64; 2],
    net: [[f64; 4]; 6],
}

#[derive(Clone, Copy)]
struct Node {
    uv: [Poly; 2],
    xyz: [Poly; 4],
}

fn verify(node: Node, cells: &[Cell; 4], axial: [f64; 2], weight: f64, budget: f64, depth: usize, remaining: &mut usize) -> Option<f64> {
    *remaining = remaining.checked_sub(1)?;
    let [lo, hi] = node.uv[0].hull();
    let mut occupied = false;
    let mut error: f64 = 0.0;
    for cell in cells {
        // Closed intersection deliberately checks both cells when the hull straddles a knot.
        if lo <= cell.angular[1] && hi >= cell.angular[0] {
            occupied = true;
            error = error.max(cell_error(node, cell, axial, weight)?);
        }
    }
    if !occupied {
        return None;
    }
    if error < budget {
        return Some(error);
    }
    let depth = depth.checked_sub(1)?;
    let [u, v] = node.uv;
    let [x, y, z, w] = node.xyz;
    let ([u0, u1], [v0, v1]) = (u.halves()?, v.halves()?);
    let ([x0, x1], [y0, y1], [z0, z1], [w0, w1]) = (x.halves()?, y.halves()?, z.halves()?, w.halves()?);
    let left = verify(Node { uv: [u0, v0], xyz: [x0, y0, z0, w0] }, cells, axial, weight, budget, depth, remaining)?;
    let right = verify(Node { uv: [u1, v1], xyz: [x1, y1, z1, w1] }, cells, axial, weight, budget, depth, remaining)?;
    Some(left.max(right))
}

fn cell_error(node: Node, cell: &Cell, axial: [f64; 2], weight: f64) -> Option<f64> {
    let [u, v] = node.uv;
    let u = u.map(|x| coordinate(x, cell.angular))?;
    let v = v.map(|x| coordinate(x, axial))?;
    let uc = u.map(|x| I::point(1.0).sub(x))?;
    let vc = v.map(|x| I::point(1.0).sub(x))?;
    let angular = [uc.mul(uc)?, u.mul(uc)?.map(|x| x.mul(I::point(2.0)))?, u.mul(u)?];
    let basis = [angular[0].mul(vc)?, angular[0].mul(v)?, angular[1].mul(vc)?, angular[1].mul(v)?, angular[2].mul(vc)?, angular[2].mul(v)?];
    let lift = |d: usize| {
        let mut p = Poly::zero(basis[0].degree);
        for (b, h) in basis.into_iter().zip(cell.net) {
            p = p.zip(b.map(|x| x.mul(I::point(h[d])))?, I::add)?;
        }
        Some(p)
    };
    // Outside this cell its polynomial extension need not have positive weights. But
    // only the subset actually in this cell uses the residual; on that subset both
    // underlying Bernstein bases are nonnegative and their denominators have these floors.
    let w_cell = cell.net.iter().map(|p| p[3]).fold(f64::INFINITY, f64::min);
    let denominator = I::point(w_cell).mul(I::point(weight))?;
    let w = lift(3)?;
    let mut error = I::point(0.0);
    for d in 0..3 {
        let numerator = lift(d)?.mul(node.xyz[3])?.zip(node.xyz[d].mul(w)?, I::sub)?;
        let [lo, hi] = numerator.hull();
        error = error.add(I::point(lo.abs().max(hi.abs())).div_pos(denominator)?)?;
    }
    Some(error.hi)
}

fn coordinate(x: I, [lo, hi]: [f64; 2]) -> Option<I> {
    let lo = I::point(lo);
    x.sub(lo)?.div_pos(I::point(hi).sub(lo)?)
}

/// Fixed-size Bernstein coefficients used only inside this certificate.
#[derive(Clone, Copy)]
struct Poly {
    degree: usize,
    c: [I; MAX_DEGREE + 1],
}

impl Poly {
    fn zero(degree: usize) -> Self {
        Self { degree, c: [I::point(0.0); MAX_DEGREE + 1] }
    }

    fn from_values(values: impl ExactSizeIterator<Item = f64>) -> Self {
        let mut p = Self::zero(values.len() - 1);
        for (c, v) in p.c.iter_mut().zip(values) {
            *c = I::point(v);
        }
        p
    }

    fn hull(self) -> [f64; 2] {
        self.c[..=self.degree].iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| [lo.min(x.lo), hi.max(x.hi)])
    }

    fn map(mut self, f: impl Fn(I) -> Option<I>) -> Option<Self> {
        for c in &mut self.c[..=self.degree] {
            *c = f(*c)?;
        }
        Some(self)
    }

    fn zip(mut self, other: Self, f: fn(I, I) -> Option<I>) -> Option<Self> {
        if self.degree != other.degree {
            return None;
        }
        for (a, b) in self.c[..=self.degree].iter_mut().zip(other.c) {
            *a = f(*a, b)?;
        }
        Some(self)
    }

    fn mul(self, other: Self) -> Option<Self> {
        let degree = self.degree + other.degree;
        if degree > MAX_DEGREE {
            return None;
        }
        let mut p = Self::zero(degree);
        for i in 0..=self.degree {
            for j in 0..=other.degree {
                let scale = I::point(choose(self.degree, i) * choose(other.degree, j)).div_pos(I::point(choose(degree, i + j)))?;
                p.c[i + j] = p.c[i + j].add(self.c[i].mul(other.c[j])?.mul(scale)?)?;
            }
        }
        Some(p)
    }

    // Blossom at combinations of two interval endpoints (only lines/quadratics here).
    fn restrict(self, a: I, b: I) -> Option<Self> {
        let mut p = Self::zero(self.degree);
        let ab = |x, y| lerp(self.c[0], self.c[1], x).and_then(|q| lerp(q, lerp(self.c[1], self.c[2], x)?, y));
        match self.degree {
            1 => {
                p.c[0] = lerp(self.c[0], self.c[1], a)?;
                p.c[1] = lerp(self.c[0], self.c[1], b)?;
            }
            2 => {
                p.c[0] = ab(a, a)?;
                p.c[1] = ab(a, b)?;
                p.c[2] = ab(b, b)?;
            }
            _ => return None,
        }
        Some(p)
    }

    fn halves(mut self) -> Option<[Self; 2]> {
        let mut left = Self::zero(self.degree);
        let mut right = left;
        left.c[0] = self.c[0];
        right.c[self.degree] = self.c[self.degree];
        for step in 1..=self.degree {
            let last = self.degree - step;
            for i in 0..=last {
                self.c[i] = self.c[i].add(self.c[i + 1])?.mul(I::point(0.5))?;
            }
            left.c[step] = self.c[0];
            right.c[last] = self.c[last];
        }
        Some([left, right])
    }
}

fn lerp(a: I, b: I, t: I) -> Option<I> {
    a.add(t.mul(b.sub(a)?)?)
}

// All arguments are at most MAX_DEGREE; integer products and f64 conversion are exact.
fn choose(n: usize, k: usize) -> f64 {
    (1..=k).fold(1, |c, i| c * (n + 1 - i) / i) as f64
}
