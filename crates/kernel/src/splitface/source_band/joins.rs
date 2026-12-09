//! Shared planar seams and the retained solid's section mates.
//!
//! This is a tolerance-aware local join certificate, not an exact embedding claim.
//! Each edge is compared on its whole active interval against its actual 3D curve,
//! in both directed uses, within the tightest existing per-link tolerance. The
//! three faces at each vertex are required to appear in one directed cycle and to
//! turn positively about their outward normals. Other boundary interactions refuse.

use solidcore_record::brep::{Brep, Curve, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, Shell, Surface};

use super::{I, atlas, generated, trim};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::splitface) enum JoinError {
    Structure,
    Unsupported(&'static str),
}

/// Every original planar seam of a six-plane rectangular prism: both directed
/// uses, whole active affine lifts and the common three-face corner ordering.
pub(in crate::splitface) fn prism_boundary(record: &Brep) -> Result<(), JoinError> {
    check(record, Shape::Prism)
}

/// The retained clipped solid's side-to-side and planar-mate joins: both uses,
/// including the generated section's planar neighbours, whole active lifts and
/// the common three-face corners that touch the generated section.
pub(in crate::splitface) fn retained_boundary(record: &Brep, start: u32, section: u32, travel_positive: bool) -> Result<(), JoinError> {
    check(record, Shape::Retained { start, section, travel_positive })
}

#[derive(Clone, Copy)]
enum Shape {
    Prism,
    Retained { start: u32, section: u32, travel_positive: bool },
}

fn check(record: &Brep, shape: Shape) -> Result<(), JoinError> {
    structure(record, shape)?;
    let mut errors = vec![I::point(0.0); record.edges.len()];
    for (id, edge) in record.edges.iter().enumerate() {
        errors[id] = join(record, id as u32, edge, shape)?;
    }
    let mut metrics = vec![None; record.faces.len()];
    for (id, face) in record.faces.iter().enumerate() {
        metrics[id] = chart_metric(record, face);
    }
    for vertex in 0..record.vertices.len() {
        corner(record, vertex as u32, &errors, &metrics)?;
    }
    Ok(())
}

fn structure(record: &Brep, shape: Shape) -> Result<(), JoinError> {
    use JoinError::{Structure, Unsupported};
    record.validate_built().map_err(|_| Structure)?;
    let [outside, material] = record.regions.as_slice() else { return Err(Unsupported("regions")) };
    let [Shell::Faces { faces, wires }] = record.shells.as_slice() else { return Err(Unsupported("shell")) };
    if outside.void
        || material.void
        || outside.shells != [0]
        || material.shells != [0]
        || !wires.is_empty()
        || (record.faces.len(), record.edges.len(), record.vertices.len(), faces.len()) != (6, 12, 8, 6)
    {
        return Err(Unsupported("six-face clipped solid"));
    }
    if !faces.iter().all(|f| f.face < record.faces.len() as u32) || !unique(&faces.iter().map(|f| f.face).collect::<Vec<_>>()) {
        return Err(Unsupported("shell uses"));
    }
    // Exactly one four-use loop per face, with four distinct edges.
    for face in &record.faces {
        let [Loop::Edges { edges }] = face.loops.as_slice() else { return Err(Unsupported("four-sided face")) };
        if edges.len() != 4 || !unique(&edges.iter().map(|u| u.edge).collect::<Vec<_>>()) {
            return Err(Unsupported("four-sided face"));
        }
        for u in edges {
            let Some(edge) = record.edges.get(u.edge as usize) else { return Err(Unsupported("edge reference")) };
            if u.pcurve.interval() != Some(edge.interval) {
                return Err(Unsupported("pcurve interval"));
            }
        }
    }
    // Two distinct faces per edge; every use resolves to the referring loop slot.
    for (id, edge) in record.edges.iter().enumerate() {
        let [a, b] = edge.uses.as_slice() else { return Err(Unsupported("two uses per edge")) };
        if a.face == b.face || a.face >= record.faces.len() as u32 || b.face >= record.faces.len() as u32 {
            return Err(Unsupported("two uses per edge"));
        }
        for r in [a, b] {
            if use_at(record, r).map(|u| u.edge) != Some(id as u32) {
                return Err(Unsupported("edge use reference"));
            }
        }
    }
    match shape {
        Shape::Prism => {
            for (id, face) in record.faces.iter().enumerate() {
                if !matches!(&face.surface, Surface::Plane { .. }) || face.nurbs.is_some() {
                    return Err(Unsupported("six planar faces"));
                }
                if trim::shell_forward(faces, id as u32).is_none() {
                    return Err(Unsupported("shell use"));
                }
            }
        }
        Shape::Retained { start, section, travel_positive } => {
            if start == section || start >= record.faces.len() as u32 || section >= record.faces.len() as u32 {
                return Err(Unsupported("retained cap or section"));
            }
            if !matches!(&record.faces[start as usize].surface, Surface::Plane { .. }) {
                return Err(Unsupported("retained start cap"));
            }
            let mut generated = 0;
            for (id, face) in record.faces.iter().enumerate() {
                match &face.surface {
                    Surface::Plane { .. } if id as u32 != section && face.nurbs.is_none() => {}
                    Surface::Cylinder { .. } if id as u32 == section => generated += 1,
                    _ => return Err(Unsupported("retained face family")),
                }
                if trim::shell_forward(faces, id as u32).is_none() {
                    return Err(Unsupported("shell use"));
                }
            }
            if generated != 1 {
                return Err(Unsupported("retained generated section"));
            }
            let forward = trim::shell_forward(faces, start).ok_or(Unsupported("shell use"))?;
            let (axis, level, natural_positive) = cap_axis(record.faces[start as usize].parameters()).ok_or(Unsupported("retained start cap"))?;
            let outward_positive = if forward { natural_positive } else { !natural_positive };
            if outward_positive == travel_positive {
                return Err(Unsupported("retained travel direction"));
            }
            let hull = super::section::restricted_hull(record, section).ok_or(Unsupported("retained generated section"))?;
            let beyond = if travel_positive { hull[axis].lo > level } else { hull[axis].hi < level };
            if !beyond {
                return Err(Unsupported("retained section is not beyond the start cap"));
            }
        }
    }
    Ok(())
}

fn cap_axis(surface: &Surface) -> Option<(usize, f64, bool)> {
    let Surface::Plane { origin, u_axis, v_axis } = *surface else { return None };
    let signed_axis = |p: [f64; 3]| {
        let i = p.iter().position(|&x| x != 0.0)?;
        (p[i].abs() == 1.0 && (0..3).all(|k| k == i || p[k] == 0.0)).then_some((i, p[i] > 0.0))
    };
    let (u, up) = signed_axis(u_axis)?;
    let (v, vp) = signed_axis(v_axis)?;
    if u == v {
        return None;
    }
    let axis = (0..3).find(|&k| k != u && k != v)?;
    let normal_positive = (u == (axis + 1) % 3) == (up == vp);
    Some((axis, origin[axis], normal_positive))
}

fn unique(values: &[u32]) -> bool {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted.windows(2).all(|w| w[0] != w[1])
}

fn use_at<'a>(record: &'a Brep, r: &EdgeUseRef) -> Option<&'a OrientedEdge> {
    let Loop::Edges { edges } = record.faces.get(r.face as usize)?.loops.get(r.r#loop as usize)? else { return None };
    edges.get(r.position as usize)
}

fn join(record: &Brep, id: u32, edge: &Edge, shape: Shape) -> Result<I, JoinError> {
    use JoinError::Unsupported;
    let [a, b] = edge.uses.as_slice() else { return Err(Unsupported("two uses per edge")) };
    let mut total = I::point(0.0);
    for r in [a, b] {
        let use_ = use_at(record, r).ok_or(Unsupported("edge use"))?;
        if use_.edge != id {
            return Err(Unsupported("edge use reference"));
        }
        let face = record.faces.get(r.face as usize).ok_or(Unsupported("edge use face"))?;
        let bound = match &face.surface {
            Surface::Plane { .. } => planar_lift(face, use_, edge).ok_or(Unsupported("shared planar join"))?,
            Surface::Cylinder { .. } => {
                if !matches!(shape, Shape::Retained { section, .. } if section == r.face) {
                    return Err(Unsupported("unexpected cylindrical join"));
                }
                I::point(generated::lift_bound(face, use_, edge, record.tolerance).ok_or(Unsupported("shared generated join"))?)
            }
            _ => return Err(Unsupported("join surface")),
        };
        total = total.add(bound).ok_or(Unsupported("join composition"))?;
    }
    let budget = link_budget(record, edge).ok_or(Unsupported("join tolerance"))?;
    if !(total.hi < budget) {
        return Err(Unsupported("shared join exceeds original tolerance"));
    }
    // The two directed uses must reference each other in opposite loop directions.
    for (own, other) in [(a, b), (b, a)] {
        let own_use = use_at(record, own).ok_or(Unsupported("edge use"))?;
        let Some((other_face, _)) = trim::mate(record, own.face, own.position as usize, own_use, edge) else {
            return Err(Unsupported("directed join incidence"));
        };
        if other_face != other.face {
            return Err(Unsupported("directed join incidence"));
        }
    }
    Ok(total)
}

fn link_budget(record: &Brep, edge: &Edge) -> Option<f64> {
    let [v0, v1] = edge.vertices;
    let vertex = |id: u32| record.vertices.get(id as usize).map(|v| v.tolerance);
    let budget = record.tolerance.min(edge.tolerance).min(vertex(v0)?).min(vertex(v1)?);
    (budget.is_finite() && budget > 0.0).then_some(budget)
}

/// Whole active interval separation between the planar pcurve lift and the
/// actual 3D edge. Supports the stored affine line and single clamped rational
/// quadratic arc forms only; anything else is inconclusive.
fn planar_lift(face: &Face, use_: &OrientedEdge, edge: &Edge) -> Option<I> {
    let Surface::Plane { origin, u_axis, v_axis } = *face.parameters() else { return None };
    let lift_affine = |[u, v]: [f64; 2]| -> Option<[I; 4]> {
        let mut out = [I::point(0.0); 4];
        for d in 0..3 {
            out[d] = I::point(origin[d]).add(I::point(u_axis[d]).mul(I::point(u))?)?.add(I::point(v_axis[d]).mul(I::point(v))?)?;
        }
        out[3] = I::point(1.0);
        Some(out)
    };
    let lift_rational = |[hu, hv, w]: [f64; 3]| -> Option<[I; 4]> {
        if w <= 0.0 {
            return None;
        }
        let mut out = [I::point(0.0); 4];
        for d in 0..3 {
            out[d] =
                I::point(origin[d]).mul(I::point(w))?.add(I::point(u_axis[d]).mul(I::point(hu))?)?.add(I::point(v_axis[d]).mul(I::point(hv))?)?;
        }
        out[3] = I::point(w);
        Some(out)
    };
    let [lo, hi] = edge.interval;
    let (lifted, knots) = match &use_.pcurve {
        Curve2::Spline { knots, points } => {
            if points.len() != 2 || knots != &[lo, lo, hi, hi] {
                return None;
            }
            let [a, b] = points.as_slice() else { return None };
            (vec![lift_affine(*a)?, lift_affine(*b)?], knots.clone())
        }
        Curve2::RationalSpline { knots, homogeneous } => {
            if homogeneous.len() != 3 || knots != &[lo, lo, lo, hi, hi, hi] {
                return None;
            }
            (homogeneous.iter().map(|p| lift_rational([p[0], p[1], p[2]])).collect::<Option<Vec<_>>>()?, knots.clone())
        }
    };
    let (physical, physical_knots) = actual_edge(edge)?;
    if lifted.len() != physical.len() || knots != physical_knots {
        return None;
    }
    span_error(&lifted, &physical)
}

fn actual_edge(edge: &Edge) -> Option<(Vec<[I; 4]>, Vec<f64>)> {
    let [lo, hi] = edge.interval;
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return None;
    }
    match edge.parameters() {
        Curve::Line { start, end } => {
            let mut d = [I::point(0.0); 3];
            for (i, slot) in d.iter_mut().enumerate() {
                *slot = I::point(end[i]).sub(I::point(start[i]))?;
            }
            let at = |t: f64| -> Option<[I; 4]> {
                let mut p = [I::point(0.0); 4];
                for i in 0..3 {
                    p[i] = I::point(start[i]).add(d[i].mul(I::point(t))?)?;
                }
                p[3] = I::point(1.0);
                Some(p)
            };
            Some((vec![at(lo)?, at(hi)?], vec![lo, lo, hi, hi]))
        }
        Curve::RationalSpline { knots, homogeneous }
            if homogeneous.len() == 3 && knots == &[lo, lo, lo, hi, hi, hi] && homogeneous.iter().all(|p| p[3] > 0.0) =>
        {
            Some((homogeneous.iter().map(|p| p.map(I::point)).collect(), knots.clone()))
        }
        _ => None,
    }
}

fn span_error(a: &[[I; 4]], b: &[[I; 4]]) -> Option<I> {
    let degree = a.len().checked_sub(1)?;
    if degree == 0 || degree > 2 || a.len() != b.len() {
        return None;
    }
    let floor = |p: &[[I; 4]]| p.iter().map(|q| q[3].lo).fold(f64::INFINITY, f64::min);
    let (wa, wb) = (floor(a), floor(b));
    if !(wa > 0.0 && wb > 0.0 && a.iter().chain(b).all(|p| (0..3).all(|d| p[d].lo.is_finite() && p[d].hi.is_finite()))) {
        return None;
    }
    let denominator = I::point(wa).mul(I::point(wb))?;
    let mut l1 = I::point(0.0);
    for d in 0..3 {
        let mut coefficients = vec![I::point(0.0); 2 * degree + 1];
        for (i, p) in a.iter().enumerate() {
            for (j, q) in b.iter().enumerate() {
                let term = p[d].mul(q[3])?.sub(q[d].mul(p[3])?)?;
                let factor = I::point(binomial(degree, i)).mul(I::point(binomial(degree, j)))?.div_pos(I::point(binomial(2 * degree, i + j)))?;
                coefficients[i + j] = coefficients[i + j].add(term.mul(factor)?)?;
            }
        }
        let sup = coefficients.into_iter().map(|c| c.abs_upper()).fold(0.0, f64::max);
        l1 = l1.add(I::point(sup).div_pos(denominator)?)?;
    }
    Some(l1)
}

fn binomial(n: usize, k: usize) -> f64 {
    (1..=k).fold(1, |c, i| c * (n + 1 - i) / i) as f64
}

/// Millimetres per raw UV unit on each surface axis, plus a bound on that
/// metric's own error. Planar native charts are orthonormal; a generated
/// cylinder must have the full-turn native chart (angular span the
/// circumference) and affine world height.
fn chart_metric(record: &Brep, face: &Face) -> Option<([f64; 2], f64)> {
    match &face.surface {
        Surface::Plane { u_axis, v_axis, .. } => {
            let len = |p: [f64; 3]| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            let dot = u_axis[0] * v_axis[0] + u_axis[1] * v_axis[1] + u_axis[2] * v_axis[2];
            let (u, v) = (len(*u_axis), len(*v_axis));
            (u.is_finite() && v.is_finite() && u > 0.0 && v > 0.0 && dot.abs() <= 1e-9 * u * v).then_some(([u, v], 0.0))
        }
        Surface::Cylinder { radius, .. } => {
            let (chart, _) = atlas::generated_chart(face, record.tolerance)?;
            let circumference = std::f64::consts::TAU * radius;
            let angular = chart.angular_knots[4] - chart.angular_knots[0];
            let axial = chart.axial_knots[1] - chart.axial_knots[0];
            if !(circumference.is_finite() && circumference > 0.0 && angular.is_finite() && axial.is_finite() && axial > 0.0) {
                return None;
            }
            if (angular - circumference).abs() > record.tolerance {
                return None;
            }
            let [lo0, hi0] = chart.reference_heights[0];
            let [lo1, hi1] = chart.reference_heights[1];
            let world = ((lo1 + hi1) - (lo0 + hi0)) * 0.5 / axial;
            if !(world.is_finite() && world > 0.0) {
                return None;
            }
            let scale = if chart.angular_axis == 0 { [circumference / angular, world] } else { [world, circumference / angular] };
            Some((scale, chart.height_error + chart.carrier_error))
        }
        _ => None,
    }
}

fn corner(record: &Brep, vertex: u32, errors: &[I], metrics: &[Option<([f64; 2], f64)>]) -> Result<(), JoinError> {
    use JoinError::Unsupported;
    let mut incident: Vec<(u32, &OrientedEdge, &Edge)> = Vec::new();
    for (id, face) in record.faces.iter().enumerate() {
        let [Loop::Edges { edges }] = face.loops.as_slice() else { return Err(Unsupported("four-sided face")) };
        for use_ in edges {
            let edge = record.edges.get(use_.edge as usize).ok_or(Unsupported("edge reference"))?;
            if edge.vertices.contains(&vertex) {
                incident.push((id as u32, use_, edge));
            }
        }
    }
    if incident.len() != 6 {
        return Err(Unsupported("three faces at a corner"));
    }
    let mut groups: Vec<(u32, Vec<(&OrientedEdge, &Edge)>)> = Vec::new();
    for (id, use_, edge) in incident {
        match groups.iter_mut().find(|(f, _)| *f == id) {
            Some((_, uses)) => uses.push((use_, edge)),
            None => groups.push((id, vec![(use_, edge)])),
        }
    }
    if groups.len() != 3 || groups.iter().any(|(_, uses)| uses.len() != 2) {
        return Err(Unsupported("three faces at a corner"));
    }
    for (face, uses) in &groups {
        let (scale, metric_error) = metrics.get(*face as usize).copied().flatten().ok_or(Unsupported("corner chart metric"))?;
        let ends = |u: &OrientedEdge, e: &Edge| {
            let [a, b] = e.vertices;
            if u.forward { [a, b] } else { [b, a] }
        };
        let mut incoming = None;
        let mut outgoing = None;
        for (use_, edge) in uses {
            let [from, to] = ends(use_, edge);
            if to == vertex {
                if incoming.replace((use_, edge)).is_some() {
                    return Err(Unsupported("three faces at a corner"));
                }
            } else if from == vertex {
                if outgoing.replace((use_, edge)).is_some() {
                    return Err(Unsupported("three faces at a corner"));
                }
            } else {
                return Err(Unsupported("three faces at a corner"));
            }
        }
        let (Some((incoming_use, incoming_edge)), Some((outgoing_use, outgoing_edge))) = (incoming, outgoing) else {
            return Err(Unsupported("three faces at a corner"));
        };
        let scaled = |p: [I; 2]| -> Option<[I; 2]> { Some([p[0].mul(I::point(scale[0]))?, p[1].mul(I::point(scale[1]))?]) };
        let n_in = control_count(incoming_use).ok_or(Unsupported("corner pcurve"))?;
        let n_out = control_count(outgoing_use).ok_or(Unsupported("corner pcurve"))?;
        let at = |u: &OrientedEdge, pos: usize| -> Option<[I; 2]> { scaled(pcurve_point(u, traversal_pos(u, pos)?)?) };
        let p_in = at(incoming_use, n_in - 1).ok_or(Unsupported("corner endpoint"))?;
        let prev = at(incoming_use, n_in - 2).ok_or(Unsupported("corner tangent"))?;
        let p_out = at(outgoing_use, 0).ok_or(Unsupported("corner endpoint"))?;
        let next = at(outgoing_use, 1).ok_or(Unsupported("corner tangent"))?;
        let t_in = vector2(p_in, prev).ok_or(Unsupported("corner tangent"))?;
        let t_out = vector2(next, p_out).ok_or(Unsupported("corner tangent"))?;
        let turn = determinant2(t_in, t_out).ok_or(Unsupported("three-face corner order"))?;
        if turn.lo <= 0.0 {
            return Err(Unsupported("three-face corner order"));
        }
        // The near terminal span on each edge is kept strictly on the interior
        // side of the other edge's tangent, separated by the composed join
        // residual (both edges plus the chart metric). The curve's convex hull
        // then cannot cross the other edge near the corner, and an in-budget
        // wrong-side control is refused.
        let in_index = edge_index(record, incoming_edge).ok_or(Unsupported("corner edge"))?;
        let out_index = edge_index(record, outgoing_edge).ok_or(Unsupported("corner edge"))?;
        let combined = I::point(errors.get(in_index).ok_or(Unsupported("corner edge"))?.hi)
            .add(I::point(errors.get(out_index).ok_or(Unsupported("corner edge"))?.hi))
            .ok_or(Unsupported("corner residual"))?
            .add(I::point(metric_error))
            .ok_or(Unsupported("corner residual"))?;
        let margin_in = combined.mul(I::point(tangent_len(t_out))).ok_or(Unsupported("corner margin"))?;
        let margin_out = combined.mul(I::point(tangent_len(t_in))).ok_or(Unsupported("corner margin"))?;
        for k in 1..=near_span(n_in) {
            let p = at(incoming_use, n_in - 1 - k).ok_or(Unsupported("corner near control"))?;
            let inside = determinant2(t_out, vector2(p, p_out).ok_or(Unsupported("corner side"))?).ok_or(Unsupported("corner side"))?;
            if !(inside.lo > margin_in.hi) {
                return Err(Unsupported("corner side ordering"));
            }
        }
        for k in 1..=near_span(n_out) {
            let p = at(outgoing_use, k).ok_or(Unsupported("corner near control"))?;
            let inside = determinant2(t_in, vector2(p, p_in).ok_or(Unsupported("corner side"))?).ok_or(Unsupported("corner side"))?;
            if !(inside.lo > margin_out.hi) {
                return Err(Unsupported("corner side ordering"));
            }
        }
    }
    Ok(())
}

fn edge_index(record: &Brep, edge: &Edge) -> Option<usize> {
    record.edges.iter().position(|e| std::ptr::eq(e, edge))
}

fn control_count(u: &OrientedEdge) -> Option<usize> {
    let n = match &u.pcurve {
        Curve2::Spline { points, .. } => points.len(),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous.len(),
    };
    (n >= 2).then_some(n)
}

fn traversal_pos(u: &OrientedEdge, pos: usize) -> Option<usize> {
    let n = control_count(u)?;
    if pos >= n {
        return None;
    }
    Some(if u.forward { pos } else { n - 1 - pos })
}

fn near_span(n: usize) -> usize {
    n.saturating_sub(1).min(3)
}

fn pcurve_point(u: &OrientedEdge, index: usize) -> Option<[I; 2]> {
    match &u.pcurve {
        Curve2::Spline { points, .. } => {
            let p = points.get(index)?;
            Some([I::point(p[0]), I::point(p[1])])
        }
        Curve2::RationalSpline { homogeneous, .. } => {
            let p = homogeneous.get(index)?;
            if p[2] <= 0.0 {
                return None;
            }
            let w = I::point(p[2]);
            Some([I::point(p[0]).div_pos(w)?, I::point(p[1]).div_pos(w)?])
        }
    }
}

fn tangent_len(t: [I; 2]) -> f64 {
    t[0].abs_upper() + t[1].abs_upper()
}

fn vector2(to: [I; 2], from: [I; 2]) -> Option<[I; 2]> {
    Some([to[0].sub(from[0])?, to[1].sub(from[1])?])
}

fn determinant2([a, b]: [I; 2], [c, d]: [I; 2]) -> Option<I> {
    a.mul(d)?.sub(b.mul(c)?)
}
