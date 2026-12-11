//! 3D sketch curves from the model: curves projected onto faces (on their display meshes), the
//! bodies and faces an intersection curve is taken on, and spun profiles.

use solidcore_record::brep as b;
use solidcore_record::{Plane, Vec2, Vec3};
use solidcraft_geom::Mesh;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::LinkSource;

use crate::eval::ModelState;

/// A whole body or the exact surface patch containing the picked face.
pub(crate) fn part_of<'a>(st: &'a ModelState, src: &LinkSource) -> Option<(&'a crate::ModelBody, Option<Vec<usize>>)> {
    match src {
        LinkSource::Body { body } => Some((st.body(body)?, None)),
        LinkSource::Face { body, at } => {
            let b = st.body(body).or_else(|| st.bodies.iter().min_by(|x, y| dist_to(&x.mesh(), *at).total_cmp(&dist_to(&y.mesh(), *at))))?;
            let (f, _, _) = crate::project::nearest_face(&b.mesh(), *at)?;
            Some((b, Some(smooth_patch(&b.body, usize::try_from(f).ok()?))))
        }
        _ => None,
    }
}

/// A fitted spline's wall can have a face per span. Join those spans for intersection
/// only when both exact surfaces meet tangentially; display seam flags do not decide.
pub(crate) fn smooth_patch(body: &crate::kernel::Body, face: usize) -> Vec<usize> {
    use crate::kernel::{ContinuityTolerances, MIN_SAMPLES, SeamVerdict, seam_diagnostics};
    use std::collections::{BTreeMap, BTreeSet};

    let record = body.record();
    if !record.faces.get(face).is_some_and(|f| matches!(f.surface, b::Surface::Spline { .. } | b::Surface::RationalSpline { .. })) {
        return vec![face];
    }
    let tolerances = ContinuityTolerances::default();
    // A face used more than once has no unique shell orientation for this proof.
    let mut shell_faces = vec![None; record.faces.len()];
    for (shell, s) in record.shells.iter().enumerate() {
        if let b::Shell::Faces { faces, .. } = s {
            for f in faces {
                if let Some(slot) = shell_faces.get_mut(f.face as usize) {
                    *slot = Some(if slot.is_none() { Some((shell, f.forward)) } else { None });
                }
            }
        }
    }
    let sides: BTreeMap<_, _> = record
        .edges
        .iter()
        .enumerate()
        .filter_map(|(i, edge)| {
            let [a, b] = edge.uses.as_slice() else { return None };
            let [ia, ib] = [a.face as usize, b.face as usize];
            let (sa, fa) = shell_faces.get(ia).copied().flatten().flatten()?;
            let (sb, fb) = shell_faces.get(ib).copied().flatten().flatten()?;
            if ia == ib || sa != sb {
                return None;
            }
            let ends = straight_edge_ends(edge)?;
            let side = |use_ref: &b::EdgeUseRef, forward| {
                let f = record.faces.get(use_ref.face as usize)?;
                let b::Loop::Edges { edges } = f.loops.get(use_ref.r#loop as usize)? else { return None };
                let e = edges.get(use_ref.position as usize)?;
                // Do not grow into analytic faces through a separately stored NURBS form.
                if e.edge as usize != i || f.nurbs.is_some() {
                    return None;
                }
                Some((ruling_normals(&f.surface, &e.pcurve, edge.interval, ends, forward)?, e.forward == forward))
            };
            let ((na, along_a), (nb, along_b)) = (side(a, fa)?, side(b, fb)?);
            (along_a != along_b && normals_in_cone(na, nb, tolerances.angle_deg)).then_some((i, [ia, ib]))
        })
        .collect();
    if sides.is_empty() {
        return vec![face];
    }
    let edges: Vec<_> = sides.keys().copied().collect();
    let Ok(report) = seam_diagnostics(body, &edges, MIN_SAMPLES, tolerances) else { return vec![face] };
    let mut adjacent = BTreeMap::<usize, Vec<usize>>::new();
    for seam in
        report.seams.iter().filter(|s| s.stations.len() == MIN_SAMPLES && matches!(s.verdict, SeamVerdict::Smooth | SeamVerdict::CurvatureJump))
    {
        if let Some([a, b]) = sides.get(&seam.edge) {
            adjacent.entry(*a).or_default().push(*b);
            adjacent.entry(*b).or_default().push(*a);
        }
    }
    let mut patch = BTreeSet::from([face]);
    let mut pending = vec![face];
    while let Some(current) = pending.pop() {
        for &next in adjacent.get(&current).into_iter().flatten() {
            if patch.insert(next) {
                pending.push(next);
            }
        }
    }
    patch.into_iter().collect()
}

fn vec3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn linear_span(n: usize, knots: &[f64]) -> Option<[f64; 2]> {
    match *knots {
        [a, b, c, d] if n == 2 && a == b && c == d && (d - a).is_finite() && a < d => Some([a, d]),
        _ => None,
    }
}

fn straight_edge_ends(edge: &b::Edge) -> Option<[Vec3; 2]> {
    match edge.parameters() {
        b::Curve::Line { start, end } if edge.interval == [0., 1.] => Some([vec3(*start), vec3(*end)]),
        b::Curve::Spline { knots, points } if linear_span(points.len(), knots)? == edge.interval => {
            let &[a, b] = points.as_slice() else { return None };
            Some([vec3(a), vec3(b)])
        }
        b::Curve::RationalSpline { knots, homogeneous } if linear_span(homogeneous.len(), knots)? == edge.interval => {
            let &[a, b] = homogeneous.as_slice() else { return None };
            let (a, b) = constant_weight_pair(a, b)?;
            Some([a, b])
        }
        _ => None,
    }
}

fn constant_weight_pair([ax, ay, az, w]: [f64; 4], [bx, by, bz, wb]: [f64; 4]) -> Option<(Vec3, Vec3)> {
    (w == wb && w.is_finite() && w > 0.0).then(|| (Vec3::new(ax / w, ay / w, az / w), Vec3::new(bx / w, by / w, bz / w)))
}

/// Certify a full boundary use, not merely two projecting endpoints (which can be
/// ambiguous on a folded surface). The clamped transverse boundary uses only its two
/// outer control rows for the first derivative. Each row is affine along the ruling;
/// constant weights along each of those rows preserve this, multiplying the transverse
/// derivative by the same positive ratio at both ends. The unnormalized normal is
/// therefore an affine combination of the two endpoint cross products up to scale.
pub(crate) fn ruling_normals(surface: &b::Surface, pcurve: &b::Curve2, interval: [f64; 2], ends: [Vec3; 2], outward: bool) -> Option<[Vec3; 2]> {
    let b::Curve2::Spline { knots, points } = pcurve else { return None };
    let &[start, end] = points.as_slice() else { return None };
    if linear_span(points.len(), knots)? != interval {
        return None;
    }
    let along = if start[0] == end[0] && start[1] != end[1] {
        1
    } else if start[1] == end[1] && start[0] != end[0] {
        0
    } else {
        return None;
    };
    let across = 1 - along;
    let prove = |counts: [usize; 2], knots: [&[f64]; 2], at: &dyn Fn(usize, usize) -> Option<[f64; 4]>| {
        let range = linear_span(counts[along], knots[along])?;
        let reversed = if [start[along], end[along]] == range {
            false
        } else if [end[along], start[along]] == range {
            true
        } else {
            return None;
        };
        let k = knots[across];
        let n = counts[across];
        let order = k.len().checked_sub(n)?;
        if order < 2 || n < order {
            return None;
        }
        let low = k[0];
        let high = k[n];
        if !low.is_finite() || !high.is_finite() || low >= high {
            return None;
        }
        let (boundary, neighbor, high_side) = if start[across] == low && k[..order].iter().all(|&t| t == low) && k[order] > low {
            (0, 1, false)
        } else if start[across] == high && k[n..].iter().all(|&t| t == high) && k[n - 1] < high {
            (n - 1, n - 2, true)
        } else {
            return None;
        };
        let pair = |i| {
            if along == 0 { constant_weight_pair(at(0, i)?, at(1, i)?) } else { constant_weight_pair(at(i, 0)?, at(i, 1)?) }
        };
        let (a, b) = pair(boundary)?;
        let (c, d) = pair(neighbor)?;
        if ends != if reversed { [b, a] } else { [a, b] } {
            return None;
        }
        let direction = |p: Vec3, q: Vec3| {
            let d = q - p;
            // Bound directional error from dividing out weights, subtracting and
            // normalizing. Refuse poorly conditioned differences of large coordinates.
            let error = 32. * f64::EPSILON * (p.len().max(q.len()) / d.len());
            error.is_finite().then_some((d.normalized()?, error))
        };
        let (tangent, along_error) = direction(a, b)?;
        // Convert inward-transverse × increasing-ruler to outward u × v.
        let sign = if (along == 0) ^ high_side ^ !outward { -1. } else { 1. };
        let normal = |start, end| {
            let (transverse, across_error) = direction(start, end)?;
            let x = transverse.cross(tangent);
            // Near-parallel partials amplify rounding. Require the cross product
            // to exceed the estimated vector error by four orders of magnitude.
            (x.len() > 1e-6_f64.max(1e4 * (along_error + across_error))).then_some(x * sign)?.normalized()
        };
        Some([normal(a, c)?, normal(b, d)?])
    };
    match surface {
        b::Surface::Spline { u_knots, v_knots, points } => prove([points.len(), points.first()?.len()], [u_knots, v_knots], &|u, v| {
            let [x, y, z] = *points.get(u)?.get(v)?;
            Some([x, y, z, 1.])
        }),
        b::Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
            prove([homogeneous.len(), homogeneous.first()?.len()], [u_knots, v_knots], &|u, v| homogeneous.get(u)?.get(v).copied())
        }
        _ => None,
    }
}

pub(crate) fn normals_in_cone(a: [Vec3; 2], b: [Vec3; 2], angle_deg: f64) -> bool {
    // A convex cone contains all positive blends of its rays, excluding zero here.
    // Using a quarter of the G1 angle as its radius leaves room for rounding.
    let limit = (angle_deg * 0.25).to_radians().cos();
    a.into_iter().chain(b).all(|n| n.dot(a[0]) > limit)
}

fn dist_to(m: &Mesh, p: Vec3) -> f64 {
    crate::project::nearest_face(m, p).map(|x| x.2).unwrap_or(f64::INFINITY)
}

fn tris(m: &Mesh, face: Option<u32>) -> Vec<[Vec3; 3]> {
    m.triangles.iter().zip(&m.tri_face).filter(|(_, f)| face.is_none_or(|x| x == **f)).filter_map(|(t, _)| m.tri(t)).collect()
}

/// Ray–triangle hit parameter (Möller–Trumbore), any sign.
fn ray_hit(o: Vec3, d: Vec3, t: &[Vec3; 3]) -> Option<f64> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-14 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - t[0];
    let u = s.dot(p) * inv;
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < -1e-9 || u + v > 1.0 + 1e-9 {
        return None;
    }
    Some(e2.dot(q) * inv)
}

/// Project a world polyline onto face `f` along `dir` (either way, nearest hit). Points that
/// miss the face split the result.
pub(crate) fn onto_face(m: &Mesh, f: u32, pts: &[Vec3], dir: Vec3) -> Vec<Vec<Vec3>> {
    let Some(d) = dir.normalized() else { return Vec::new() };
    let ts = tris(m, Some(f));
    let size = m.bounds().diagonal().max(1e-9);
    // Resample so the projected curve follows the surface.
    let step = size / 200.0;
    let mut dense: Vec<Vec3> = Vec::new();
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let n = ((a.dist(b) / step).ceil() as usize).clamp(1, 2000);
        for i in 0..n {
            dense.push(a.lerp(b, i as f64 / n as f64));
        }
        if dense.len() > 200_000 {
            break;
        }
    }
    if let Some(l) = pts.last() {
        dense.push(*l);
    }
    let mut out: Vec<Vec<Vec3>> = Vec::new();
    let mut cur: Vec<Vec3> = Vec::new();
    for p in dense {
        let hit = ts.iter().filter_map(|t| ray_hit(p, d, t)).min_by(|a, b| a.abs().total_cmp(&b.abs()));
        match hit {
            Some(t) => cur.push(p + d * t),
            None => {
                if cur.len() >= 2 {
                    out.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
            }
        }
    }
    if cur.len() >= 2 {
        out.push(cur);
    }
    out
}

/// Outline of a body spun about the axis `origin + t·dir`: the largest distance from the axis
/// at each station along it, laid into the sketch plane on the side of the axis the plane's
/// in-plane perpendicular points to.
pub(crate) fn spun_outline(m: &Mesh, origin: Vec3, dir: Vec3, plane: &Plane) -> Vec<Vec2> {
    let Some(d) = dir.normalized() else { return Vec::new() };
    let Some(u) = plane.normal().cross(d).normalized() else { return Vec::new() };
    let ax = |p: Vec3| (p - origin).dot(d);
    let rad = |p: Vec3| {
        let v = p - origin;
        (v - d * v.dot(d)).len()
    };
    let (t0, t1) = m.positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(ax(*p)), b.max(ax(*p))));
    if !(t0.is_finite() && t1 > t0) {
        return Vec::new();
    }
    let n = 240;
    let mut out = Vec::new();
    for i in 0..=n {
        let t = t0 + (t1 - t0) * i as f64 / n as f64;
        let mut r = f64::NEG_INFINITY;
        for tri in &m.triangles {
            let Some(p) = m.tri(tri) else { continue };
            for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
                let (ha, hb) = (ax(a) - t, ax(b) - t);
                if ha.abs() < 1e-12 {
                    r = r.max(rad(a));
                }
                if (ha > 0.0) != (hb > 0.0) && (ha - hb).abs() > 1e-15 {
                    r = r.max(rad(a.lerp(b, ha / (ha - hb))));
                }
            }
        }
        if r.is_finite() {
            out.push(plane.to_local(origin + d * t + u * r));
        }
    }
    out
}

/// An isoparametric curve of face `f` through `p`: the face cut by a plane through `p`. For
/// curved faces `u` runs around (the plane across the face's straight direction, e.g. a
/// cylinder's axis) and `v` along it; planar faces use the face plane's own axes. An explicit
/// direction `"x,y,z"` cuts along it.
pub(crate) fn iso_curve(m: &Mesh, f: u32, p: Vec3, dir: &str) -> Vec<Vec<Vec3>> {
    let ns: Vec<Vec3> = m
        .triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, x)| **x == f)
        .filter_map(|(t, _)| m.tri(t))
        .filter_map(|t| (t[1] - t[0]).cross(t[2] - t[0]).normalized())
        .collect();
    let Some(n0) = crate::project::nearest_face(m, p).and_then(|_| ns.first().copied()) else { return Vec::new() };
    // Normal at p: of the nearest triangle of the face.
    let np = m
        .triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, x)| **x == f)
        .filter_map(|(t, _)| m.tri(t))
        .min_by(|a, b| tri_dist(p, a).total_cmp(&tri_dist(p, b)))
        .and_then(|t| (t[1] - t[0]).cross(t[2] - t[0]).normalized())
        .unwrap_or(n0);
    // The face's straight direction: perpendicular to how its normals vary.
    let straight = ns.iter().map(|n| np.cross(*n)).filter(|c| c.len() > 1e-3).fold(None::<Vec3>, |acc, c| match acc {
        None => c.normalized(),
        Some(a) => (a + if a.dot(c) < 0.0 { -c } else { c }).normalized(),
    });
    let along = match dir.trim().to_ascii_lowercase().as_str() {
        "u" | "v" => {
            let s = straight.unwrap_or_else(|| Plane::from_normal(p, np).map(|pl| pl.x).unwrap_or(Vec3::X));
            if dir.trim().eq_ignore_ascii_case("v") { s } else { np.cross(s) }
        }
        other => {
            let v: Vec<f64> = other.split([',', ' ']).filter_map(|x| x.trim().parse().ok()).collect();
            match v[..] {
                [x, y, z] => Vec3::new(x, y, z),
                _ => return Vec::new(),
            }
        }
    };
    // Cutting plane through p containing the face normal and the curve direction.
    let Some(cut_n) = np.cross(along).normalized() else { return Vec::new() };
    // Nudged off the point so the cut does not run exactly along mesh edges (a seam); the side
    // that cuts more of the face wins.
    let nudge = m.bounds().diagonal().max(1e-9) * 1e-8;
    let cut = |off: f64| -> Vec<Vec<Vec3>> {
        let Some(pl) = Plane::from_normal(p + cut_n * off, cut_n) else { return Vec::new() };
        let geom = crate::project::section(&pl, m, Some(f));
        let pieces: Vec<Vec<Vec3>> =
            geom.iter().map(|g| link_polyline(g).into_iter().map(|q| pl.to_world(q)).collect()).filter(|w: &Vec<Vec3>| w.len() >= 2).collect();
        join_wires(pieces, m.bounds().diagonal().max(1e-9) * 1e-6)
    };
    let len = |ws: &Vec<Vec<Vec3>>| ws.iter().flat_map(|w| w.windows(2).map(|x| x[0].dist(x[1]))).sum::<f64>();
    let (a, b) = (cut(nudge), cut(-nudge));
    if len(&a) >= len(&b) { a } else { b }
}

/// Join polylines whose ends meet into longer ones.
fn join_wires(mut ws: Vec<Vec<Vec3>>, tol: f64) -> Vec<Vec<Vec3>> {
    let mut out: Vec<Vec<Vec3>> = Vec::new();
    while let Some(mut cur) = ws.pop() {
        let mut grew = true;
        while grew {
            grew = false;
            for i in 0..ws.len() {
                let (Some(cs), Some(ce)) = (cur.first().copied(), cur.last().copied()) else { break };
                let (Some(ws0), Some(we)) = (ws[i].first().copied(), ws[i].last().copied()) else { continue };
                let mut w = if ce.dist(ws0) < tol || cs.dist(we) < tol || ce.dist(we) < tol || cs.dist(ws0) < tol { ws.remove(i) } else { continue };
                if ce.dist(ws0) < tol {
                    cur.extend(w.drain(1..));
                } else if ce.dist(we) < tol {
                    w.reverse();
                    cur.extend(w.drain(1..));
                } else if cs.dist(we) < tol {
                    w.extend(cur.drain(1..));
                    cur = w;
                } else {
                    w.reverse();
                    w.extend(cur.drain(1..));
                    cur = w;
                }
                grew = true;
                break;
            }
        }
        out.push(cur);
    }
    out
}

fn tri_dist(p: Vec3, t: &[Vec3; 3]) -> f64 {
    let c = (t[0] + t[1] + t[2]) / 3.0;
    c.dist(p)
}

/// Sample a fitted planar curve.
fn link_polyline(g: &solidcraft_sketch::LinkGeom) -> Vec<Vec2> {
    use solidcraft_sketch::LinkGeom;
    match *g {
        LinkGeom::Line(a, b) => vec![a, b],
        LinkGeom::Circle(c, r) => (0..=96).map(|i| c + Vec2::from_angle(i as f64 / 96.0 * std::f64::consts::TAU) * r).collect(),
        LinkGeom::Arc { c, a, b } => {
            let (s0, mut sw) = ((a - c).angle(), (b - c).angle() - (a - c).angle());
            while sw <= 1e-12 {
                sw += std::f64::consts::TAU;
            }
            let r = c.dist(a);
            (0..=48).map(|i| c + Vec2::from_angle(s0 + sw * i as f64 / 48.0) * r).collect()
        }
        LinkGeom::Conic { a, apex, b, rho } => (0..=32).map(|i| solidcraft_sketch::conic_point(a, apex, b, rho, i as f64 / 32.0)).collect(),
        LinkGeom::Ellipse { c, major, minor } => {
            (0..=96).map(|i| solidcraft_sketch::ellipse_point(c, major, minor, i as f64 / 96.0 * std::f64::consts::TAU)).collect()
        }
        LinkGeom::Spline { ref pts, control, degree, periodic, ref nurbs } => {
            solidcraft_sketch::spline_polyline_mode(pts, control, degree, periodic, nurbs.as_ref())
        }
        LinkGeom::Point(_) => Vec::new(),
    }
}
