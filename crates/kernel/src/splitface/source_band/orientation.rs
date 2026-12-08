//! Constructive exterior-side witness for a narrow family of native Tubes.

use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Face, Loop, OrientedFace, Shell, Surface};

use super::{I, check_turn, det, quadratic_domain, rim, trim, trim::SeamedLoop};

mod collar;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::splitface) enum TubeOrientationError {
    Structure,
    Unsupported(&'static str),
    Inward,
}

/// Prove the material shell of this exact record faces outward. Only two complete
/// world-Z cylinder bands linked by two planar annuli are supported. This is not
/// a cut operation or an orientation proof for arbitrary native solids. Requires
/// independent boundary admissibility; use `tube_admissible` when proving that too.
#[cfg(test)]
pub(in crate::splitface) fn tube_outward(record: &Brep) -> Result<(), TubeOrientationError> {
    use TubeOrientationError::Unsupported;
    let (_, faces) = tube_structure(record)?;
    let [outer, inner] = ordered_walls(record)?;
    let links = tube_link(record, &outer, &inner).ok_or(Unsupported("annular cap links"))?;
    witness_outward(faces, &outer, &inner, links.altitudes)
}

/// The scoped native-tolerant Tube contract: linked and isolated cap/rim
/// collars, independently witnessed outward use, and native validity as an
/// additional check. Does not claim exact embedding or select a split part.
#[cfg(test)]
pub(in crate::splitface) fn tube_admissible(record: &Brep) -> Result<(), TubeOrientationError> {
    proved_tube(record).map(|_| ())
}

struct ProvedTube {
    end_collars: [I; 2],
    bands: [u32; 2],
}

pub(in crate::splitface) struct SelectedCollars<'a> {
    record: &'a Brep,
    id: u32,
    end_collars: [I; 2],
}

#[derive(Debug, Eq, PartialEq)]
pub(in crate::splitface) enum SectionGapError {
    WrongSource,
    UnprovedSection,
    CollarContact,
}

pub(in crate::splitface) fn selected_collars(record: &Brep, face: u32) -> Result<SelectedCollars<'_>, TubeOrientationError> {
    let proved = proved_tube(record)?;
    if !proved.bands.contains(&face) {
        return Err(TubeOrientationError::Unsupported("selected face is not a proved Tube band"));
    }
    Ok(SelectedCollars { record, id: face, end_collars: proved.end_collars })
}

impl SelectedCollars<'_> {
    /// Both source identity and selected band must match, and the *complete*
    /// actual generated face, active lifted edges and join boxes must be
    /// strictly between the already outward-expanded world-Z end envelopes.
    pub(in crate::splitface) fn require_gap(&self, source: &Brep, face: u32, retained: &Brep, section: u32) -> Result<(), SectionGapError> {
        if !std::ptr::eq(self.record, source) || self.id != face {
            return Err(SectionGapError::WrongSource);
        }
        let [low, high] = self.end_collars;
        let [_, _, z] = super::section::restricted_hull(retained, section).ok_or(SectionGapError::UnprovedSection)?;
        if !(low.hi < z.lo && z.hi < high.lo) {
            return Err(SectionGapError::CollarContact);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn test_collars(record: &Brep, id: u32, end_collars: [I; 2]) -> SelectedCollars<'_> {
    SelectedCollars { record, id, end_collars }
}

fn proved_tube(record: &Brep) -> Result<ProvedTube, TubeOrientationError> {
    use TubeOrientationError::{Inward, Unsupported};
    let (native, faces) = tube_structure(record)?;
    let [outer, inner] = ordered_walls(record)?;
    let links = tube_link(record, &outer, &inner).ok_or(Unsupported("annular cap links"))?;
    let end_collars = collar::verify(record, [&outer, &inner], &links)?;
    witness_outward(faces, &outer, &inner, end_collars)?;
    if !outer.routing.material_inside || inner.routing.material_inside {
        return Err(Inward);
    }
    for (end, id) in links.caps.into_iter().enumerate() {
        let cap = PlanarCap::of(record.faces.get(id as usize).ok_or(Unsupported("annular cap links"))?).ok_or(Unsupported("annular cap links"))?;
        let use_forward = trim::shell_forward(faces, id).ok_or(Unsupported("annular cap links"))?;
        if (cap.projection_positive == use_forward) != (end == 1) {
            return Err(Inward);
        }
    }
    let report = native.check(solidcraft_smlib::CheckLevel::All).map_err(|_| Unsupported("native Tube validity"))?;
    if !report.is_valid() {
        return Err(Unsupported("native Tube validity"));
    }
    Ok(ProvedTube { end_collars, bands: [outer.id, inner.id] })
}

fn tube_structure(record: &Brep) -> Result<(solidcraft_smlib::Brep, &[OrientedFace]), TubeOrientationError> {
    use TubeOrientationError::{Structure, Unsupported};
    record.validate_built().map_err(|_| Structure)?;
    let [outside, material] = record.regions.as_slice() else { return Err(Unsupported("regions")) };
    let [Shell::Faces { faces, wires }] = record.shells.as_slice() else { return Err(Unsupported("shell")) };
    if outside.void || material.void || outside.shells != [0] || material.shells != [0] || !wires.is_empty() {
        return Err(Unsupported("single material shell"));
    }
    if (record.faces.len(), record.edges.len(), record.vertices.len(), faces.len()) != (4, 6, 4, 4) {
        return Err(Unsupported("tube topology"));
    }
    // Native manifold incidence is structural only, not exterior evidence.
    let native = solidcraft_smlib::Brep::from_record(record, true).map_err(|_| Structure)?;
    if !native.is_manifold_solid().map_err(|_| Structure)? {
        return Err(Structure);
    }
    Ok((native, faces))
}

fn ordered_walls(record: &Brep) -> Result<[Wall<'_>; 2], TubeOrientationError> {
    use TubeOrientationError::Unsupported;
    let mut cylinders = record.faces.iter().enumerate().filter_map(|(i, f)| match &f.surface {
        Surface::Cylinder { radius, .. } => Some((i as u32, *radius)),
        _ => None,
    });
    let [Some((a, ra)), Some((b, rb))] = [cylinders.next(), cylinders.next()] else { return Err(Unsupported("two cylinder bands")) };
    if cylinders.next().is_some() {
        return Err(Unsupported("two cylinder bands"));
    }
    let [outer, inner] = if ra > rb { [a, b] } else { [b, a] };
    Ok([Wall::of(record, outer).ok_or(Unsupported("outer band"))?, Wall::of(record, inner).ok_or(Unsupported("inner band"))?])
}

fn witness_outward(faces: &[OrientedFace], outer: &Wall<'_>, inner: &Wall<'_>, end_bounds: [I; 2]) -> Result<(), TubeOrientationError> {
    use TubeOrientationError::{Inward, Unsupported};
    exterior_tail(outer, inner, outer.centre, end_bounds).ok_or(Unsupported("transverse exterior tail"))?;
    // U is the monotone angular axis and V is the monotone axial axis.
    // At the proved negative-Y angular crossing, raw Su×Sv has a strictly
    // negative Y component iff those two travel directions have the same sign.
    let natural_outward = outer.routing.carrier.sweep_ccw == outer.axial_up;
    if trim::shell_forward(faces, outer.id) != Some(natural_outward) {
        return Err(Inward);
    }
    Ok(())
}

struct Wall<'a> {
    id: u32,
    centre: [f64; 2],
    radius: I,
    routing: SeamedLoop,
    axial_up: bool,
    net: &'a [Vec<[f64; 4]>],
    // Low, high in world Z, not face parameter order.
    rims: [u32; 2],
    rim_errors: [f64; 2],
    seam: [I; 2],
    seam_id: u32,
}

impl<'a> Wall<'a> {
    fn of(record: &'a Brep, id: u32) -> Option<Self> {
        let face = record.faces.get(id as usize)?;
        let Surface::Cylinder { frame, radius } = &face.surface else { return None };
        let Surface::RationalSpline { homogeneous, .. } = face.parameters() else { return None };
        let routing = trim::seamed_loop(record, id)?;
        let err = I::point(routing.carrier.radial_error);
        let radius = I::point(*radius);
        let radius = I { lo: radius.sub(err)?.lo, hi: radius.add(err)?.hi };
        let axial_up = routing.carrier.axial[0][1] < routing.carrier.axial[1][0];
        if routing.carrier.axis != 2 {
            return None;
        }
        let mut rims = routing.rims.each_ref().map(|r| r.edge);
        let mut rim_errors = rim::bounds(record, id)?;
        if !axial_up {
            rims.reverse();
            rim_errors.reverse();
        }
        let [Loop::Edges { edges }] = face.loops.as_slice() else { return None };
        let seam_id = edges.iter().find(|u| !rims.contains(&u.edge))?.edge;
        let edge = record.edges.get(seam_id as usize)?;
        let Curve::Line { start, end } = edge.parameters() else { return None };
        let axis = |i: usize| {
            let a = I::point(start[i]);
            let d = I::point(end[i]).sub(a)?;
            let t = I { lo: edge.interval[0], hi: edge.interval[1] };
            a.add(t.mul(d)?)
        };
        Some(Self {
            id,
            centre: [frame.origin[0], frame.origin[1]],
            radius,
            routing,
            axial_up,
            net: homogeneous,
            rims,
            rim_errors,
            seam: [axis(0)?, axis(1)?],
            seam_id,
        })
    }

    fn axial_limits(&self) -> [[f64; 2]; 2] {
        let ends = self.routing.carrier.axial;
        if self.axial_up { ends } else { [ends[1], ends[0]] }
    }
}

struct TubeLinks {
    centre: [f64; 2],
    altitudes: [I; 2],
    caps: [u32; 2],
    // Outer, inner for each of the low and high world-Z caps.
    rings: [[CapRing; 2]; 2],
}

#[derive(Clone, Copy)]
struct CapRing {
    altitude: I,
    lift_error: f64,
    projected: [[I; 2]; 9],
}

fn tube_link(record: &Brep, outer: &Wall<'_>, inner: &Wall<'_>) -> Option<TubeLinks> {
    let centre = outer.centre;
    let centre_offset = I::point(I::point(centre[0]).sub(I::point(inner.centre[0]))?.abs_upper())
        .add(I::point(I::point(centre[1]).sub(I::point(inner.centre[1]))?.abs_upper()))?;
    // Covers the walls relative to a common centre for the annular comparison.
    let inner_radius = I { lo: I::point(inner.radius.lo).sub(centre_offset)?.lo, hi: I::point(inner.radius.hi).add(centre_offset)?.hi };
    if !(inner_radius.lo > 0.0 && inner_radius.hi < outer.radius.lo) {
        return None;
    }
    let mut edge_ids = [outer.seam_id, inner.seam_id, outer.rims[0], outer.rims[1], inner.rims[0], inner.rims[1]];
    edge_ids.sort_unstable();
    if !edge_ids.into_iter().eq(0..record.edges.len() as u32) {
        return None;
    }
    let cap_id = |edge: &Edge, wall| {
        let [a, b] = edge.uses.as_slice() else { return None };
        match (a.face == wall, b.face == wall) {
            (true, false) => Some(b.face),
            (false, true) => Some(a.face),
            _ => None,
        }
    };
    let mut caps = [outer.id; 2];
    let mut altitudes = [I::point(0.0); 2];
    let mut all_rings = [[None; 2]; 2];
    let mut vertices = [0; 4];
    for (end, altitude) in altitudes.iter_mut().enumerate() {
        let outer_rim = record.edges.get(outer.rims[end] as usize)?;
        let inner_rim = record.edges.get(inner.rims[end] as usize)?;
        let cap = cap_id(outer_rim, outer.id)?;
        if [outer.id, inner.id].contains(&cap) || cap_id(inner_rim, inner.id)? != cap {
            return None;
        }
        caps[end] = cap;
        let cap = PlanarCap::of(record.faces.get(cap as usize)?)?;
        *altitude = cap.altitude;
        let rings = [(outer, outer_rim, outer.radius), (inner, inner_rim, inner_radius)];
        let mut radial = [I::point(0.0); 2];
        for (i, (wall, edge, radius)) in rings.into_iter().enumerate() {
            let id = wall.rims[end];
            let index = edge.vertices[0];
            if edge.vertices != [index; 2] {
                return None;
            }
            vertices[2 * end + i] = index;
            // Full cap chart, full active pcurve/physical rim, and the linked vertex.
            let ring = cap.ring(id, edge, centre, i == 0, record.tolerance)?;
            let z = ring.altitude;
            all_rings[end][i] = Some(ring);
            let vz = record.vertices.get(index as usize)?.point[2];
            altitude.lo = altitude.lo.min(z.lo).min(vz);
            altitude.hi = altitude.hi.max(z.hi).max(vz);
            let error = I::point(ring.lift_error).add(I::point(wall.rim_errors[end]))?;
            radial[i] = I { lo: I::point(radius.lo).sub(error)?.lo, hi: I::point(radius.hi).add(error)?.hi };
        }
        if !(radial[1].lo > 0.0 && radial[1].hi < radial[0].lo) {
            return None;
        }
    }
    vertices.sort_unstable();
    // Four distinct rim vertices, each with just its wall seam and rim. At a
    // vertex the two wall corners link through the seam, and the cap corner
    // joins their remaining ends through the two uses of the closed rim.
    let [[a, b], [c, d]] = all_rings;
    (caps[0] != caps[1] && vertices.into_iter().eq(0..record.vertices.len() as u32)).then_some(TubeLinks {
        centre,
        altitudes,
        caps,
        rings: [[a?, b?], [c?, d?]],
    })
}

struct PlanarCap<'a> {
    origin: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    loops: [&'a [solidcore_record::brep::OrientedEdge]; 2],
    projection_positive: bool,
    altitude: I,
}

impl<'a> PlanarCap<'a> {
    fn of(face: &'a Face) -> Option<Self> {
        let Surface::Plane { origin, u_axis: u, v_axis: v } = *face.parameters() else { return None };
        let [Loop::Edges { edges: a }, Loop::Edges { edges: b }] = face.loops.as_slice() else { return None };
        let uv = face.domain.map(|[lo, hi]| I { lo, hi });
        let altitude = I::point(origin[2]).add(I::point(u[2]).mul(uv[0])?)?.add(I::point(v[2]).mul(uv[1])?)?;
        let xy = |a: [f64; 3]| [I::point(a[0]), I::point(a[1])];
        let projection_positive = det(xy(u), xy(v))?.sign()?;
        Some(Self { origin, u, v, loops: [a, b], projection_positive, altitude })
    }

    fn ring(&self, id: u32, edge: &Edge, [cx, cy]: [f64; 2], outer: bool, budget: f64) -> Option<CapRing> {
        let [[a], [b]] = self.loops else { return None };
        // Schema 4: the first curve is the outer wire of a bounded face.
        let use_ = if outer { a } else { b };
        if use_.edge != id {
            return None;
        }
        let Curve2::RationalSpline { knots, homogeneous } = &use_.pcurve else { return None };
        let Curve::RationalSpline { knots: physical_knots, homogeneous: physical } = edge.parameters() else { return None };
        if quadratic_domain(knots)? != edge.interval || knots != physical_knots {
            return None;
        }
        let points: &[[f64; 3]; 9] = homogeneous.as_slice().try_into().ok()?;
        let physical: &[[f64; 4]; 9] = physical.as_slice().try_into().ok()?;
        if points[0] != points[8] {
            return None;
        }
        let mut projected = [[I::point(0.0); 2]; 9];
        let mut z = I { lo: f64::INFINITY, hi: f64::NEG_INFINITY };
        let mut lift_error: f64 = 0.0;
        for (i, (&[u, v, w], p)) in points.iter().zip(physical).enumerate() {
            if w <= 0.0 || w != p[3] {
                return None;
            }
            let w = I::point(w);
            let lift =
                |d: usize| I::point(self.origin[d]).mul(w)?.add(I::point(self.u[d]).mul(I::point(u))?)?.add(I::point(self.v[d]).mul(I::point(v))?);
            projected[i] = [lift(0)?.sub(I::point(cx).mul(w)?)?, lift(1)?.sub(I::point(cy).mul(w)?)?];
            let h = lift(2)?.div_pos(w)?;
            let g = I::point(p[2]).div_pos(w)?;
            z.lo = z.lo.min(h.lo).min(g.lo);
            z.hi = z.hi.max(h.hi).max(g.hi);
            let mut error = I::point(0.0);
            for (d, &coord) in p[..3].iter().enumerate() {
                error = error.add(I::point(lift(d)?.sub(I::point(coord))?.div_pos(w)?.abs_upper()))?;
            }
            lift_error = lift_error.max(error.hi);
        }
        // Equal positive weights and matching knots turn each component of
        // lift−edge into a weighted convex combination of coefficient errors.
        if !(lift_error < budget && lift_error < edge.tolerance) {
            return None;
        }
        let projected_ccw = (self.projection_positive == use_.forward) == outer;
        for i in [0, 2, 4, 6] {
            check_turn([projected[i], projected[i + 1], projected[i + 2]], projected_ccw)?;
        }
        Some(CapRing { altitude: z, lift_error, projected })
    }
}

fn exterior_tail(outer: &Wall<'_>, inner: &Wall<'_>, [cx, cy]: [f64; 2], [low, high]: [I; 2]) -> Option<()> {
    let [outer_low, outer_high] = outer.axial_limits();
    let [inner_low, inner_high] = inner.axial_limits();
    let lo = outer_low[1].max(inner_low[1]).max(low.hi);
    let hi = outer_high[0].min(inner_high[0]).min(high.lo);
    let z = lo.midpoint(hi);
    if !(lo < z && z < hi) {
        return None;
    }
    let inner_y = I::point(inner.centre[1]).sub(I::point(inner.radius.hi))?.lo.min(inner.seam[1].lo);
    let gap = I::point(inner_y).sub(I::point(cy).sub(I::point(outer.radius.lo))?)?.lo;
    if !(gap > 0.0 && inner_y < cy) {
        return None;
    }
    // Try the centre first, then two shifts small enough to leave a strict gap.
    // These are choices of an exact line, not evaluations of the surface.
    let shift = gap * 0.125;
    for x in [cx, cx + shift, cx - shift] {
        if radial_crossing(outer, [x, cy], inner_y).is_some() {
            return Some(());
        }
    }
    None
}

fn radial_crossing(wall: &Wall<'_>, [x, y]: [f64; 2], inner_y: f64) -> Option<()> {
    let dx = I::point(x).sub(I::point(wall.centre[0]))?.abs_upper();
    let floor = I::point(wall.radius.lo).sub(I::point(dx))?.lo;
    if !(floor > 0.0 && I::point(y).sub(I::point(floor))?.hi < inner_y) {
        return None;
    }
    // Neither the physical seam nor the parametric seam can meet the line.
    if !(x < wall.seam[0].lo || wall.seam[0].hi < x) {
        return None;
    }
    let mut planar = [[I::point(0.0); 2]; 9];
    for (p, row) in planar.iter_mut().zip(wall.net) {
        let &[u, v, _, w] = row.first()?;
        let w = I::point(w);
        *p = [I::point(u).sub(I::point(x).mul(w)?)?, I::point(v).sub(I::point(y).mul(w)?)?];
    }
    for i in [0, 2, 4, 6] {
        planar[i][0].sign()?; // no crossing at a knot, including the seam
        check_turn([planar[i], planar[i + 1], planar[i + 2]], wall.routing.carrier.sweep_ccw)?;
    }
    // Exactly one negative-Y radial crossing per full turn about (x,y).
    // Strict angular derivative gives transversality; the ruled, strictly
    // axial generators cover z. Source seam-limit spans plus their native
    // collinear UV connectors close the exact rectangle. The other crossing
    // points toward positive Y; all caps, rims, vertices and the inner wall/
    // seam are excluded on the entire unbounded tail by the slab/gap bounds.
    Some(())
}
