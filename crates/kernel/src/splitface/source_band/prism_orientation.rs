//! Analytic outward sign for an original axis-aligned rectangular prism.

use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Face, Loop, Shell, Surface};

use super::{I, det, trim};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::splitface) enum PrismOrientationError {
    Structure,
    Unsupported(&'static str),
    Inward,
}

/// Certify the shell-use sign at these explicit opposing cap IDs of this record.
/// Requires independently geometrically valid native boundary geometry. Neither
/// manifold incidence nor this sign test certifies 3D face-to-face validity near
/// a join. This is not a split-selection API or a proof for any retained part.
pub(in crate::splitface) fn prism_start_outward(record: &Brep, start: u32, far: u32) -> Result<(), PrismOrientationError> {
    use PrismOrientationError::{Inward, Structure, Unsupported};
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
        return Err(Unsupported("rectangular prism topology"));
    }
    let native = solidcraft_smlib::Brep::from_record(record, true).map_err(|_| Structure)?;
    if !native.is_manifold_solid().map_err(|_| Structure)? {
        return Err(Structure);
    }
    let plates: Vec<_> = record.faces.iter().map(Plate::of).collect::<Option<_>>().ok_or(Unsupported("axis-aligned planes"))?;
    let start_plate = plates.get(start as usize).ok_or(Unsupported("opposing cap IDs"))?;
    let far_plate = plates.get(far as usize).ok_or(Unsupported("opposing cap IDs"))?;
    if start_plate.axis != far_plate.axis || start_plate.level() == far_plate.level() {
        return Err(Unsupported("opposing cap IDs"));
    }
    // Two distinct supporting planes per world axis. Their strict midpoint
    // fixes the same transverse world coordinates on every axial line.
    let (mid, high) = grid(&plates).ok_or(Unsupported("six separated supporting planes"))?;
    let mut corners = [None; 8];
    let mut visits = [0; 8];
    for (id, plate) in plates.iter().enumerate() {
        let f = record.faces.get(id).ok_or(Structure)?;
        let id = id as u32;
        let axis_of = |other: u32| Some(plates.get(other as usize)?.axis);
        let ring = face_ring(record, faces, id, plate, axis_of, mid, start_plate.axis).ok_or(Unsupported("face ring or edge exclusion"))?;
        let uv = plate.project(mid).ok_or(Unsupported("face interior"))?;
        if !(0..2).all(|k| f.domain[k][0] < uv[k].lo && uv[k].hi < f.domain[k][1]) || !positive_interior(&ring.uv, uv).unwrap_or(false) {
            return Err(Unsupported("face winding or corner joins"));
        }
        for i in 0..4 {
            let vertex = ring.vertices[i] as usize;
            let adjacent = [id, ring.neighbors[(i + 3) % 4], ring.neighbors[i]];
            let mut by_axis = [None; 3];
            for face in adjacent {
                let plane = plates.get(face as usize).ok_or(Structure)?;
                if by_axis[plane.axis].replace(face == high[plane.axis]).is_some() {
                    return Err(Unsupported("vertex link"));
                }
            }
            let [Some(x), Some(y), Some(z)] = by_axis else { return Err(Unsupported("vertex link")) };
            let corner = usize::from(x) + 2 * usize::from(y) + 4 * usize::from(z);
            let use_ = corners.get_mut(vertex).ok_or(Structure)?;
            if use_.is_some_and(|before| before != corner) {
                return Err(Unsupported("vertex link"));
            }
            *use_ = Some(corner);
            *visits.get_mut(vertex).ok_or(Structure)? += 1;
        }
    }
    corners.sort_unstable();
    if visits != [3; 8] || !corners.into_iter().eq((0..8).map(Some)) {
        return Err(Unsupported("vertex link"));
    }
    // The supported shell is face-connected: each face is joined to the four
    // faces on the other axes, and each corner's three faces join in a cycle.
    // All four side planes are disjoint from the witness line. The far plane
    // lies strictly behind the start; edge and vertex checks used their actual
    // coordinates, not a snapped rectangular surrogate. The tail is clear.
    let normal_positive = start_plate.normal_positive();
    let exit_positive = start_plate.level() > far_plate.level();
    if trim::shell_forward(faces, start) != Some(normal_positive == exit_positive) {
        return Err(Inward);
    }
    Ok(())
}

/// Prove only the outward sign of a known retained solid. The caller must
/// establish independently valid tolerant native boundary geometry and supply
/// the history-identified cap and section, and the signed original travel along
/// the cap's world axis. This does not select a split result or validate a cut.
pub(in crate::splitface) fn retained_start_outward(
    record: &Brep,
    start: u32,
    section: u32,
    travel_positive: bool,
) -> Result<(), PrismOrientationError> {
    use PrismOrientationError::{Inward, Structure, Unsupported};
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
        return Err(Unsupported("retained prism topology"));
    }
    let native = solidcraft_smlib::Brep::from_record(record, true).map_err(|_| Structure)?;
    if !native.is_manifold_solid().map_err(|_| Structure)? {
        return Err(Structure);
    }
    let section_face = record.faces.get(section as usize).ok_or(Unsupported("generated section"))?;
    let plates: Vec<_> = record.faces.iter().map(Plate::of).collect();
    let cap = plates.get(start as usize).and_then(Option::as_ref).ok_or(Unsupported("start cap"))?;
    let travel = cap.axis;
    let mut mid = [cap.level(); 3];
    let mut high = [if travel_positive { section } else { start }; 3];
    let mut axes = [travel; 6];
    for (i, p) in plates.iter().enumerate() {
        if i == section as usize {
            if p.is_some() {
                return Err(Unsupported("generated section"));
            }
        } else {
            let p = p.as_ref().ok_or(Unsupported("four side planes and start cap"))?;
            if i != start as usize && p.axis == travel {
                return Err(Unsupported("four side planes and start cap"));
            }
            axes[i] = p.axis;
        }
    }
    for k in (0..3).filter(|&k| k != travel) {
        let mut pair = plates.iter().enumerate().filter_map(|(i, p)| p.as_ref().filter(|p| p.axis == k).map(|p| (i, p.level())));
        let [Some((a, x)), Some((b, y)), None] = [pair.next(), pair.next(), pair.next()] else { return Err(Unsupported("four side planes")) };
        mid[k] = x.midpoint(y);
        if !(x.min(y) < mid[k] && mid[k] < x.max(y)) {
            return Err(Unsupported("separated side planes"));
        }
        high[k] = if x > y { a } else { b } as u32;
    }
    retained_links(record, faces, axes, high).ok_or(Unsupported("retained shell links"))?;
    let axis_of = |other: u32| axes.get(other as usize).copied();
    let ring = face_ring(record, faces, start, cap, axis_of, mid, travel).ok_or(Unsupported("start ring or edge exclusion"))?;
    let uv = cap.project(mid).ok_or(Unsupported("start interior"))?;
    let domain = record.faces[start as usize].domain;
    if !(0..2).all(|i| domain[i][0] < uv[i].lo && uv[i].hi < domain[i][1]) || positive_interior(&ring.uv, uv) != Some(true) {
        return Err(Unsupported("start interior"));
    }
    let hull = super::section::restricted_hull(record, section).ok_or(Unsupported("restricted generated section"))?;
    let behind = |r: I| {
        if travel_positive { r.lo > cap.level() } else { r.hi < cap.level() }
    };
    if !behind(hull[travel]) {
        return Err(Unsupported("section not strictly behind start"));
    }
    let excludes = |h: [I; 3]| behind(h[travel]) || (0..3).any(|i| i != travel && (mid[i] < h[i].lo || h[i].hi < mid[i]));
    let [Loop::Edges { edges }] = section_face.loops.as_slice() else { return Err(Unsupported("generated section")) };
    // The restricted hull already encloses all active spatial edges on this
    // actual section. Check the other edges and every vertex independently.
    for (i, edge) in record.edges.iter().enumerate() {
        if !edges.iter().any(|u| u.edge as usize == i) && !active_line_hull(edge).is_some_and(excludes) {
            return Err(Unsupported("competing active edge"));
        }
    }
    if !record.vertices.iter().all(|v| excludes(v.point.map(I::point))) {
        return Err(Unsupported("competing vertex"));
    }
    // All other face planes miss the line, the raw generated winding is
    // behind the start, and the cap has positive raw UV winding. Only now
    // compare the actual face-use with the transverse exit direction.
    if trim::shell_forward(faces, start) != Some(cap.normal_positive() != travel_positive) {
        return Err(Inward);
    }
    Ok(())
}

fn active_line_hull(edge: &Edge) -> Option<[I; 3]> {
    let Curve::Line { start, end } = *edge.parameters() else { return None };
    let [lo, hi] = edge.interval;
    if !(0.0 <= lo && lo < hi && hi <= 1.0) {
        return None;
    }
    let mut hull = [I::point(0.0); 3];
    for (i, q) in hull.iter_mut().enumerate() {
        let a = I::point(start[i]);
        let d = I::point(end[i]).sub(a)?;
        let lo = a.add(d.mul(I::point(lo))?)?;
        let hi = a.add(d.mul(I::point(hi))?)?;
        *q = I { lo: lo.lo.min(hi.lo), hi: lo.hi.max(hi.hi) };
    }
    Some(hull)
}

/// The section occupies one combinatorial end family, not a plane. Check
/// complete reciprocal quads and each vertex's cyclic link by that family.
fn retained_links(record: &Brep, shell: &[solidcore_record::brep::OrientedFace], axes: [usize; 6], high: [u32; 3]) -> Option<()> {
    let mut corners = [None; 8];
    let mut visits = [0; 8];
    for (id, f) in record.faces.iter().enumerate() {
        let [Loop::Edges { edges }] = f.loops.as_slice() else { return None };
        let edges: &[_; 4] = edges.as_slice().try_into().ok()?;
        let forward = trim::shell_forward(shell, id as u32)?;
        let mut ends = [[0; 2]; 4];
        let mut neighbors = [0; 4];
        for (i, u) in edges.iter().enumerate() {
            let edge = record.edges.get(u.edge as usize)?;
            let (other, other_forward) = trim::mate(record, id as u32, i, u, edge)?;
            if axes[id] == *axes.get(other as usize)?
                || neighbors[..i].contains(&other)
                || (u.forward == forward) == (other_forward == trim::shell_forward(shell, other)?)
            {
                return None;
            }
            neighbors[i] = other;
            let [a, b] = edge.vertices;
            ends[i] = if u.forward { [a, b] } else { [b, a] };
        }
        for i in 0..4 {
            let j = (i + 3) % 4;
            let v = ends[i][0];
            if ends[j][1] != v || ends[..i].iter().any(|e| e[0] == v) {
                return None;
            }
            let mut by_axis = [None; 3];
            for f in [id as u32, neighbors[i], neighbors[j]] {
                let k = axes[f as usize];
                if by_axis[k].replace(f == high[k]).is_some() {
                    return None;
                }
            }
            let [Some(x), Some(y), Some(z)] = by_axis else { return None };
            let corner = usize::from(x) + 2 * usize::from(y) + 4 * usize::from(z);
            let has = corners.get_mut(v as usize)?;
            if has.is_some_and(|old| old != corner) {
                return None;
            }
            *has = Some(corner);
            *visits.get_mut(v as usize)? += 1;
        }
    }
    corners.sort_unstable();
    (visits == [3; 8] && corners.into_iter().eq((0..8).map(Some))).then_some(())
}

struct Plate {
    origin: [f64; 3],
    axis: usize,
    uv_axes: [usize; 2],
    uv_positive: [bool; 2],
}

impl Plate {
    fn of(face: &Face) -> Option<Self> {
        let Surface::Plane { origin, u_axis, v_axis } = *face.parameters() else { return None };
        let signed_axis = |p: [f64; 3]| {
            let i = p.iter().position(|&x| x != 0.0)?;
            (p[i].abs() == 1.0 && (0..3).all(|k| k == i || p[k] == 0.0)).then_some((i, p[i] > 0.0))
        };
        let (u, up) = signed_axis(u_axis)?;
        let (v, vp) = signed_axis(v_axis)?;
        let axis = (0..3).find(|&k| k != u && k != v)?;
        (u != v).then_some(Self { origin, axis, uv_axes: [u, v], uv_positive: [up, vp] })
    }

    fn level(&self) -> f64 {
        self.origin[self.axis]
    }

    fn normal_positive(&self) -> bool {
        (self.uv_axes[0] == (self.axis + 1) % 3) == (self.uv_positive[0] == self.uv_positive[1])
    }

    fn project(&self, p: [f64; 3]) -> Option<[I; 2]> {
        let at = |i: usize| {
            let k = self.uv_axes[i];
            let [a, b] = if self.uv_positive[i] { [p[k], self.origin[k]] } else { [self.origin[k], p[k]] };
            I::point(a).sub(I::point(b))
        };
        Some([at(0)?, at(1)?])
    }

    fn lift_distance(&self, p: [f64; 2], q: [f64; 3]) -> Option<f64> {
        let offset = |i: usize| {
            let k = self.uv_axes[i];
            let p = if self.uv_positive[i] { p[i] } else { -p[i] };
            I::point(self.origin[k]).add(I::point(p))?.sub(I::point(q[k]))
        };
        let z = I::point(self.level()).sub(I::point(q[self.axis]))?;
        Some(I::point(offset(0)?.abs_upper()).add(I::point(offset(1)?.abs_upper()))?.add(I::point(z.abs_upper()))?.hi)
    }
}

fn grid(plates: &[Plate]) -> Option<([f64; 3], [u32; 3])> {
    let mut mid = [0.0; 3];
    let mut high = [0; 3];
    for i in 0..3 {
        let mut pair = plates.iter().enumerate().filter(|(_, p)| p.axis == i);
        let (a, pa) = pair.next()?;
        let (b, pb) = pair.next()?;
        if pair.next().is_some() {
            return None;
        }
        let (lo, hi) = (pa.level().min(pb.level()), pa.level().max(pb.level()));
        mid[i] = lo.midpoint(hi);
        if !(lo < mid[i] && mid[i] < hi) {
            return None;
        }
        high[i] = if pa.level() > pb.level() { a } else { b } as u32;
    }
    Some((mid, high))
}

struct Ring {
    uv: [[[f64; 2]; 2]; 4],
    vertices: [u32; 4],
    neighbors: [u32; 4],
}

fn face_ring(
    record: &Brep,
    shell: &[solidcore_record::brep::OrientedFace],
    id: u32,
    plate: &Plate,
    axis_of: impl Fn(u32) -> Option<usize>,
    mid: [f64; 3],
    travel: usize,
) -> Option<Ring> {
    let [Loop::Edges { edges }] = record.faces.get(id as usize)?.loops.as_slice() else { return None };
    let uses: &[_; 4] = edges.as_slice().try_into().ok()?;
    let mut uv = [[[0.0; 2]; 2]; 4];
    let mut vertices = [0; 4];
    let mut ends = [0; 4];
    let mut neighbors = [0; 4];
    let forward = trim::shell_forward(shell, id)?;
    for (i, u) in uses.iter().enumerate() {
        let edge = record.edges.get(u.edge as usize)?;
        let (other, other_forward) = trim::mate(record, id, i, u, edge)?;
        if axis_of(other)? == plate.axis
            || neighbors[..i].contains(&other)
            || (u.forward == forward) == (other_forward == trim::shell_forward(shell, other)?)
        {
            return None;
        }
        neighbors[i] = other;
        let Curve2::Spline { knots, points } = &u.pcurve else { return None };
        let &[p, q]: &[[f64; 2]; 2] = points.as_slice().try_into().ok()?;
        let points = if u.forward { [p, q] } else { [q, p] };
        if knots != &[0.0, 0.0, 1.0, 1.0] || p == q {
            return None;
        }
        let (v, w) = linked_line(record, plate, edge, points, u.forward, mid, travel)?;
        uv[i] = points;
        vertices[i] = v;
        ends[i] = w;
    }
    for i in 0..4 {
        let j = (i + 1) % 4;
        if ends[i] != vertices[j] || vertices[..i].contains(&vertices[i]) {
            return None;
        }
        let [p, q] = [uv[i][1], uv[j][0]];
        let gap = I::point(I::point(p[0]).sub(I::point(q[0]))?.abs_upper()).add(I::point(I::point(p[1]).sub(I::point(q[1]))?.abs_upper()))?;
        let vertex = record.vertices.get(ends[i] as usize)?;
        if !(gap.hi < record.tolerance && gap.hi < vertex.tolerance) {
            return None;
        }
    }
    Some(Ring { uv, vertices, neighbors })
}

fn linked_line(record: &Brep, plate: &Plate, edge: &Edge, uv: [[f64; 2]; 2], forward: bool, mid: [f64; 3], travel: usize) -> Option<(u32, u32)> {
    let Curve::Line { start, end } = *edge.parameters() else { return None };
    if edge.interval != [0.0, 1.0] || start == end {
        return None;
    }
    let [a, b] = if forward { [start, end] } else { [end, start] };
    let [v, w] = if forward { edge.vertices } else { [edge.vertices[1], edge.vertices[0]] };
    let transverse = |k: usize, lo: f64, hi: f64| mid[k] < lo || hi < mid[k];
    // For a linear active edge the endpoint hull bounds the complete edge.
    if !(0..3).any(|k| k != travel && transverse(k, a[k].min(b[k]), a[k].max(b[k]))) {
        return None;
    }
    for ((p, q), vertex) in uv.into_iter().zip([a, b]).zip([v, w]) {
        let vertex = record.vertices.get(vertex as usize)?;
        let vx = vertex.point;
        if !(0..3).any(|k| k != travel && transverse(k, vx[k], vx[k])) {
            return None;
        }
        let lift = plate.lift_distance(p, q)?;
        let mut gap = I::point(0.0);
        for (q, x) in q.into_iter().zip(vx) {
            gap = gap.add(I::point(I::point(q).sub(I::point(x))?.abs_upper()))?;
        }
        let bound = I::point(lift).add(gap)?.hi;
        if !(bound < record.tolerance && bound < edge.tolerance && bound < vertex.tolerance) {
            return None;
        }
    }
    Some((v, w))
}

fn turn(a: [f64; 2], b: [f64; 2], c: [I; 2]) -> Option<bool> {
    let a = a.map(I::point);
    det([I::point(b[0]).sub(a[0])?, I::point(b[1]).sub(a[1])?], [c[0].sub(a[0])?, c[1].sub(a[1])?])?.sign()
}

fn disjoint(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let one_side = |a, b, c: [f64; 2], d: [f64; 2]| turn(a, b, c.map(I::point)).is_some_and(|s| turn(a, b, d.map(I::point)) == Some(s));
    (0..2).any(|k| a[k].max(b[k]) < c[k].min(d[k]) || c[k].max(d[k]) < a[k].min(b[k])) || one_side(a, b, c, d) || one_side(c, d, a, b)
}

fn positive_interior(sides: &[[[f64; 2]; 2]; 4], point: [I; 2]) -> Option<bool> {
    // The pinned native UV walk includes straight connectors between consecutive
    // active limits. The only canceled tails are exact axis-collinear terminal
    // retraces, isolated from every other original segment.
    let mut reduced = *sides;
    for i in 0..4 {
        let j = (i + 1) % 4;
        let [[a, p], [q, b]] = [sides[i], sides[j]];
        if p == q {
            continue;
        }
        let between = |a: [f64; 2], m: [f64; 2], b: [f64; 2]| {
            (0..2).any(|k| {
                let l = 1 - k;
                a[k] == m[k] && m[k] == b[k] && a[l].min(b[l]) < m[l] && m[l] < a[l].max(b[l])
            })
        };
        let incoming_retrace = between(a, q, p);
        let outgoing_retrace = between(q, p, b);
        if incoming_retrace || outgoing_retrace {
            if incoming_retrace == outgoing_retrace
                || !(0..4).filter(|&k| k != i && k != j).all(|k| disjoint(p, q, sides[k][0], sides[k][1]))
                || !(0..4).filter(|&k| k != i).all(|k| disjoint(p, q, sides[k][1], sides[(k + 1) % 4][0]))
            {
                return None;
            }
            if incoming_retrace {
                turn(p, q, b.map(I::point))?;
                reduced[i][1] = q;
            } else {
                turn(p, q, a.map(I::point))?;
                reduced[j][0] = p;
            }
        }
    }
    let mut path: Vec<_> = reduced.iter().flatten().copied().collect();
    path.dedup();
    if path.first() == path.last() {
        path.pop();
    }
    // Fuse only exactly axis-collinear forward steps. This changes neither the
    // locus nor the winding. A retrace or unproved near-collinearity is refused.
    loop {
        let n = path.len();
        let fuse = (0..n).find(|&i| {
            let [a, b, c] = [path[(i + n - 1) % n], path[i], path[(i + 1) % n]];
            (0..2).any(|k| {
                let j = 1 - k;
                a[k] == b[k] && b[k] == c[k] && ((a[j] < b[j] && b[j] < c[j]) || (c[j] < b[j] && b[j] < a[j]))
            })
        });
        let Some(i) = fuse else { break };
        path.remove(i);
    }
    let n = path.len();
    if n < 3 {
        return None;
    }
    let mut winding = 0;
    for i in 0..n {
        let [a, b, c] = [path[i], path[(i + 1) % n], path[(i + 2) % n]];
        turn(a, b, c.map(I::point))?; // adjacent segments meet only at their common vertex
        for j in i + 2..n {
            if (j + 1) % n != i && !disjoint(a, b, path[j], path[(j + 1) % n]) {
                return None;
            }
        }
        let above = |v: f64| {
            if v > point[1].hi {
                Some(true)
            } else if v < point[1].lo {
                Some(false)
            } else {
                None
            }
        };
        let (a_up, b_up) = (above(a[1])?, above(b[1])?);
        if a_up != b_up && turn(a, b, point)? == b_up {
            winding += if b_up { 1 } else { -1 };
        }
    }
    Some(winding == 1)
}
