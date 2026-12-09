//! A narrow bounded four-sided section; not cap selection or split history.

use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Loop, OrientedEdge, OrientedFace, Shell, Surface};

use super::{
    I, atlas, check_turn,
    generated::lift_bound,
    trim::{mate, shell_forward},
};

mod patch;
use patch::{Net, lerp, unit};

/// A clearance certificate tied to the two immutable records and the exact faces.
pub(in crate::splitface) struct SectionClearance<'a> {
    source: &'a Brep,
    source_id: u32,
    solid: &'a Brep,
    face_id: u32,
    lower_mm: f64,
}

impl SectionClearance<'_> {
    pub(in crate::splitface) fn lower_bound_for(&self, source: &Brep, source_id: u32, solid: &Brep, face_id: u32) -> Option<f64> {
        (std::ptr::eq(self.source, source) && self.source_id == source_id && std::ptr::eq(self.solid, solid) && self.face_id == face_id)
            .then_some(self.lower_mm)
    }
}

/// Positive lower clearance in mm for the rectangle and its native corner joins.
/// Requires trusted native shell orientation and identification by checked split
/// history. The record topology connects edges at shared vertex identities; the
/// differing pcurve limits are not identified as equal UV coordinates. Each UV
/// join must have a proved simple continuation, possibly after an exact retrace
/// cancels in the native winding walk. Clearance covers the unchanged joins.
/// `None` supplies no witness; an unsupported join is not a fallback.
pub(in crate::splitface) fn clearance<'a>(source: &'a Brep, source_id: u32, solid: &'a Brep, face_id: u32) -> Option<SectionClearance<'a>> {
    let pair = atlas::pair(source, source_id, solid, face_id)?;
    let source_face = source.faces.get(source_id as usize)?;
    let face = solid.faces.get(face_id as usize)?;
    let chart = &pair.generated;
    let region = traced_region(solid, face_id, chart, pair.world_axis)?;
    let margin = margins(&pair, source_face, region.angular, region.axial)?;
    let maximum = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let mut fixed = I::point(0.0);
    for error in [
        pair.source.carrier_error,
        chart.carrier_error,
        pair.pair_error,
        pair.source_seam_error,
        maximum(&pair.source_rim_errors),
        region.corner_error,
    ] {
        fixed = fixed.add(I::point(error))?;
    }
    let available = I::point(margin).sub(fixed)?.lo;
    let total = fixed.add(I::point(region.edge_error(face, available)?))?;
    let clearance = I::point(margin).sub(total)?.lo;
    (clearance > 0.0).then_some(SectionClearance { source, source_id, solid, face_id, lower_mm: clearance })
}

/// Enclose the actual generated face's bounded UV branch, all four active
/// spatial edges and its vertices. No source atlas or absolute outward sign.
/// Requires exterior geometry validity independently; this is not a shell check.
pub(super) fn restricted_hull(solid: &Brep, face_id: u32) -> Option<[I; 3]> {
    solid.validate_built().ok()?;
    let face = solid.faces.get(face_id as usize)?;
    let (chart, world) = atlas::generated_chart(face, solid.tolerance)?;
    let region = traced_region(solid, face_id, &chart, world)?;
    let [lo, hi] = [region.angular[0][0], region.angular[1][1]];
    // Keep the bounded winding branch strictly off the full chart seam.
    if !(chart.angular_knots[0] < lo && hi < chart.angular_knots[4]) {
        return None;
    }
    let v = [region.axial[0][0], region.axial[1][1]];
    let hull = Net::new(face, &chart)?.enclose(chart.angular_knots, [lo, hi], v)?;
    let error = I::point(region.corner_error).add(I::point(region.edge_error(face, solid.tolerance)?))?.hi;
    let slack = I { lo: -error, hi: error };
    let [x, y, z] = hull;
    Some([x.add(slack)?, y.add(slack)?, z.add(slack)?])
}

struct TracedRegion<'a> {
    angular: [[f64; 2]; 2],
    axial: [[f64; 2]; 2],
    edges: &'a [OrientedEdge; 4],
    sides: [Side<'a>; 4],
    corner_error: f64,
    edge_limits: [f64; 4],
}

impl TracedRegion<'_> {
    fn edge_error(&self, face: &solidcore_record::brep::Face, available: f64) -> Option<f64> {
        let mut bound: f64 = 0.0;
        for i in 0..4 {
            bound = bound.max(lift_bound(face, &self.edges[i], self.sides[i].edge, available.min(self.edge_limits[i]))?);
        }
        Some(bound)
    }
}

fn traced_region<'a>(solid: &'a Brep, face_id: u32, chart: &atlas::Chart, world_axis: usize) -> Option<TracedRegion<'a>> {
    let face = solid.faces.get(face_id as usize)?;
    let shell = one_shell(solid)?;
    let face_forward = shell_forward(shell, face_id)?;
    let [Loop::Edges { edges }] = face.loops.as_slice() else { return None };
    let edges: &[OrientedEdge; 4] = edges.as_slice().try_into().ok()?;
    let Surface::Cylinder { frame, .. } = &face.surface else { return None };
    let axial_increases = chart.reference_heights[0][1] < chart.reference_heights[1][0];
    // Angular direction is derived from the chart basis, never the shell use.
    // The shell-use arguments below check only opposite relative traversal.
    // `rectangle_order` independently requires positive *raw* UV winding.
    let ccw = (chart.natural_outward == (chart.angular_axis == 0)) == axial_increases;
    let mut sides = Vec::with_capacity(4);
    let mut neighbors = [face_id; 4];
    for (i, u) in edges.iter().enumerate() {
        let edge = solid.edges.get(u.edge as usize)?;
        let (other, other_forward) = mate(solid, face_id, i, u, edge)?;
        if other == face_id
            || neighbors[..i].contains(&other)
            || edges[..i].iter().any(|v| v.edge == u.edge)
            || (u.forward == face_forward) == (other_forward == shell_forward(shell, other)?)
        {
            return None;
        }
        neighbors[i] = other;
        sides.push(Side::new(u, edge, chart.angular_axis, world_axis, frame.origin, axial_increases, ccw)?);
    }
    let [a, b, c, d]: [Side; 4] = sides.try_into().ok()?;
    let sides = [a, b, c, d];
    let order = rectangle_order(&sides, chart.angular_axis)?;

    let [left, bottom, right, top] = order.map(|i| sides[i]);
    let ul = join(join(left.u, point(bottom.u[0])), point(top.u[0]));
    let ur = join(join(right.u, point(bottom.u[1])), point(top.u[1]));
    let vb = join(join(bottom.v, point(left.v[0])), point(right.v[0]));
    let vt = join(join(top.v, point(left.v[1])), point(right.v[1]));
    // The boxes separate nonadjacent parts. Monotonicity gives a single visit
    // by each side, but does not rule out adjacent-side crossings inside a box.
    if !(ul[1] < ur[0] && vb[1] < vt[0]) {
        return None;
    }
    for (arc, upper) in [(order[1], false), (order[3], true)] {
        prove_join(&edges[arc].pcurve, left, chart.angular_axis, false, upper)?;
        prove_join(&edges[arc].pcurve, right, chart.angular_axis, true, upper)?;
    }
    // Keep the entire original corner boxes, including the tails that cancel
    // in winding; the native query can still report a point near them as On.
    let generated_net = Net::new(face, chart)?;

    let mut corners: [f64; 4] = [0.0; 4];
    let mut edge_limits = [solid.tolerance; 4];
    let mut vertices = [u32::MAX; 4];
    for i in 0..4 {
        let j = (i + 1) % 4;
        let id = sides[i].ends[1];
        if id != sides[j].ends[0] || vertices[..i].contains(&id) {
            return None;
        }
        vertices[i] = id;
        let vertex = solid.vertices.get(id as usize)?;
        let angle_box = if i == order[0] || j == order[0] { ul } else { ur };
        let height_box = if i == order[1] || j == order[1] { vb } else { vt };
        let p = generated_net.enclose(chart.angular_knots, angle_box, height_box)?;
        let mut distance = I::point(0.0);
        for (q, x) in p.into_iter().zip(vertex.point) {
            distance = distance.add(I::point(q.sub(I::point(x))?.abs_upper()))?;
        }
        corners[i] = distance.hi;
        let join_budget = vertex.tolerance.min(solid.tolerance).min(sides[i].edge.tolerance).min(sides[j].edge.tolerance);
        // Whole box-to-vertex plus the corresponding lift-to-edge bound also
        // encloses the actual 3D endpoint disagreement at that vertex.
        let leftover = I::point(join_budget).sub(distance)?.lo;
        edge_limits[i] = edge_limits[i].min(leftover);
        edge_limits[j] = edge_limits[j].min(leftover);
    }
    Some(TracedRegion { angular: [ul, ur], axial: [vb, vt], edges, sides, corner_error: corners.into_iter().fold(0.0, f64::max), edge_limits })
}

fn one_shell(record: &Brep) -> Option<&[OrientedFace]> {
    let [outside, material] = record.regions.as_slice() else { return None };
    let [Shell::Faces { faces, wires }] = record.shells.as_slice() else { return None };
    if outside.void || material.void || outside.shells != [0] || material.shells != [0] || !wires.is_empty() || faces.len() != record.faces.len() {
        return None;
    }
    let mut adjacent = vec![Vec::new(); faces.len()];
    for edge in &record.edges {
        let [a, b] = edge.uses.as_slice() else { return None };
        adjacent.get_mut(a.face as usize)?.push(b.face as usize);
        adjacent.get_mut(b.face as usize)?.push(a.face as usize);
    }
    let mut visited = vec![false; faces.len()];
    let mut stack = vec![0];
    while let Some(i) = stack.pop() {
        let seen = visited.get_mut(i)?;
        if !*seen {
            *seen = true;
            stack.extend_from_slice(&adjacent[i]);
        }
    }
    visited.into_iter().all(|b| b).then_some(faces)
}

#[derive(Clone, Copy)]
struct Side<'a> {
    edge: &'a Edge,
    u: [f64; 2],
    v: [f64; 2],
    ends: [u32; 2],
    generator: bool,
    walks_up: bool,
}

impl<'a> Side<'a> {
    fn new(use_: &OrientedEdge, edge: &'a Edge, angular: usize, world: usize, origin: [f64; 3], axial_up: bool, ccw: bool) -> Option<Self> {
        let Curve2::Spline { points, .. } = &use_.pcurve else { return None };
        let axial = 1 - angular;
        let (generator, increasing) = match edge.parameters() {
            Curve::Line { start, end } if points.len() == 2 => {
                let up = points[0][axial] < points[1][axial];
                if points[0][angular] != points[1][angular]
                    || points[0][axial] == points[1][axial]
                    || start[world] == end[world]
                    || (start[world] < end[world]) != (up == axial_up)
                    || (0..3).any(|d| d != world && start[d] != end[d])
                {
                    return None;
                }
                (true, up)
            }
            Curve::RationalSpline { homogeneous, .. } if points.len() == 13 => {
                let increasing = points[0][angular] < points[12][angular];
                if !points.windows(2).all(|p| if increasing { p[0][angular] < p[1][angular] } else { p[0][angular] > p[1][angular] }) {
                    return None;
                }
                let &[a, b, c] = homogeneous.as_slice() else { return None };
                if ![a, b, c].iter().all(|p| p[3] > 0.0) {
                    return None;
                }
                let radial = |p: [f64; 4]| {
                    let component = |d: usize| I::point(p[d]).sub(I::point(origin[d]).mul(I::point(p[3]))?);
                    Some([component((world + 1) % 3)?, component((world + 2) % 3)?])
                };
                check_turn([radial(a)?, radial(b)?, radial(c)?], ccw == increasing)?;
                (false, increasing)
            }
            _ => return None,
        };
        let range = |i| points.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(p[i]), hi.max(p[i])]);
        let ends = if use_.forward { edge.vertices } else { [edge.vertices[1], edge.vertices[0]] };
        Some(Self { edge, u: range(angular), v: range(axial), ends, generator, walks_up: increasing == use_.forward })
    }
}

fn rectangle_order(sides: &[Side<'_>; 4], angular_axis: usize) -> Option<[usize; 4]> {
    let generators: Vec<_> = (0..4).filter(|&i| sides[i].generator).collect();
    let arcs: Vec<_> = (0..4).filter(|&i| !sides[i].generator).collect();
    let (&[l, r], &[b, t]) = (generators.as_slice(), arcs.as_slice()) else { return None };
    let [l, r] = if sides[l].u[0] < sides[r].u[0] { [l, r] } else { [r, l] };
    let [b, t] = if sides[b].v[1] < sides[t].v[0] { [b, t] } else { [t, b] };
    let order = [l, b, r, t];
    for (i, (&index, canonical)) in order.iter().zip([false, true, true, false]).enumerate() {
        let next = if angular_axis == 0 { (index + 1) % 4 } else { (index + 3) % 4 };
        if next != order[(i + 1) % 4] || sides[index].walks_up != (canonical ^ (angular_axis != 0)) {
            return None;
        }
    }
    Some(order)
}

/// The verified cubic is strictly monotone in angle, and its active interval
/// consists of four clamped Bézier spans (checked by `lift_bound`). The winding
/// walk at the pinned native revision joins consecutive UV endpoints by a
/// straight segment. Prove the local path with that segment, not a snapped join.
fn prove_join(arc: &Curve2, generator: Side<'_>, angular: usize, right: bool, upper: bool) -> Option<()> {
    let Curve2::Spline { points, .. } = arc else { return None };
    let p: &[[f64; 2]; 13] = points.as_slice().try_into().ok()?;
    let from_start = (p[0][angular] < p[12][angular]) != right;
    let from_end = |i: usize| p[if from_start { i } else { 12 - i }];
    let u = generator.u[0];
    let v = generator.v[usize::from(upper)];
    let inward = |x| if right { x < u } else { x > u };
    let end = from_end(0);
    if inward(end[angular]) {
        // The connector's angles are between the generator and the arc end.
        // Strict angular monotonicity keeps the rest of the arc off it.
        return Some(());
    }
    if end[angular] == u {
        // A vertical connector outside the generator, or an exact common
        // endpoint. Do not infer a join when the arc hits the generator interior.
        return (if upper { end[1 - angular] >= v } else { end[1 - angular] <= v }).then_some(());
    }
    // An overhang crosses the generator angle exactly once. Require that crossing
    // strictly inside the terminal span and on the generator END's height.
    // Then the terminal tail and the straight connector traverse exactly the
    // same horizontal interval in opposite directions, by the loop order proof.
    // They cancel in winding; a noncollinear interior crossing cannot do so.
    // The whole terminal span lies on the joined generator endpoint's side:
    // every axial Bernstein control is >= v above the top endpoint (upper) or
    // <= v below the bottom endpoint. The monotone angular span then crosses the
    // generator angle outside the active generator interval, and the straight
    // connector between the arc endpoint and that generator endpoint is also on
    // the same side. Comparisons are exact on the stored binary64 values. A
    // genuine interior crossing therefore needs at least one control on the
    // wrong side and is refused.
    let side = if upper { (0..4).all(|i| from_end(i)[1 - angular] >= v) } else { (0..4).all(|i| from_end(i)[1 - angular] <= v) };
    (inward(from_end(3)[angular]) && side).then_some(())
}

fn point(x: f64) -> [f64; 2] {
    [x; 2]
}

fn join([a, b]: [f64; 2], [c, d]: [f64; 2]) -> [f64; 2] {
    [a.min(c), b.max(d)]
}

/// Lower bounds before the composed error is deducted. Opposite side corridors
/// must remain disjoint at that same error, hence their half-separation terms.
fn margins(
    pair: &atlas::AtlasPair,
    source_face: &solidcore_record::brep::Face,
    [left, right]: [[f64; 2]; 2],
    [bottom, top]: [[f64; 2]; 2],
) -> Option<f64> {
    let g = &pair.generated;
    let s = &pair.source;
    let source = Net::new(source_face, s)?;
    let Surface::Cylinder { frame, .. } = &source_face.surface else { return None };
    let u = [left[0], right[1]];
    let v = [bottom[0], top[1]];
    // Prove the entire v hull lies within the generated affine height map's range.
    if !(g.axial_knots[0] <= v[0] && v[1] <= g.axial_knots[1] && g.angular_knots[0] < u[0] && u[1] < g.angular_knots[4]) {
        return None;
    }
    let [a, b] = g.reference_heights.map(|[lo, hi]| I { lo, hi });
    let height = |[lo, hi]: [f64; 2]| {
        let x = lerp(a, b, unit(lo, g.axial_knots)?)?;
        let y = lerp(a, b, unit(hi, g.axial_knots)?)?;
        Some(I { lo: x.lo.min(y.lo), hi: x.hi.max(y.hi) })
    };
    let heights = height(v)?;
    let [low, high] =
        if s.reference_heights[0][1] < s.reference_heights[1][0] { s.reference_heights } else { [s.reference_heights[1], s.reference_heights[0]] };
    let lower = I::point(heights.lo).sub(I::point(low[1]))?.lo;
    let upper = I::point(high[0]).sub(I::point(heights.hi))?.lo;
    // Positive axial margin implies a nominal inverse inside the proved source height map.
    let v_seam = point(s.axial_knots[0]);
    let seam = source.enclose(s.angular_knots, point(s.angular_knots[0]), v_seam)?;
    let world = pair.world_axis;
    let xy = [(world + 1) % 3, (world + 2) % 3];
    let mut distance = f64::INFINITY;
    let mut hemisphere = [f64::INFINITY; 4];
    for k in g.angular_knots.windows(2) {
        let clip = [k[0].max(u[0]), k[1].min(u[1])];
        if clip[0] > clip[1] {
            continue;
        }
        // Evaluate the paired SOURCE cells at the same canonical span fractions.
        // The closed intersection covers both cells at a knot.
        let range = source.enclose(g.angular_knots, clip, v_seam)?;
        let mut gap: f64 = 0.0;
        for (i, j) in xy.into_iter().enumerate() {
            let p = range[j];
            let q = seam[j];
            gap = gap.max(separation(p, q)?);
            let r = p.sub(I::point(frame.origin[j]))?;
            hemisphere[2 * i] = hemisphere[2 * i].min(r.lo);
            hemisphere[2 * i + 1] = hemisphere[2 * i + 1].min(-r.hi);
        }
        distance = distance.min(gap);
    }
    // A single open half-plane through the cylinder axis contains the ENTIRE
    // projected interval. This excludes a long-arc complement, not just a
    // mismatch between endpoints. The transverse seam distance ignores height.
    let half = hemisphere.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let left = source.enclose(g.angular_knots, left, v_seam)?;
    let right = source.enclose(g.angular_knots, right, v_seam)?;
    let side_gap = separation(left[xy[0]], right[xy[0]])?.max(separation(left[xy[1]], right[xy[1]])?);
    let height_gap = separation(height(bottom)?, height(top)?)?;
    let opposed = I::point(side_gap.min(height_gap)).mul(I::point(0.5))?.lo;
    let result = lower.min(upper).min(distance).min(half).min(opposed);
    (result.is_finite() && result > 0.0).then_some(result)
}

fn separation(a: I, b: I) -> Option<f64> {
    Some(I::point(a.lo).sub(I::point(b.hi))?.lo.max(I::point(b.lo).sub(I::point(a.hi))?.lo))
}

#[cfg(test)]
pub(in crate::splitface) fn test_margins(
    source: &Brep,
    source_id: u32,
    solid: &Brep,
    face_id: u32,
    angular: [[f64; 2]; 2],
    axial: [[f64; 2]; 2],
) -> Option<f64> {
    let pair = atlas::pair(source, source_id, solid, face_id)?;
    margins(&pair, source.faces.get(source_id as usize)?, angular, axial)
}
