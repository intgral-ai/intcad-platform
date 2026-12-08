//! Complete cap/rim collars for the two ruled bands of a native Tube.
//! Bounds the tolerance-aware join, not an exactly embedded replacement.

use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Face, Surface};

use super::{I, PlanarCap, TubeLinks, TubeOrientationError, Wall, check_turn, det};
use crate::splitface::source_band::dot;

pub(super) fn verify(record: &Brep, walls: [&Wall<'_>; 2], links: &TubeLinks) -> Result<[I; 2], TubeOrientationError> {
    use TubeOrientationError::Unsupported;
    let mut radial = [I { lo: f64::INFINITY, hi: f64::NEG_INFINITY }; 2];
    let mut altitude = links.altitudes;
    for (end, cap_id) in links.caps.into_iter().enumerate() {
        let face = record.faces.get(cap_id as usize).ok_or(Unsupported("annular cap links"))?;
        let cap = PlanarCap::of(face).ok_or(Unsupported("annular cap links"))?;
        trims_in_domain(face, &cap).ok_or(Unsupported("cap trim domain"))?;
        let plane = Plane::of(&cap, end == 1).ok_or(Unsupported("transverse cap ruling"))?;
        let mut max_collar: f64 = 0.0;
        for (band, wall) in walls.into_iter().enumerate() {
            let edge = record.edges.get(wall.rims[end] as usize).ok_or(Unsupported("annular cap links"))?;
            let seam = record.edges.get(wall.seam_id as usize).ok_or(Unsupported("annular cap links"))?;
            let vertex = record.vertices.get(edge.vertices[0] as usize).ok_or(Unsupported("annular cap links"))?;
            let budget = record.tolerance.min(edge.tolerance).min(seam.tolerance).min(vertex.tolerance);
            let delta = plane.wall_delta(wall, end).ok_or(Unsupported("transverse cap ruling"))?;
            let seam_delta = plane.seam_delta(seam, edge.vertices[0]).ok_or(Unsupported("transverse seam ruling"))?;

            let ring = links.rings[end][band];
            let Surface::Cylinder { radius, .. } = &record.faces.get(wall.id as usize).ok_or(Unsupported("wall radius"))?.surface else {
                return Err(Unsupported("wall radius"));
            };
            let radius = *radius;
            let bound = radial_pair(wall, edge, links.centre, radius, ring.projected).ok_or(Unsupported("ordered cap and wall radii"))?;
            let radial_gap = I::point(bound.wall).add(I::point(bound.cap)).ok_or(Unsupported("cap collar bound"))?;
            let on_plane = plane.radial_span(radial_gap).ok_or(Unsupported("cap collar bound"))?;
            // Seam error already covers the entire affine lift and the local
            // rim/vertex links. The separate cap lift covers the cap endpoints,
            // too. None of these recorded tolerances are replaced or enlarged.
            let collar = [wall.rim_errors[end], ring.lift_error, wall.routing.seam_error, delta.max(seam_delta), on_plane]
                .into_iter()
                .try_fold(I::point(0.0), |sum, term| sum.add(I::point(term)))
                .ok_or(Unsupported("cap collar bound"))?
                .hi;
            if !(collar < budget) {
                return Err(Unsupported("cap collar exceeds original tolerance"));
            }
            max_collar = max_collar.max(collar);
            let wall_and_seam = I::point(bound.wall).add(I::point(wall.routing.seam_error)).ok_or(Unsupported("radial collar isolation"))?.hi;
            let physical_collar = I::point(bound.physical).add(I::point(collar)).ok_or(Unsupported("radial collar isolation"))?.hi;
            let strip = expand(I::point(radius), wall_and_seam.max(physical_collar).max(bound.cap)).ok_or(Unsupported("radial collar isolation"))?;
            radial[band].lo = radial[band].lo.min(strip.lo);
            radial[band].hi = radial[band].hi.max(strip.hi);
        }
        // The bound being expanded already covers the complete cap chart, the
        // two lifted loops, physical rims and both rim vertices.
        altitude[end] = expand(altitude[end], max_collar).ok_or(Unsupported("axial collar isolation"))?;
    }
    if !(radial[1].lo > 0.0 && radial[1].hi < radial[0].lo) {
        return Err(Unsupported("radial collar isolation"));
    }
    if altitude[0].hi >= altitude[1].lo {
        return Err(Unsupported("axial collar isolation"));
    }
    Ok(altitude)
}

fn expand(range: I, radius: f64) -> Option<I> {
    range.add(I { lo: -radius, hi: radius })
}

fn trims_in_domain(face: &Face, cap: &PlanarCap<'_>) -> Option<()> {
    let [[outer], [inner]] = cap.loops else { return None };
    for use_ in [outer, inner] {
        let Curve2::RationalSpline { homogeneous, .. } = &use_.pcurve else { return None };
        for &[u, v, w] in homogeneous {
            for (x, [lo, hi]) in [u, v].into_iter().zip(face.domain) {
                let q = I::point(x).div_pos(I::point(w))?;
                if (q.lo < lo && !(x == 0.0 && lo == 0.0)) || (hi < q.hi && !(x == 0.0 && hi == 0.0)) {
                    return None;
                }
            }
        }
    }
    Some(())
}

struct Plane {
    origin: [I; 3],
    normal: [I; 3],
    vertical: I,
}

impl Plane {
    fn of(cap: &PlanarCap<'_>, upper: bool) -> Option<Self> {
        let cross = |i: usize| {
            let [a, b] = [(i + 1) % 3, (i + 2) % 3];
            det([I::point(cap.u[a]), I::point(cap.u[b])], [I::point(cap.v[a]), I::point(cap.v[b])])
        };
        let mut normal = [cross(0)?, cross(1)?, cross(2)?];
        if normal[2].sign()? != upper {
            normal = normal.map(|x| I { lo: -x.hi, hi: -x.lo });
        }
        let z = normal[2];
        let vertical = if upper { z } else { I { lo: -z.hi, hi: -z.lo } };
        let norm = normal.into_iter().try_fold(I::point(0.0), |s, p| s.add(I::point(p.abs_upper())))?;
        (vertical.div_pos(norm)?.lo > 0.0).then_some(Self { origin: cap.origin.map(I::point), normal, vertical })
    }

    fn value(&self, coords: [I; 3], weight: I) -> Option<I> {
        let mut signed = I::point(0.0);
        for ((x, o), n) in coords.into_iter().zip(self.origin).zip(self.normal) {
            signed = signed.add(n.mul(x.sub(o.mul(weight)?)?)?)?;
        }
        Some(signed)
    }

    fn wall_delta(&self, wall: &Wall<'_>, end: usize) -> Option<f64> {
        let e = if wall.axial_up { end } else { 1 - end };
        let mut delta: f64 = 0.0;
        // On each cell the numerator and the inward slope are quadratic
        // Bernstein polynomials. Checking ALL nine controls covers each
        // span, including both knot ends. The paired XY and weight controls
        // are exact equalities checked by the wall carrier.
        for row in wall.net {
            let [x, y, z, w] = row[e].map(I::point);
            let zz = I::point(row[1 - e][2]);
            // Outward normal. Moving inward must strictly decrease plane
            // value along each ruling, even if its root lies outside the face.
            if self.normal[2].mul(z.sub(zz)?)?.lo <= 0.0 {
                return None;
            }
            let a = self.value([x, y, z], w)?;
            delta = delta.max(I::point(a.abs_upper()).div_pos(self.vertical.mul(w)?)?.hi);
        }
        Some(delta)
    }

    fn seam_delta(&self, edge: &Edge, vertex: u32) -> Option<f64> {
        let Curve::Line { start, end } = *edge.parameters() else { return None };
        if start[..2] != end[..2] {
            return None;
        }
        let tip = edge.vertices.iter().position(|&id| id == vertex)?;
        let start_z = I::point(start[2]);
        let dz = I::point(end[2]).sub(start_z)?;
        let height = |i: usize| start_z.add(dz.mul(I::point(edge.interval[i]))?);
        let z = height(tip)?;
        if self.normal[2].mul(z.sub(height(1 - tip)?)?)?.lo <= 0.0 {
            return None;
        }
        let a = self.value([I::point(start[0]), I::point(start[1]), z], I::point(1.0))?;
        Some(I::point(a.abs_upper()).div_pos(self.vertical)?.hi)
    }

    fn radial_span(&self, gap: I) -> Option<f64> {
        // On the plane, the common polar ray segment has L1 length at
        // most (2 + ||n_xy||_1/|n_z|) times its XY radial gap.
        let slope = I::point(self.normal[0].abs_upper()).add(I::point(self.normal[1].abs_upper()))?.div_pos(self.vertical)?;
        Some(I::point(2.0).add(slope)?.mul(gap)?.hi)
    }
}

struct RadialErrors {
    wall: f64,
    cap: f64,
    physical: f64,
}

fn radial_pair(wall: &Wall<'_>, edge: &Edge, centre: [f64; 2], radius: f64, cap: [[I; 2]; 9]) -> Option<RadialErrors> {
    let Curve::RationalSpline { homogeneous, .. } = edge.parameters() else { return None };
    let physical: &[[f64; 4]; 9] = homogeneous.as_slice().try_into().ok()?;
    let mut wall_proj = [[I::point(0.0); 2]; 9];
    let mut edge_proj = wall_proj;
    let mut wall_weights = [0.0; 9];
    for (i, row) in wall.net.iter().enumerate() {
        let xy = |h: [f64; 4]| {
            let p = |d: usize| I::point(h[d]).sub(I::point(centre[d]).mul(I::point(h[3]))?);
            Some([p(0)?, p(1)?])
        };
        wall_proj[i] = xy(row[0])?;
        edge_proj[i] = xy(physical[i])?;
        wall_weights[i] = row[0][3];
    }
    let edge_weights = physical.each_ref().map(|p| p[3]);
    // `PlanarCap::ring` checked that its active weights equal the attached
    // physical edge weights. All three curves are exactly closed upstream.
    Some(RadialErrors {
        wall: radial_defect(wall_proj, wall_weights, radius)?,
        cap: radial_defect(cap, edge_weights, radius)?,
        physical: radial_defect(edge_proj, edge_weights, radius)?,
    })
}

fn radial_defect(xy: [[I; 2]; 9], weights: [f64; 9], radius: f64) -> Option<f64> {
    let radius = I::point(radius);
    let r2 = radius.mul(radius)?;
    let sign = det(xy[0], xy[1])?.sign()?;
    let mut error: f64 = 0.0;
    for i in [0, 2, 4, 6] {
        let [a, b, c] = [xy[i], xy[i + 1], xy[i + 2]];
        check_turn([a, b, c], sign)?;
        let w = [weights[i], weights[i + 1], weights[i + 2]];
        let floor = I::point(w[0].min(w[1]).min(w[2]));
        if floor.lo <= 0.0 {
            return None;
        }
        let denominator = radius.mul(floor)?.mul(floor)?;
        let p = [a, b, c];
        let d = |j: usize, k: usize| dot(p[j], p[k])?.sub(r2.mul(I::point(w[j]))?.mul(I::point(w[k]))?);
        // Quartic coefficients of P·P − R²W². Division by R W²
        // bounds |r−R| because r is nonnegative. Strict turn and
        // half-plane checks give a single radius at each common angle.
        let middle = d(0, 2)?.add(I::point(2.0).mul(d(1, 1)?)?)?.div_pos(I::point(3.0))?;
        for q in [d(0, 0)?, d(0, 1)?, middle, d(1, 2)?, d(2, 2)?] {
            error = error.max(I::point(q.abs_upper()).div_pos(denominator)?.hi);
        }
    }
    (error < radius.lo).then_some(error)
}
