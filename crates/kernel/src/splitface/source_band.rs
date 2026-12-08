//! Private source carrier and boundary proofs, not a supported cut route.

use solidcore_record::brep::{Face, Surface};

pub(super) mod atlas;
pub(super) mod generated;
pub(super) mod joins;
pub(super) mod orientation;
pub(super) mod prism_orientation;
mod rim;
pub(super) mod section;
mod trim;
#[cfg(test)]
pub(super) use trim::seamed_loop;

#[cfg(test)]
pub(super) mod selector_tests;

/// Bounds for the two physical rims in axial parameter order, separate from the seam join bound.
///
/// Requires a structurally validated record. The distance bounds do not use
/// the shell's global orientation.
pub(super) fn source_rim_bounds(record: &solidcore_record::brep::Brep, face: u32) -> Option<[f64; 2]> {
    rim::bounds(record, face)
}

#[derive(Debug)]
pub(super) struct Carrier {
    /// Radial separation bound in mm, including the label frame's deviation from orthonormal.
    pub(super) radial_error: f64,
    /// World-axis coordinate enclosures of the two ends, in axial parameter order.
    pub(super) axial: [[f64; 2]; 2],
    axis: usize,
    sweep_ccw: bool,
}

/// Prove a full-turn ruled carrier, restricted to a world-aligned cylinder axis and four
/// quadratic Bézier spans. No topological or material-side claims are made here.
pub(super) fn carrier(face: &Face, budget: f64) -> Option<Carrier> {
    carrier_over(face, face.domain, budget)
}

// For a generated face the atlas proof works on the form's full knot box, not its
// modeled trim domain. The source entry above still requires its original face domain.
fn carrier_over(face: &Face, domain: [[f64; 2]; 2], budget: f64) -> Option<Carrier> {
    let Surface::Cylinder { frame, radius } = &face.surface else { return None };
    let Surface::RationalSpline { u_knots, v_knots, homogeneous } = face.nurbs.as_ref()? else { return None };
    if !(*radius > 0.0 && radius.is_finite() && budget > 0.0 && budget.is_finite())
        || !frame.origin.into_iter().chain(frame.x_axis).chain(frame.y_axis).all(f64::is_finite)
    {
        return None;
    }
    // Project onto the world plane perpendicular to the axis. Require that the label's two
    // frame vectors actually span that plane; a merely near-zero tilt is not treated as zero.
    let k = (0..3).find(|&k| frame.x_axis[k] == 0.0 && frame.y_axis[k] == 0.0)?;
    let [i, j] = [(k + 1) % 3, (k + 2) % 3];
    let in_plane = |v: [f64; 3]| [I::point(v[i]), I::point(v[j])];
    let (x, y) = (in_plane(frame.x_axis), in_plane(frame.y_axis));
    // For the label's planar matrix A, bound ||AᵀA − I||₂ by its maximum absolute row
    // sum. If < 1 this also proves the axes span the plane. Each singular value then
    // differs from one by at most this bound, so the label's ellipse differs from the
    // nominal circle (using A's orthogonal polar factor) by at most radius * bound.
    let one = I::point(1.0);
    let skew = I::point(dot(x, y)?.abs_upper());
    let drift = I::point(dot(x, x)?.sub(one)?.abs_upper().max(dot(y, y)?.sub(one)?.abs_upper())).add(skew)?;
    if drift.hi >= 1.0 {
        return None;
    }

    let angular_u = span_bounds(u_knots, v_knots, domain).is_some();
    if !angular_u {
        span_bounds(v_knots, u_knots, [domain[1], domain[0]])?;
    }
    let (rows, cols) = if angular_u { (9, 2) } else { (2, 9) };
    if homogeneous.len() != rows || homogeneous.iter().any(|row| row.len() != cols) {
        return None;
    }
    let h = |a: usize, b: usize| if angular_u { homogeneous[a][b] } else { homogeneous[b][a] };
    let mut planar = [([I::point(0.0); 2], I::point(0.0)); 9];
    let mut axial = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    let mut min_weight = f64::INFINITY;
    for (a, (p, w)) in planar.iter_mut().enumerate() {
        let [q, r] = [h(a, 0), h(a, 1)];
        if !q.into_iter().chain(r).all(f64::is_finite) || q[3] <= 0.0 || q[3] != r[3] || q[i] != r[i] || q[j] != r[j] {
            return None;
        }
        // Matching radial coordinates and weights make the projected curve independent of
        // the axial parameter, not just close to independent at the two ends.
        *w = I::point(q[3]);
        min_weight = min_weight.min(q[3]);
        let offset = |d| I::point(q[d]).sub(I::point(frame.origin[d]).mul(*w)?);
        *p = [offset(i)?, offset(j)?];
        for (end, h) in [q, r].into_iter().enumerate() {
            let z = I::point(h[k]).div_pos(*w)?;
            axial[end][0] = axial[end][0].min(z.lo);
            axial[end][1] = axial[end][1].max(z.hi);
        }
    }
    // Along the axial parameter the map is affine with strict slope of one sign, because
    // the end enclosures are disjoint. Each end stays within the original length budget.
    if !(axial[0][1] < axial[1][0] || axial[1][1] < axial[0][0]) {
        return None;
    }
    for [lo, hi] in axial {
        if I::point(hi).sub(I::point(lo))?.hi >= budget {
            return None;
        }
    }
    if h(0, 0) != h(8, 0) || h(0, 1) != h(8, 1) {
        return None;
    }

    let radius = I::point(*radius);
    let radius_sq = radius.mul(radius)?;
    let min_weight = I::point(min_weight);
    let denominator = min_weight.mul(min_weight)?.mul(radius)?;
    let sign = det(planar[0].0, planar[1].0)?.sign()?;
    let mut radial_error: f64 = 0.0;
    for a in [0, 2, 4, 6] {
        let [(p0, w0), (p1, w1), (p2, w2)] = [planar[a], planar[a + 1], planar[a + 2]];
        check_turn([p0, p1, p2], sign)?;
        let defect = |a, b, wa: I, wb: I| dot(a, b)?.sub(radius_sq.mul(wa)?.mul(wb)?);
        // Coefficients of P·P − radius² W², in the degree-four Bernstein basis.
        let middle = defect(p0, p2, w0, w2)?.add(I::point(2.0).mul(defect(p1, p1, w1, w1)?)?)?.div_pos(I::point(3.0))?;
        for c in [defect(p0, p0, w0, w0)?, defect(p0, p1, w0, w1)?, middle, defect(p1, p2, w1, w2)?, defect(p2, p2, w2, w2)?] {
            // |r−R| = |P·P−R²W²| / (W²(r+R)), with r+R ≥ R.
            radial_error = radial_error.max(I::point(c.abs_upper()).div_pos(denominator)?.hi);
        }
    }
    radial_error = I::point(radial_error).add(radius.mul(drift)?)?.hi;
    (radial_error < budget && radial_error < radius.lo).then_some(Carrier { radial_error, axial, axis: k, sweep_ccw: sign })
}

/// Four clamped quadratic spans (only C0 knot joins) by one clamped linear span.
/// The active rectangle must cover every span; the knots do not prove trim coverage.
fn span_bounds(angular: &[f64], axial: &[f64], domain: [[f64; 2]; 2]) -> Option<()> {
    let &[s, s1, t, t1] = axial else { return None };
    (s.is_finite() && t.is_finite() && s < t && [s1, t1] == [s, t] && domain == [quadratic_domain(angular)?, [s, t]]).then_some(())
}

fn quadratic_domain(knots: &[f64]) -> Option<[f64; 2]> {
    let &[a, a1, a2, b, b1, c, c1, d, d1, e, e1, e2] = knots else { return None };
    (a.is_finite() && e.is_finite() && a < b && b < c && c < d && d < e && [a1, a2, b1, c1, d1, e1, e2] == [a, a, b, c, d, e, e]).then_some([a, e])
}

/// For positive weights, certify strict angular travel of less than π in the given direction.
fn check_turn([p0, p1, p2]: [[I; 2]; 3], sign: bool) -> Option<()> {
    // The three Bernstein coefficients of det(P, P') have the signs of these
    // determinants. The rational denominator is positive and cancels from the sign.
    if [det(p0, p1)?.sign()?, det(p0, p2)?.sign()?, det(p1, p2)?.sign()?] != [sign; 3] {
        return None;
    }
    // The span lies in P1's open half-plane by the convex hull property. Four such
    // continuous spans with common handedness and exact closure have winding exactly ±1.
    (dot(p0, p1)?.lo > 0.0 && dot(p1, p1)?.lo > 0.0 && dot(p2, p1)?.lo > 0.0).then_some(())
}

fn dot([a, b]: [I; 2], [c, d]: [I; 2]) -> Option<I> {
    a.mul(c)?.add(b.mul(d)?)
}

fn det([a, b]: [I; 2], [c, d]: [I; 2]) -> Option<I> {
    a.mul(d)?.sub(b.mul(c)?)
}

/// Outward scalar enclosure local to this coefficient proof. Each primitive rounds both
/// extremes outwards (including subnormal results); non-finite enclosures are inconclusive.
#[derive(Clone, Copy)]
struct I {
    lo: f64,
    hi: f64,
}

impl I {
    fn point(a: f64) -> Self {
        Self { lo: a, hi: a }
    }

    fn rounded(lo: f64, hi: f64) -> Option<Self> {
        let (lo, hi) = (lo.next_down(), hi.next_up());
        (lo.is_finite() && hi.is_finite() && lo <= hi).then_some(Self { lo, hi })
    }

    fn add(self, other: Self) -> Option<Self> {
        Self::rounded(self.lo + other.lo, self.hi + other.hi)
    }

    fn sub(self, other: Self) -> Option<Self> {
        Self::rounded(self.lo - other.hi, self.hi - other.lo)
    }

    fn mul(self, other: Self) -> Option<Self> {
        let [a, b, c, d] = [self.lo * other.lo, self.lo * other.hi, self.hi * other.lo, self.hi * other.hi];
        Self::rounded(a.min(b).min(c).min(d), a.max(b).max(c).max(d))
    }

    fn div_pos(self, other: Self) -> Option<Self> {
        if other.lo <= 0.0 {
            return None;
        }
        let [a, b, c, d] = [self.lo / other.lo, self.lo / other.hi, self.hi / other.lo, self.hi / other.hi];
        Self::rounded(a.min(b).min(c).min(d), a.max(b).max(c).max(d))
    }

    fn sign(self) -> Option<bool> {
        if self.lo > 0.0 {
            Some(true)
        } else if self.hi < 0.0 {
            Some(false)
        } else {
            None
        }
    }

    fn abs_upper(self) -> f64 {
        self.lo.abs().max(self.hi.abs())
    }
}
