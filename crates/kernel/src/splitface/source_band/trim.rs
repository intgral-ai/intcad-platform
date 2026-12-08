//! One-loop routing and the affine seam. Physical rim interiors are checked separately.

use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Loop, OrientedEdge, OrientedFace, Shell, Surface};

use super::{Carrier, I, carrier, det, quadratic_domain, span_bounds};

pub(in crate::splitface) struct SeamedLoop {
    /// True when the shell-use normal points away from the axis. This means
    /// material is toward the axis only after proving global outwardness.
    pub(in crate::splitface) material_inside: bool,
    /// Conservative distance bound for the seam and its joins (mm), not the rims' interiors.
    pub(in crate::splitface) seam_error: f64,
    pub(super) carrier: Carrier,
    pub(super) rims: [RimUse; 2],
}

pub(super) struct RimUse {
    pub(super) edge: u32,
    /// Angular endpoints of the affine pcurve, in increasing edge parameter order.
    pub(super) angular: [f64; 2],
}

/// Verify CCW routing in the natural chart, shell incidence, and both lifts of the same
/// affine physical seam. Small seam-to-rim joins are bounded, not closed in UV by fiat.
///
/// Requires a structurally validated record. Relative incidence and trim geometry
/// also apply to an inverted shell; `material_inside` then describes its claimed side.
pub(in crate::splitface) fn seamed_loop(record: &Brep, face_id: u32) -> Option<SeamedLoop> {
    let face = record.faces.get(face_id as usize)?;
    let carrier = carrier(face, record.tolerance)?;
    let Surface::Cylinder { frame, .. } = &face.surface else { return None };
    let Surface::RationalSpline { u_knots, v_knots, homogeneous } = face.parameters() else { return None };
    // This premise only consumes angular-U charts. The unoriented carrier also accepts V,
    // but transposition changes the natural normal and the CCW routing rule below.
    span_bounds(u_knots, v_knots, face.domain)?;
    let [Loop::Edges { edges }] = face.loops.as_slice() else { return None };
    let edges: &[OrientedEdge; 4] = edges.as_slice().try_into().ok()?;
    let [Some(a), Some(b), Some(c), Some(d)] = edges.each_ref().map(|u| {
        let edge = record.edges.get(u.edge as usize)?;
        chart_side(u, edge.interval, face.domain)
    }) else {
        return None;
    };
    let routes = [a, b, c, d];
    // Left, bottom, right, top, in cyclic order (start on any side).
    if !routes.iter().enumerate().all(|(i, route)| route.side == (a.side + i) % 4) {
        return None;
    }
    let position = |side| (side + 4 - a.side) % 4;
    let at = |side| &edges[position(side)];
    if at(LEFT).edge != at(RIGHT).edge
        || at(LEFT).forward == at(RIGHT).forward
        || at(BOTTOM).edge == at(TOP).edge
        || [at(BOTTOM).edge, at(TOP).edge].contains(&at(LEFT).edge)
    {
        return None;
    }
    let physical = edges.each_ref().map(|u| record.edges.get(u.edge as usize));
    let [Some(p), Some(q), Some(r), Some(s)] = physical else { return None };
    let physical = [p, q, r, s];
    let oriented_ends = |i: usize| if edges[i].forward { physical[i].vertices } else { [physical[i].vertices[1], physical[i].vertices[0]] };
    if !(0..4).all(|i| oriented_ends(i)[1] == oriented_ends((i + 1) % 4)[0]) {
        return None;
    }

    let (shell, face_forward) = material_shell(record, face_id)?;
    for (i, (u, edge)) in edges.iter().zip(physical).enumerate() {
        let (other, other_forward) = mate(record, face_id, i, u, edge)?;
        if routes[i].side == LEFT || routes[i].side == RIGHT {
            if other != face_id || edge.vertices[0] == edge.vertices[1] {
                return None;
            }
        } else if other == face_id
            || edge.vertices[0] != edge.vertices[1]
            || (u.forward == face_forward) == (other_forward == shell_forward(shell, other)?)
        {
            return None;
        }
    }

    // The normal's radial sense in angular-U order is the product of angular winding and
    // axial direction. Express both relative to the label's axis (the frame cross product).
    let i = (carrier.axis + 1) % 3;
    let j = (carrier.axis + 2) % 3;
    let planar = |p: [f64; 3]| [I::point(p[i]), I::point(p[j])];
    let label_positive = det(planar(frame.x_axis), planar(frame.y_axis))?.sign()?;
    let angular_along_label = carrier.sweep_ccw == label_positive;
    let axial_along_label = (carrier.axial[0][1] < carrier.axial[1][0]) == label_positive;
    let material_inside = (angular_along_label == axial_along_label) == face_forward;

    let seam = physical[position(LEFT)];
    let Curve::Line { start, end } = seam.parameters() else { return None };
    // The clamped carrier is exactly periodic here, with equal weights at both axial ends.
    // Its lift along either seam is therefore the same affine function of axial coordinate.
    let [low, high] = homogeneous.first()?.as_slice() else { return None };
    let [ax_lo, ax_hi] = face.domain[1];
    let lift = |ax: f64| {
        let fraction = I::point(ax).sub(I::point(ax_lo))?.div_pos(I::point(ax_hi).sub(I::point(ax_lo))?)?;
        let [x, y, z] = affine([low[0], low[1], low[2]], [high[0], high[1], high[2]], fraction)?;
        Some([x.div_pos(I::point(low[3]))?, y.div_pos(I::point(low[3]))?, z.div_pos(I::point(low[3]))?])
    };
    let mut seam_error: f64 = 0.0;
    for side in [LEFT, RIGHT] {
        let route = routes[position(side)];
        // Pcurve controls and Edge vertices are both stored in edge parameter order.
        let bottom_tip = usize::from(route.points[1][1] < route.points[0][1]);
        for (tip, rim_side) in [(bottom_tip, BOTTOM), (1 - bottom_tip, TOP)] {
            let rim = physical[position(rim_side)];
            let vertex_id = seam.vertices[tip];
            if rim.vertices != [vertex_id; 2] {
                return None;
            }
            let vertex = record.vertices.get(vertex_id as usize)?;
            let vertex_point = finite_point(vertex.point)?;
            let line = affine(*start, *end, I::point(seam.interval[tip]))?;
            let seam_tip = lift(route.points[tip][1])?;
            let rim_tip = lift(if rim_side == BOTTOM { ax_lo } else { ax_hi })?;
            let [rim_start, rim_end] = rational_rim_ends(rim)?;
            let rim_to_vertex =
                distance_upper(rim_tip, vertex_point)?.max(distance_upper(rim_start, vertex_point)?).max(distance_upper(rim_end, vertex_point)?);
            let bound = I::point(distance_upper(seam_tip, line)?)
                .add(I::point(distance_upper(line, vertex_point)?))?
                .add(I::point(rim_to_vertex))?
                .add(I::point(carrier.radial_error))?
                .hi;
            // The first term bounds the whole lift versus line by convexity: their
            // difference is affine in the same active edge parameter. The remaining
            // terms also bound the disagreement at the shared topological endpoint.
            let budgets = [record.tolerance, seam.tolerance, rim.tolerance, vertex.tolerance];
            if !budgets.into_iter().all(|budget| budget.is_finite() && bound < budget) {
                return None;
            }
            seam_error = seam_error.max(bound);
        }
    }
    let [lo, hi] = if carrier.axial[0][1] < carrier.axial[1][0] { carrier.axial } else { [carrier.axial[1], carrier.axial[0]] };
    let rims = [BOTTOM, TOP].map(|side| RimUse { edge: at(side).edge, angular: routes[position(side)].points.map(|p| p[0]) });
    (I::point(seam_error).mul(I::point(2.0))?.hi < I::point(hi[0]).sub(I::point(lo[1]))?.lo).then_some(SeamedLoop {
        material_inside,
        seam_error,
        carrier,
        rims,
    })
}

const LEFT: usize = 0;
const BOTTOM: usize = 1;
const RIGHT: usize = 2;
const TOP: usize = 3;

#[derive(Clone, Copy)]
struct ChartUse {
    side: usize,
    points: [[f64; 2]; 2],
}

fn chart_side(edge_use: &OrientedEdge, [a, b]: [f64; 2], domain: [[f64; 2]; 2]) -> Option<ChartUse> {
    let Curve2::Spline { knots, points } = &edge_use.pcurve else { return None };
    let &[p, q]: &[[f64; 2]; 2] = points.as_slice().try_into().ok()?;
    if !(a.is_finite() && b.is_finite() && a < b && knots == &[a, a, b, b])
        || ![p, q].iter().all(|p| (0..2).all(|i| domain[i][0] <= p[i] && p[i] <= domain[i][1]))
    {
        return None;
    }
    let [[u0, u1], [v0, v1]] = domain;
    let side = if p[0] == q[0] && p[1] != q[1] {
        match (p[0], (p[1] < q[1]) == edge_use.forward) {
            (u, false) if u == u0 => LEFT,
            (u, true) if u == u1 => RIGHT,
            _ => return None,
        }
    } else if ([p[0], q[0]] == [u0, u1] || [q[0], p[0]] == [u0, u1]) && p[1] == q[1] {
        match (p[1], (p[0] < q[0]) == edge_use.forward) {
            (v, true) if v == v0 => BOTTOM,
            (v, false) if v == v1 => TOP,
            _ => return None,
        }
    } else {
        return None;
    };
    Some(ChartUse { side, points: [p, q] })
}

pub(super) fn shell_forward(faces: &[OrientedFace], id: u32) -> Option<bool> {
    let mut hits = faces.iter().filter(|f| f.face == id);
    let unique = hits.next()?.forward;
    hits.next().is_none().then_some(unique)
}

fn material_shell(record: &Brep, face: u32) -> Option<(&[OrientedFace], bool)> {
    let mut shells = record.shells.iter().enumerate().filter_map(|(id, shell)| {
        let Shell::Faces { faces, .. } = shell else { return None };
        faces.iter().any(|f| f.face == face).then_some((id as u32, faces.as_slice()))
    });
    let (id, faces) = shells.next()?;
    if shells.next().is_some() {
        return None;
    }
    let mut regions = record.regions.iter().enumerate().filter(|(_, r)| r.shells.contains(&id));
    let material = |(i, r): (usize, &solidcore_record::brep::Region)| i != 0 && !r.void;
    if material(regions.next()?) == material(regions.next()?) || regions.next().is_some() {
        return None;
    }
    Some((faces, shell_forward(faces, face)?))
}

pub(super) fn mate(record: &Brep, face: u32, offset: usize, u: &OrientedEdge, edge: &Edge) -> Option<(u32, bool)> {
    let [first, second] = edge.uses.as_slice() else { return None };
    let ours = |r: &solidcore_record::brep::EdgeUseRef| r.face == face && r.r#loop == 0 && r.position as usize == offset;
    let (own, other) = match (ours(first), ours(second)) {
        (true, false) => (first, second),
        (false, true) => (second, first),
        _ => return None,
    };
    let Loop::Edges { edges } = record.faces.get(other.face as usize)?.loops.get(other.r#loop as usize)? else { return None };
    let referenced = edges.get(other.position as usize)?;
    (own.upper != u.forward && other.upper != referenced.forward && referenced.edge == u.edge).then_some((other.face, referenced.forward))
}

fn rational_rim_ends(edge: &Edge) -> Option<[[I; 3]; 2]> {
    let Curve::RationalSpline { knots, homogeneous } = edge.parameters() else { return None };
    if quadratic_domain(knots)? != edge.interval
        || homogeneous.len() != 9
        || !homogeneous.iter().all(|p| p[3] > 0.0 && p.iter().copied().all(f64::is_finite))
    {
        return None;
    }
    let end = |[x, y, z, w]: [f64; 4]| {
        let w = I::point(w);
        Some([I::point(x).div_pos(w)?, I::point(y).div_pos(w)?, I::point(z).div_pos(w)?])
    };
    Some([end(*homogeneous.first()?)?, end(*homogeneous.last()?)?])
}

fn finite_point(p: [f64; 3]) -> Option<[I; 3]> {
    p.into_iter().all(f64::is_finite).then_some(p.map(I::point))
}

fn affine(start: [f64; 3], end: [f64; 3], t: I) -> Option<[I; 3]> {
    let s = finite_point(start)?;
    let e = finite_point(end)?;
    let at = |i: usize| s[i].add(t.mul(e[i].sub(s[i])?)?);
    Some([at(0)?, at(1)?, at(2)?])
}

fn distance_upper(a: [I; 3], b: [I; 3]) -> Option<f64> {
    let delta = |i: usize| Some(I::point(a[i].sub(b[i])?.abs_upper()));
    Some(delta(0)?.add(delta(1)?)?.add(delta(2)?)?.hi)
}
