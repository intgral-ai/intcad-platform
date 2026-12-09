//! Complete agreement of the two routed rational rims with their affine pcurve lifts.

use solidcore_record::brep::{Brep, Curve, Surface};

use super::{I, check_turn, quadratic_domain, trim::seamed_loop};

type H = [f64; 4];

pub(super) fn bounds(record: &Brep, face_id: u32) -> Option<[f64; 2]> {
    let seam = seamed_loop(record, face_id)?;
    let face = record.faces.get(face_id as usize)?;
    let Surface::Cylinder { frame, radius } = &face.surface else { return None };
    let Surface::RationalSpline { u_knots, homogeneous, .. } = face.parameters() else { return None };
    let u_breaks = breaks(u_knots)?;
    let i = (seam.carrier.axis + 1) % 3;
    let j = (seam.carrier.axis + 2) % 3;
    let radial = |p: H| {
        let local = |d: usize| I::point(p[d]).sub(I::point(frame.origin[d]).mul(I::point(p[3]))?);
        Some([local(i)?, local(j)?])
    };
    let mut errors = [0.0; 2];
    for (height, rim) in seam.rims.into_iter().enumerate() {
        let edge = record.edges.get(rim.edge as usize)?;
        let Curve::RationalSpline { knots, homogeneous: points } = edge.parameters() else { return None };
        if quadratic_domain(knots)? != edge.interval {
            return None;
        }
        let mut t_breaks = breaks(knots)?;
        let mut physical: [H; 9] = points.as_slice().try_into().ok()?;
        // Prove physical closure, rather than inferring it from a common topological vertex.
        if physical[0] != physical[8] {
            return None;
        }
        if rim.angular[0] > rim.angular[1] {
            // Normalize both sequences to increasing chart angle, not edge parameter.
            physical.reverse();
            t_breaks.reverse();
        }
        let carrier: [H; 9] = std::array::from_fn(|row| homogeneous[row][height]);
        let mut paired_error: f64 = 0.0;
        let mut rate: f64 = 0.0;
        for span in 0..4 {
            let offset = span * 2;
            let [a, b, c] = [physical[offset], physical[offset + 1], physical[offset + 2]];
            check_turn([radial(a)?, radial(b)?, radial(c)?], seam.carrier.sweep_ccw)?;
            let chart = [carrier[offset], carrier[offset + 1], carrier[offset + 2]];
            paired_error = paired_error.max(coincident_span_error(chart, [a, b, c])?);
            rate = rate.max(l1_rate(chart, I::point(u_breaks[span + 1]).sub(I::point(u_breaks[span]))?)?);
        }
        // The matched spans define an exact piecewise-affine warp from each active edge
        // knot to its paired carrier knot. The actual pcurve angle minus warped angle is
        // affine between successive edge knots; its maximum is bounded at the nodes.
        let shift = angular_shift(edge.interval, rim.angular, t_breaks, u_breaks)?;
        // The carrier is continuous across its four spans. A uniform Lipschitz bound
        // applies across the union, including both cells at an uncertain preimage.
        // This does not assume the actual lift and the warp evaluate the same cell.
        let error = I::point(paired_error).add(I::point(rate).mul(I::point(shift))?)?.hi;
        // Anchor the physical lift to the same seam branch: the pointwise comparison is
        // tighter than the carrier's distance to the axis (no antipodal/axis ambiguity).
        let radius_floor = I::point(*radius).sub(I::point(seam.carrier.radial_error))?.lo;
        if !(error < edge.tolerance && error < record.tolerance && error < radius_floor) {
            return None;
        }
        errors[height] = error;
    }
    Some(errors)
}

fn breaks(knots: &[f64]) -> Option<[f64; 5]> {
    let &[a, _, _, b, _, c, _, d, _, e, _, _] = knots else { return None };
    Some([a, b, c, d, e])
}

fn angular_shift([lo, hi]: [f64; 2], [start, end]: [f64; 2], edge: [f64; 5], chart: [f64; 5]) -> Option<f64> {
    let t_min = I::point(lo);
    let width = I::point(hi).sub(t_min)?;
    let start = I::point(start);
    let travel = I::point(end).sub(start)?;
    let mut error: f64 = 0.0;
    for (t, u) in edge.into_iter().zip(chart) {
        let fraction = I::point(t).sub(t_min)?.div_pos(width)?;
        let actual = start.add(fraction.mul(travel)?)?;
        error = error.max(actual.sub(I::point(u))?.abs_upper());
    }
    Some(error)
}

fn min_weight(span: [H; 3]) -> I {
    I::point(span[0][3].min(span[1][3]).min(span[2][3]))
}

/// Rational curve separation at the same normalized Bézier parameter. The cross-multiplied
/// numerator is quartic: coefficients of B_i^2 B_j^2 are C(2,i) C(2,j) / C(4,i+j).
pub(super) fn coincident_span_error(chart: [H; 3], edge: [H; 3]) -> Option<f64> {
    const QUAD: [f64; 3] = [1.0, 2.0, 1.0];
    const QUARTIC: [f64; 5] = [1.0, 4.0, 6.0, 4.0, 1.0];
    let denominator = min_weight(chart).mul(min_weight(edge))?;
    let mut l1 = I::point(0.0);
    for d in 0..3 {
        let mut numerator = [I::point(0.0); 5];
        for (i, p) in chart.iter().enumerate() {
            for (j, q) in edge.iter().enumerate() {
                let term = I::point(p[d]).mul(I::point(q[3]))?.sub(I::point(q[d]).mul(I::point(p[3]))?)?;
                numerator[i + j] = numerator[i + j].add(term.mul(I::point(QUAD[i] * QUAD[j]))?)?;
            }
        }
        let mut sup: f64 = 0.0;
        for (sum, divisor) in numerator.into_iter().zip(QUARTIC) {
            sup = sup.max(sum.div_pos(I::point(divisor))?.abs_upper());
        }
        l1 = l1.add(I::point(sup).div_pos(denominator)?)?;
    }
    Some(l1.hi)
}

/// L1 speed in the original carrier knot coordinate. For N/W, use |N'|/W +
/// |N|·|W'|/W². The homogeneous derivative is linear, with coefficients
/// 2·(p[i+1]−p[i]) / knot_width.
fn l1_rate(span: [H; 3], width: I) -> Option<f64> {
    let derivative = |d: usize| {
        let mut sup: f64 = 0.0;
        for [a, b] in [[span[0], span[1]], [span[1], span[2]]] {
            let coeff = I::point(b[d]).sub(I::point(a[d]))?.mul(I::point(2.0))?.div_pos(width)?;
            sup = sup.max(coeff.abs_upper());
        }
        Some(I::point(sup))
    };
    let w = min_weight(span);
    let w_sq = w.mul(w)?;
    let dw = derivative(3)?;
    let mut speed = I::point(0.0);
    for (d, (a, (b, c))) in span[0][..3].iter().zip(span[1][..3].iter().zip(span[2][..3].iter())).enumerate() {
        let n = I::point(a.abs().max(b.abs()).max(c.abs()));
        speed = speed.add(derivative(d)?.div_pos(w)?)?.add(n.mul(dw)?.div_pos(w_sq)?)?;
    }
    Some(speed.hi)
}
