//! Split Face and Split Body: divide chosen faces of a body along where a tool meets them (a
//! plane, another face's surface, or sketch curves swept along a direction), leaving the solid
//! unchanged, or cut a body in two along the tool. Edges the split line ends on are cut in every
//! face that uses them.
//!
//! A tool is a set of exact surface patches: schema 4 record surfaces, each over a parameter box,
//! unbounded where the tool is (a plane, a face's surface extended). A plane is one patch, so is a
//! face's surface; a sketch curve is one patch per segment swept along the direction (a line a
//! plane strip, an arc swept square to its sketch a cylinder strip, any other segment its exact
//! rational Bézier extruded), an open curve's ends continued by lines past the body. SMLib cuts
//! the faces where the patches meet them ([`solidcraft_smlib::Brep::split_faces`]), its own
//! intersection curves trimmed to each face, and slices a body with one patch
//! ([`solidcraft_smlib::Brep::split_body`]); the history is SMLib's own.
//!
//! Which side of a tool a point is on is its offset along the normal of the nearest patch
//! ([`ToolSide`]): each patch's surface is prepared once (its projection grid kept), never per
//! point. Every patch's normal points to the tool's positive side: a plane's normal, a face's
//! outward side, the left of a sketch curve (inside a closed one, counter-clockwise).

use solidcraft_geom::prelude::*;
use std::f64::consts::TAU;

use solidcore_record::brep::{self, Frame, Surface};
use solidcore_record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::Aabb3;
use solidcraft_geom::brep::eval::{CurveEval, SurfaceEval};
use solidcraft_geom::tess::uv::Starts;

use crate::body::Body;
use crate::history::{EdgeOrigin, FaceOrigin, History};
use crate::{KernelError, Result, guard, record};

/// What splits the faces.
#[derive(Clone, Debug)]
pub enum SplitTool<'a> {
    /// A plane (unbounded).
    Plane(Plane),
    /// The surface of another body's face (`face` in that body's face order), extended. Split
    /// Body by a face of a surface body joined tangentially to others cuts with their smooth
    /// sheet as it is ([`split_body`]).
    Face { body: &'a Body, face: usize },
    /// Sketch curves (chains of segments in `plane`) swept along `along` (none: the plane's
    /// normal); each curve splits on its own, an open one extended past its ends.
    Curves { plane: Plane, curves: Vec<Vec<Seg2>>, along: Option<Vec3> },
}

/// Most segments a sketch tool may hold.
const MAX_SEGMENTS: usize = 4096;

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::Invalid(what.into())
}

fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    KernelError::smlib(format!("SMLib {what}"), e)
}

fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// One piece of a tool: a record surface over `domain` (`±∞` where the tool runs on without
/// end), `flip` when the tool's positive side is against the surface's normal.
#[derive(Clone, Debug)]
struct Patch {
    surface: Surface,
    domain: [[f64; 2]; 2],
    flip: bool,
}

const ALL: [f64; 2] = [f64::NEG_INFINITY, f64::INFINITY];

impl Patch {
    fn frame(origin: Vec3, x: Vec3, y: Vec3) -> Frame {
        Frame { origin: a3(origin), x_axis: a3(x), y_axis: a3(y) }
    }

    /// The patch with every unbounded range closed where it has passed all of `reach`: the
    /// span of the box's corners in that parameter, which the surface is straight along (a
    /// plane's two, a cylinder's or a cone's height).
    fn bounded(&self, reach: &Aabb3) -> Result<Patch> {
        let corners: Vec<Vec3> = (0..8)
            .map(|k| {
                let pick = |bit: usize, lo: f64, hi: f64| if k & bit == 0 { lo } else { hi };
                Vec3::new(pick(1, reach.min.x, reach.max.x), pick(2, reach.min.y, reach.max.y), pick(4, reach.min.z, reach.max.z))
            })
            .collect();
        // The parameters of a corner along the surface's straight directions.
        let params = |c: Vec3| -> Option<[f64; 2]> {
            match &self.surface {
                Surface::Plane { origin, u_axis, v_axis } => {
                    let (du, dv, r) = (v3(*u_axis), v3(*v_axis), c - v3(*origin));
                    let (a, b, d) = (du.dot(du), du.dot(dv), dv.dot(dv));
                    let det = a * d - b * b;
                    (det.abs() > 0.0).then(|| [(d * du.dot(r) - b * dv.dot(r)) / det, (a * dv.dot(r) - b * du.dot(r)) / det])
                }
                Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } => {
                    let z = v3(frame.x_axis).cross(v3(frame.y_axis));
                    Some([0.0, (c - v3(frame.origin)).dot(z)])
                }
                _ => None,
            }
        };
        let mut domain = self.domain;
        for (k, range) in domain.iter_mut().enumerate() {
            if range.iter().all(|x| x.is_finite()) {
                continue;
            }
            let along: Option<Vec<f64>> = corners.iter().map(|c| params(*c).map(|p| p[k])).collect();
            let along = along.ok_or_else(|| invalid("not supported yet: a split tool unbounded on this surface"))?;
            let (lo, hi) = along.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
            let pad = (hi - lo) * 0.05 + 1.0;
            *range = [range[0].max(lo - pad), range[1].min(hi + pad)];
            if !(range[0] < range[1]) {
                // The tool ends before the body: an empty patch, which cuts nothing.
                *range = [range[0], range[0]];
            }
        }
        Ok(Patch { domain, ..self.clone() })
    }
}

/// A box past the body (by its own size), which every unbounded patch is cut to.
fn reach_of(body: &Body) -> Aabb3 {
    let b = body.outline_bounds();
    let pad = Vec3::new(1.0, 1.0, 1.0) * (b.diagonal() + 1.0);
    Aabb3 { min: b.min - pad, max: b.max + pad }
}

/// The tool as patches, one group for each field (a sketch tool: one for each curve).
fn cutters(tool: &SplitTool, reach: &Aabb3) -> Result<Vec<Vec<Patch>>> {
    match tool {
        SplitTool::Plane(p) => {
            let (x, y) = (p.x.normalized(), p.normal().cross(p.x).normalized());
            let (Some(x), Some(y)) = (x, y) else { return Err(invalid("a split plane with no normal")) };
            let surface = Surface::Plane { origin: a3(p.origin), u_axis: a3(x), v_axis: a3(y) };
            Ok(vec![vec![Patch { surface, domain: [ALL, ALL], flip: false }]])
        }
        SplitTool::Face { body, face } => Ok(vec![vec![face_patch(body, *face)?]]),
        SplitTool::Curves { plane, curves, along } => {
            let sweep = sweep_of(plane, *along)?;
            if curves.iter().map(Vec::len).sum::<usize>() > MAX_SEGMENTS {
                return Err(invalid("too many split curves"));
            }
            curves.iter().map(|c| curve_patches(plane, c, sweep, reach)).collect()
        }
    }
}

/// The surface of face `face` of `body`, over its surface's whole parameter box (unbounded
/// where the surface is), facing out of the body.
fn face_patch(body: &Body, face: usize) -> Result<Patch> {
    body.require_brep("a split tool")?;
    let record = body.record();
    let f = record.faces.get(face).ok_or_else(|| invalid(format!("the tool body has no face {face}")))?;
    let forward = body.face_forward(face);
    // The surface's own parameter box, unbounded where it is: of `surface` itself, not of its
    // NURBS form (SMLib's cylinder is held on one, parameterised otherwise).
    let dom = SurfaceEval::new(&f.surface).map_err(|e| invalid(format!("the split tool's surface: {e}")))?.domain();
    let range = |k: usize| dom.range[k].map_or(ALL, |(a, b)| [a, b]);
    Ok(Patch { surface: f.surface.clone(), domain: [range(0), range(1)], flip: !forward })
}

/// The unit sweep direction of a sketch tool, on the sketch normal's side (`None`: along the
/// normal).
fn sweep_of(plane: &Plane, along: Option<Vec3>) -> Result<Vec3> {
    let n = plane.normal().normalized().ok_or_else(|| invalid("a sketch plane with no normal"))?;
    let Some(d) = along else { return Ok(n) };
    let d = d.normalized().filter(|d| d.is_finite()).ok_or_else(|| invalid("the projection direction must be a nonzero vector"))?;
    if d.dot(n).abs() < 1e-6 {
        return Err(invalid("the projection direction runs along the sketch plane"));
    }
    Ok(if d.dot(n) < 0.0 { -d } else { d })
}

/// One sketch curve swept along `sweep`: a patch for each segment, unbounded along the sweep,
/// and an open curve's ends continued along their tangents past `reach`. Each patch's normal
/// points to the curve's left.
fn curve_patches(plane: &Plane, segs: &[Seg2], sweep: Vec3, reach: &Aabb3) -> Result<Vec<Patch>> {
    let (Some(first), Some(last)) = (segs.first(), segs.last()) else { return Err(invalid("an empty split curve")) };
    let ok = |p: Vec2| p.x.is_finite() && p.y.is_finite();
    if !segs.iter().all(|s| ok(s.start()) && ok(s.end())) {
        return Err(invalid("split curves need finite segments"));
    }
    let closed = (first.start() - last.end()).len() <= 1e-9 * (1.0 + first.start().len());
    let far = reach.diagonal() + (plane.origin - (reach.min + reach.max) * 0.5).len();
    let mut out = Vec::new();
    let line = |a: Vec2, b: Vec2, out: &mut Vec<Patch>| -> Result<()> {
        let (wa, wb) = (plane.to_world(a), plane.to_world(b));
        let d = wb - wa;
        let len = d.len();
        let d = d.normalized().ok_or_else(|| invalid("a zero-length split line"))?;
        // u along the sweep, v along the line: the normal sweep × line is the line's left.
        let surface = Surface::Plane { origin: a3(wa), u_axis: a3(sweep), v_axis: a3(d) };
        out.push(Patch { surface, domain: [ALL, [0.0, len]], flip: false });
        Ok(())
    };
    // An open curve runs on along its end tangents: an end line lengthened, else a line added.
    let mut segs = segs.to_vec();
    let (mut lead, mut tail) = (None, None);
    if !closed {
        let t0 = first.start_tangent().normalized().ok_or_else(|| invalid("a split curve with no tangent"))?;
        let t1 = last.end_tangent().normalized().ok_or_else(|| invalid("a split curve with no tangent"))?;
        let (s0, s1) = (first.start(), last.end());
        match segs.first_mut() {
            Some(Seg2::Line { a, .. }) => *a = s0 - t0 * far,
            _ => lead = Some((s0 - t0 * far, s0)),
        }
        match segs.last_mut() {
            Some(Seg2::Line { b, .. }) => *b = s1 + t1 * far,
            _ => tail = Some((s1, s1 + t1 * far)),
        }
    }
    if let Some((a, b)) = lead {
        line(a, b, &mut out)?;
    }
    let square = sweep.cross(plane.normal()).len() <= 1e-12;
    for s in &segs {
        match *s {
            Seg2::Line { a, b } => line(a, b, &mut out)?,
            Seg2::Arc { center, radius, start, sweep: turn } if square && radius.is_finite() && radius > 0.0 && turn.abs() <= TAU => {
                // Angles about the sketch normal from the sketch's x; a counter-clockwise arc has
                // its left inside, against the cylinder's outward normal.
                let n = plane.normal().normalized().ok_or_else(|| invalid("a sketch plane with no normal"))?;
                let surface = Surface::Cylinder { frame: Patch::frame(plane.to_world(center), plane.x, n.cross(plane.x)), radius };
                let (lo, hi) = if turn >= 0.0 { (start, start + turn) } else { (start + turn, start) };
                out.push(Patch { surface, domain: [[lo, hi], ALL], flip: turn > 0.0 });
            }
            ref s => {
                for (pts, w) in beziers(s)? {
                    out.push(extruded(plane, &pts, &w, sweep, reach)?);
                }
            }
        }
    }
    if let Some((a, b)) = tail {
        line(a, b, &mut out)?;
    }
    Ok(out)
}

/// A segment as rational Bézier pieces (control points and weights), exactly: an arc in pieces
/// of a quarter turn at most.
fn beziers(s: &Seg2) -> Result<Vec<(Vec<Vec2>, Vec<f64>)>> {
    Ok(match *s {
        Seg2::Line { a, b } => vec![(vec![a, b], vec![1.0; 2])],
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && sweep.is_finite() && sweep.abs() <= TAU && sweep != 0.0) {
                return Err(invalid("a split arc needs a positive radius and a turn of at most one revolution"));
            }
            let n = (sweep.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
            let h = sweep / (2 * n) as f64;
            let at = |t: f64| center + Vec2::new(t.cos(), t.sin()) * radius;
            (0..n)
                .map(|i| {
                    let t0 = start + 2.0 * h * i as f64;
                    let apex = center + Vec2::new((t0 + h).cos(), (t0 + h).sin()) * (radius / h.cos());
                    (vec![at(t0), apex, at(t0 + 2.0 * h)], vec![1.0, h.cos(), 1.0])
                })
                .collect()
        }
        Seg2::Cubic { p0, p1, p2, p3 } => vec![(vec![p0, p1, p2, p3], vec![1.0; 4])],
        Seg2::Conic { a, apex, b, w } => vec![(vec![a, apex, b], vec![1.0, w, 1.0])],
        Seg2::Bezier { n, p } => {
            let pts = p.get(..=usize::from(n)).ok_or_else(|| invalid("Bézier degree"))?.to_vec();
            let w = vec![1.0; pts.len()];
            vec![(pts, w)]
        }
    })
}

/// A rational Bézier piece in `plane` swept along `sweep` across `reach`, exactly: a spline of
/// degree one along the sweep (u) and the piece's along the curve (v), so its normal is the
/// curve's left.
fn extruded(plane: &Plane, pts: &[Vec2], w: &[f64], sweep: Vec3, reach: &Aabb3) -> Result<Patch> {
    let n = plane.normal().normalized().ok_or_else(|| invalid("a sketch plane with no normal"))?;
    // The sweep heights that take the sketch plane through the whole box.
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..8 {
        let pick = |bit: usize, a: f64, b: f64| if k & bit == 0 { a } else { b };
        let c = Vec3::new(pick(1, reach.min.x, reach.max.x), pick(2, reach.min.y, reach.max.y), pick(4, reach.min.z, reach.max.z));
        let h = (c - plane.origin).dot(n) / sweep.dot(n);
        (lo, hi) = (lo.min(h), hi.max(h));
    }
    let degree = pts.len().saturating_sub(1);
    let knots = |d: usize| std::iter::repeat_n(0.0, d + 1).chain(std::iter::repeat_n(1.0, d + 1)).collect::<Vec<f64>>();
    let homogeneous: Vec<Vec<[f64; 4]>> = [lo, hi]
        .iter()
        .map(|h| {
            pts.iter()
                .zip(w)
                .map(|(p, wt)| {
                    let q = plane.to_world(*p) + sweep * *h;
                    [q.x * wt, q.y * wt, q.z * wt, *wt]
                })
                .collect()
        })
        .collect();
    let surface = Surface::RationalSpline { u_knots: knots(1), v_knots: knots(degree), homogeneous };
    Ok(Patch { surface, domain: [[0.0, 1.0], [0.0, 1.0]], flip: false })
}

/// One patch ready to measure points against: its surface prepared once.
struct Measured {
    eval: SurfaceEval,
    starts: Starts,
    domain: [[f64; 2]; 2],
    sign: f64,
}

impl Measured {
    fn new(p: &Patch) -> Result<Measured> {
        let eval = SurfaceEval::new(&p.surface).map_err(|e| invalid(format!("the split tool's surface: {e}")))?;
        Ok(Measured { eval, starts: Starts::default(), domain: p.domain, sign: if p.flip { -1.0 } else { 1.0 } })
    }

    /// The nearest point of the patch to `p` (its parameters kept in the patch's box, a
    /// periodic one taken round to it), and `p`'s offset along the patch's side there.
    fn near(&self, p: Vec3) -> Option<(f64, f64)> {
        let uv = self.eval.project_with(&self.starts, p, None, f64::INFINITY)?;
        let period = self.eval.domain().period;
        let mut q = [0.0; 2];
        for k in 0..2 {
            let [lo, hi] = self.domain[k];
            let mut x = uv[k];
            if let Some(t) = period[k] {
                x = lo + (x - lo).rem_euclid(t);
                // Past the end of a strip: whichever end is nearer round the turn.
                if x > hi && x - hi > lo + t - x {
                    x -= t;
                }
            }
            q[k] = x.clamp(lo.min(hi), hi.max(lo));
        }
        let (at, su, sv) = self.eval.derivs(q[0], q[1])?;
        let n = su.cross(sv).normalized()?;
        Some(((p - at).len(), (p - at).dot(n) * self.sign))
    }
}

/// Which side of a tool a point is on, the tool's surfaces prepared once for many points.
pub(crate) struct ToolSide(Vec<Measured>);

impl ToolSide {
    /// The side field of `tool` (one field: a sketch tool with one curve), its patches reaching
    /// past `near`.
    pub(crate) fn of(tool: &SplitTool, near: &Body) -> Result<ToolSide> {
        let mut groups = cutters(tool, &reach_of(near))?;
        match (groups.pop(), groups.is_empty()) {
            (Some(g), true) => Ok(ToolSide(g.iter().map(Measured::new).collect::<Result<_>>()?)),
            _ => Err(invalid("one tool at a time")),
        }
    }

    /// The side of `p`: its sign says which, zero on the tool (NaN where it can't be told): the
    /// offset from the nearest patch along its side.
    pub(crate) fn at(&self, p: Vec3) -> f64 {
        self.0.iter().filter_map(|m| m.near(p)).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(f64::NAN, |(_, side)| side)
    }
}

/// How many fields a tool is (a sketch tool: one per curve).
pub(crate) fn field_count(tool: &SplitTool) -> Result<usize> {
    Ok(match tool {
        SplitTool::Curves { curves, .. } => curves.len(),
        _ => 1,
    })
}

/// The regions of a body cut by a tool: for each face (in face order), the region it lies in,
/// and how many there are. Faces are in one region when they meet at an edge the tool does not
/// run along; an edge along the tool (a split line) parts them.
pub(crate) fn regions(split: &Body, tool: &SplitTool) -> Result<(Vec<usize>, usize)> {
    let record = split.record();
    let fields: Vec<ToolSide> = cutters(tool, &reach_of(split))?
        .iter()
        .map(|g| g.iter().map(Measured::new).collect::<Result<Vec<_>>>().map(ToolSide))
        .collect::<Result<_>>()?;
    let tol = (split.size() * 2e-3).max(1e-4);
    let along = |e: &brep::Edge| -> bool {
        let Ok(c) = CurveEval::new(e.parameters()) else { return false };
        let [t0, t1] = e.interval;
        let at: Vec<Vec3> = [0.25, 0.5, 0.75].iter().filter_map(|s| c.point(t0 + (t1 - t0) * s)).collect();
        at.len() == 3 && fields.iter().any(|g| at.iter().all(|p| g.at(*p).abs() <= tol))
    };
    let n = record.faces.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while let Some(&p) = parent.get(i).filter(|p| **p != i) {
            i = p;
        }
        i
    }
    for e in &record.edges {
        if along(e) {
            continue;
        }
        let faces: Vec<usize> = e.uses.iter().map(|u| u.face as usize).collect();
        for pair in faces.windows(2) {
            let (a, b) = (root(&mut parent, pair[0]), root(&mut parent, pair[1]));
            if let Some(slot) = parent.get_mut(a.max(b)) {
                *slot = a.min(b);
            }
        }
    }
    let mut ids = std::collections::BTreeMap::new();
    let region: Vec<usize> = (0..n)
        .map(|i| {
            let r = root(&mut parent, i);
            let next = ids.len();
            *ids.entry(r).or_insert(next)
        })
        .collect();
    Ok((region, ids.len()))
}

/// SMLib's surfaces of the tool's patches, in the tool's order, each reaching past `reach`.
fn smlib_tools(groups: &[Vec<Patch>], reach: &Aabb3) -> Result<Vec<solidcraft_smlib::ssi::Surface>> {
    let mut out = Vec::new();
    for p in groups.iter().flatten() {
        let b = p.bounded(reach)?;
        if b.domain.iter().any(|r| !(r[0] < r[1])) {
            continue;
        }
        out.push(solidcraft_smlib::ssi::Surface::from_record(&b.surface, b.domain).map_err(|e| failed("split tool", e))?);
    }
    Ok(out)
}

/// A result checked by SMLib and brought back with its history over `[body]`.
fn brought_back(name: &str, body: &Body, ob: &solidcraft_smlib::history::Order, r: &solidcraft_smlib::Brep) -> Result<(Body, History)> {
    let check = r.check(solidcraft_smlib::CheckLevel::All).map_err(|e| failed(name, e))?;
    if !check.is_valid() {
        return Err(failed(name, format!("SMLib's check refuses the result: {check}")));
    }
    let (out, or) = crate::native::body_from_smlib_ordered(r)?;
    let or = or.ok_or_else(|| failed(name, "the result's record is numbered unlike SMLib's body"))?;
    let h = r.history().map_err(|e| failed(name, e))?.history(std::slice::from_ref(ob), &or).map_err(|e| failed(name, e))?;
    let out = out.with_color(body.color()).with_split_lines(body.split_lines().cloned());
    Ok((out, h))
}

/// `body` in SMLib, tagged as operand 0, with its record's order.
fn tagged(name: &str, body: &Body) -> Result<(solidcraft_smlib::Brep, solidcraft_smlib::history::Order)> {
    let (sb, ob) = crate::native::smlib_body_ordered(body)?;
    let ob = ob.ok_or_else(|| failed(name, "SMLib numbers the body's faces unlike its record"))?;
    Ok((sb.tagged(0).map_err(|e| failed(name, e))?, ob))
}

/// Split the given faces (indices in `body`'s face order) where the tool meets them. The solid
/// is unchanged. A listed face the tool misses is an error naming it. The result's history is
/// over `[body]`: each piece of a split face is Split from it, every other face Kept.
pub fn split_faces(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<Body> {
    split_faces_with_map(body, faces, tool).map(|(b, _)| b)
}

/// Like [`split_faces`], with the body face each face of the result came from (in face order).
pub fn split_faces_with_map(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>)> {
    let _span = solidcraft_profile::span("kernel", "split_faces_with_map");
    let (b, map, made) = split(body, faces, tool)?;
    if let Some((missed, _)) = faces.iter().zip(&made).find(|(_, m)| **m == 0) {
        return Err(invalid(format!("the tool does not cross face {missed}")));
    }
    Ok((b, map))
}

/// Split where the tool meets the listed faces (missing some is fine; missing all is an error),
/// with the body face each face of the result came from.
pub(crate) fn split_any(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>)> {
    split(body, faces, tool).map(|(b, map, _)| (b, map))
}

/// The split, the body face each result face came from, and for each listed face how many faces
/// it became besides itself.
fn split(body: &Body, faces: &[usize], tool: &SplitTool) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    const NAME: &str = "split face";
    body.require_brep(NAME)?;
    let total = body.face_count();
    if faces.is_empty() || faces.iter().any(|f| *f >= total) {
        return Err(invalid("no such face"));
    }
    if faces.iter().enumerate().any(|(i, f)| faces.get(..i).is_some_and(|before| before.contains(f))) {
        return Err(invalid("a face is listed twice"));
    }
    let reach = reach_of(body);
    let tools = smlib_tools(&cutters(tool, &reach)?, &reach)?;
    let missed = || invalid("the tool does not cross the selected faces");
    if tools.is_empty() {
        return Err(missed());
    }
    guard(NAME, || {
        let (sb, ob) = tagged(NAME, body)?;
        let at: Vec<usize> = faces
            .iter()
            .map(|f| if ob.faces.is_empty() { Some(*f) } else { ob.faces.iter().position(|c| c == f) })
            .collect::<Option<_>>()
            .ok_or_else(|| failed(NAME, "a listed face is not in SMLib's body"))?;
        let refs: Vec<&solidcraft_smlib::ssi::Surface> = tools.iter().collect();
        let (r, made) = sb.split_faces(&at, &refs).map_err(|e| failed(NAME, e))?.ok_or_else(missed)?;
        let (out, h) = brought_back(NAME, body, &ob, &r)?;
        let map = h
            .faces
            .iter()
            .map(|f| f.origins.iter().find_map(|o| if let FaceOrigin::Face { face, .. } = o { Some(*face) } else { None }))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| failed(NAME, "a face of the result comes from no face of the body"))?;
        // The new edges, remembered so that export keeps the pieces apart.
        let mut lines: Vec<Vec<Vec3>> = body.split_lines().map(|l| l.to_vec()).unwrap_or_default();
        lines.extend(new_lines(&out, &h)?);
        let mut out = out.with_split_lines(Some(std::sync::Arc::new(lines))).with_checked_history(Some(h), &record::counts(&[body]));
        // An authored boundary: later rebuilds keep it.
        out.regularization_protected = true;
        Ok((out, map, made))
    })
}

/// The edges of `split` that no edge of the body was before (its split lines), as polylines
/// through their exact points.
fn new_lines(split: &Body, h: &History) -> Result<Vec<Vec<Vec3>>> {
    let record = split.record();
    let mut out = Vec::new();
    for (e, prov) in record.edges.iter().zip(&h.edges) {
        if prov.origins.iter().any(|o| matches!(o, EdgeOrigin::Edge { .. })) {
            continue;
        }
        let c = CurveEval::new(e.parameters()).map_err(|err| failed("split face", err))?;
        let n = if matches!(e.curve, brep::Curve::Line { .. }) { 1 } else { 64 };
        let [t0, t1] = e.interval;
        let pts: Option<Vec<Vec3>> = (0..=n).map(|k| c.point(t0 + (t1 - t0) * k as f64 / n as f64)).collect();
        if let Some(pts) = pts.filter(|p| p.iter().all(|q| q.is_finite())) {
            out.push(pts);
        }
    }
    Ok(out)
}

/// Split a body into the parts on either side of a tool: a plane, another face's surface
/// (extended; a face of a surface body joined tangentially to others: their smooth sheet as it
/// is, which must cross the body), or one sketch line swept along its direction. Every part is closed with the piece
/// of the tool's surface inside the body; parts on the tool's back come first, each side's in
/// face order. A body the tool misses comes back whole. Each part's history is over `[body]`:
/// its faces the body's (or pieces of them), the section new.
pub fn split_body(body: &Body, tool: &SplitTool) -> Result<Vec<Body>> {
    let _span = solidcraft_profile::span("kernel", "split_body");
    body.require_brep(SPLIT_BODY)?;
    if let SplitTool::Face { body: sheet, face } = tool {
        let faces = smooth_sheet(sheet, *face)?;
        if faces.len() > 1 {
            return split_by_sheet(body, sheet, *face, &faces);
        }
    }
    let reach = reach_of(body);
    let groups = cutters(tool, &reach)?;
    let [group] = groups.as_slice() else { return Err(invalid("a body is split by a plane or a face")) };
    let [patch] = group.as_slice() else { return Err(invalid("a body is split by a plane, a face or one sketch line")) };
    let Some(surface) = smlib_tools(std::slice::from_ref(group), &reach)?.pop() else {
        return Ok(vec![crate::boolean_record::operand(body, 0, &record::counts(&[body]))]);
    };
    sliced(body, patch.flip, |sb| sb.split_body(&surface))
}

/// `tool`, a prism through the surface of `face` of `target` (run on past it), cut at that
/// surface (extended), keeping the pieces that start at `start`: the planar faces square to
/// `plane`'s normal at that height along it. Whether the start lies in air or inside the
/// target's material does not matter, and a piece never passes the face.
///
/// The decision is the exact on-face test, made on the split itself: `Some(pieces)` when the
/// profile's section lies wholly on the face (no kept piece has its own end cap at `far`, the
/// section is not empty, and every edge of it lies on the face's surface and inside its trim,
/// [`section_lies_on_face`]); those pieces are the result (empty: no piece starts at `start`).
/// `None` when it does not, and the caller builds the body trim instead. It is not a failed
/// attempt: one split is built, once, and answers both.
///
/// The two heights are told apart by a tolerance of the body's own, never more than a quarter of
/// the distance between them.
///
/// Adapted from SolidCraft `6d37495a1b` (public upstream #16717): its `solidcore_ops::cap`
/// sequence is not available at this kernel pin (the `solidcore-ops` crate postdates it), so the
/// same decision runs on this kernel's records and the exact face classification of its SMLib
/// body.
pub fn face_split_if_on_face(tool: &Body, target: &Body, face: usize, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let n = plane.normal();
    let mut out = Vec::new();
    // LOCAL compatibility measure, not an upstream branch: upstream `6d37495a1b` always calls
    // the splitter (`split_body(...)?`) and has no sphere case. At this pin SMLib refuses a full,
    // untrimmed sphere body's one closed face (no boundary edge to extend past), and Extrude To
    // a sphere must keep its archived old-trim result. Identify it from record topology, never
    // by surface kind alone or an error status: a cap or a sphere cut by another feature has
    // more faces or boundary loops and takes the splitter. Every other split error propagates.
    if is_closed_whole_sphere_face(target.record(), face) {
        // Decided from the record alone, this miss still must not outrun a stop: the caller's
        // legacy trim would otherwise take it for a geometric answer.
        if crate::stopped() {
            return Err(cancelled("split face"));
        }
        return Ok(None);
    }
    let parts = split_body(tool, &SplitTool::Face { body: target, face })?;
    for part in parts {
        let own = part.record().tolerance;
        let cut = PrismCut {
            origin: a3(plane.origin),
            normal: a3(n),
            start,
            far,
            cap_tolerance: own.min(0.25 * (far - start).abs()),
            section_tolerance: own.max(target.record().tolerance),
        };
        let planar: Vec<PlanarFace> =
            (0..part.face_count()).filter_map(|i| part.planar_face(i)).map(|p| PlanarFace { origin: a3(p.origin), normal: a3(p.normal()) }).collect();
        let secs = section_edges(&part);
        match prism_part(target, face, &part, &planar, &secs, &cut)? {
            PrismPart::Dropped => {}
            PrismPart::ReachesPast => return Ok(None),
            PrismPart::Kept => out.push(part),
        }
    }
    Ok(Some(out))
}

/// Whether `body` has a planar face square to `plane`'s normal at `height` along it (a prism's
/// cap there), by the body's own tolerance never over a quarter of `span`.
pub fn has_cap_at(body: &Body, plane: &Plane, height: f64, span: f64) -> bool {
    let tol = body.record().tolerance.min(0.25 * span.abs());
    let n = a3(plane.normal());
    (0..body.face_count())
        .filter_map(|i| body.planar_face(i))
        .any(|p| is_square_plane_at(a3(p.origin), a3(p.normal()), a3(plane.origin), n, height, tol))
}

/// A planar face of a part: a point on it and its unit normal.
struct PlanarFace {
    origin: [f64; 3],
    normal: [f64; 3],
}

/// The prism a part was cut from and where it was cut.
struct PrismCut {
    origin: [f64; 3],
    normal: [f64; 3],
    start: f64,
    far: f64,
    cap_tolerance: f64,
    section_tolerance: f64,
}

/// What becomes of one part of a prism cut at a face.
enum PrismPart {
    Dropped,
    ReachesPast,
    Kept,
}

/// How far from parallel two unit normals may be for their planes to be square to each other:
/// the length of their cross product.
const SQUARE_TO: f64 = 1.0e-9;

/// Whether the plane through `face_origin` with `face_normal` is square to `normal` and lies at
/// `height` along `normal` from `origin`, within `tol` (upstream
/// `solidcore::geom::plane_height::is_square_plane_at`, on records' numbers).
fn is_square_plane_at(face_origin: [f64; 3], face_normal: [f64; 3], origin: [f64; 3], normal: [f64; 3], height: f64, tol: f64) -> bool {
    let (fo, fnrm, o, n) = (v3(face_origin), v3(face_normal), v3(origin), v3(normal));
    fnrm.cross(n).len() < SQUARE_TO && ((fo - o).dot(n) - height).abs() <= tol
}

/// What becomes of `part`, one piece of the prism `cut` cut at face `face` of `target`:
/// [`PrismPart::Dropped`] unless one of its planar faces is the start cap; else
/// [`PrismPart::ReachesPast`] when one is the far cap, or when an edge of its `section` is not on
/// the target's face, or when the section is empty; else [`PrismPart::Kept`].
fn prism_part(target: &Body, face: usize, part: &Body, planar: &[PlanarFace], section: &[usize], cut: &PrismCut) -> Result<PrismPart> {
    let cap_at = |height: f64| planar.iter().any(|p| is_square_plane_at(p.origin, p.normal, cut.origin, cut.normal, height, cut.cap_tolerance));
    Ok(if !cap_at(cut.start) {
        PrismPart::Dropped
    } else if cap_at(cut.far) || section.is_empty() || !section_lies_on_face(target, face, part, section, cut.section_tolerance)? {
        PrismPart::ReachesPast
    } else {
        PrismPart::Kept
    })
}

/// Whether every one of `edges` (record edges of `part`) has its exact native curve on face
/// `face` of `target` within `tolerance`: each native curve cloned in record order and classified
/// over its whole interval against the target's native face, by the kernel's exact
/// `curve_lies_on_face` (surface coincidence including tangency, then every subinterval against
/// the face's trim). No edges vacuously lie on any face. The record-to-native mapping is checked
/// by [`crate::native::smlib_record_ordered`] (a record numbered unlike its SMLib body is an
/// error); a missing curve/interval, an unsupported classification or any error is an error,
/// never a certification.
fn section_lies_on_face(target: &Body, face: usize, part: &Body, edges: &[usize], tolerance: f64) -> Result<bool> {
    if crate::stopped() {
        return Err(cancelled("split prism"));
    }
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(invalid("the section tolerance is not positive"));
    }
    if edges.is_empty() {
        return Err(invalid("an empty section is not an on-face certification"));
    }
    let (target_native, target_order) = crate::native::smlib_record_ordered(target.record())?;
    let target_order = target_order.ok_or_else(|| invalid("the target's record is numbered unlike its SMLib body"))?;
    let (part_native, part_order) = crate::native::smlib_record_ordered(part.record())?;
    let part_order = part_order.ok_or_else(|| invalid("a piece's record is numbered unlike its SMLib body"))?;
    let native_face = native_index(&target_order.faces, face, "face")?;
    let native_edges: Vec<usize> = edges.iter().map(|&e| native_index(&part_order.edges, e, "edge")).collect::<Result<_>>()?;
    let on = target_native.edges_on_face(&part_native, native_face, &native_edges, tolerance).map_err(|e| KernelError::smlib("split prism", e))?;
    // The query borrows a body and so runs without a token: the check after it is what observes
    // a stop that came in meanwhile. A query error, an internal one above all, was returned
    // above as it is and is never turned into a cancellation.
    if crate::stopped() {
        return Err(cancelled("split prism"));
    }
    Ok(on)
}

/// The canonical cancellation refusal for a face query on the certified route, whose kernel
/// call borrows a body and so runs without a token (`smlib` `with_body`): the boundary check
/// before and after the query is what observes a stop.
fn cancelled(what: &str) -> KernelError {
    KernelError::Failed(format!("{what}: cancelled"))
}

/// Certify that `p` lies on trimmed face `face` of `body` within `tolerance`, using the checked
/// record-to-native face numbering (`smlib_record_ordered`) and the exact point-in-face test.
pub fn point_on_face(body: &Body, face: usize, p: Vec3, tolerance: f64) -> Result<bool> {
    if crate::stopped() {
        return Err(cancelled("point on face"));
    }
    let (native, order) = crate::native::smlib_record_ordered(body.record())?;
    let order = order.ok_or_else(|| invalid("the body's record is numbered unlike its SMLib body"))?;
    let nf = native_index(&order.faces, face, "face")?;
    let on = native.point_on_face(nf, a3(p), tolerance).map_err(|e| KernelError::smlib("point on face", e))?;
    if crate::stopped() {
        return Err(cancelled("point on face"));
    }
    Ok(on)
}

/// Exact crossings of the whole line through `through` along `direction` with trimmed record
/// face `face`: `(parameter, point)` ordered along the line. The record-to-native face mapping
/// is checked by `smlib_record_ordered`.
pub fn face_line_hits(body: &Body, face: usize, through: Vec3, direction: Vec3) -> Result<Vec<(f64, Vec3)>> {
    if crate::stopped() {
        return Err(cancelled("face line hits"));
    }
    let (native, order) = crate::native::smlib_record_ordered(body.record())?;
    let order = order.ok_or_else(|| invalid("the body's record is numbered unlike its SMLib body"))?;
    let nf = native_index(&order.faces, face, "face")?;
    let hits = native
        .face_line_hits(nf, a3(through), a3(direction))
        .map(|hits| hits.into_iter().map(|(t, p)| (t, v3(p))).collect())
        .map_err(|e| KernelError::smlib("face line hits", e))?;
    if crate::stopped() {
        return Err(cancelled("face line hits"));
    }
    Ok(hits)
}

/// The conservative exact height span of trimmed face `face` along `plane`'s normal, from its
/// origin: the exact face bounding box projected on the direction.
pub fn face_height_bounds(body: &Body, face: usize, plane: &Plane) -> Result<(f64, f64)> {
    if crate::stopped() {
        return Err(cancelled("face bounds"));
    }
    let (native, order) = crate::native::smlib_record_ordered(body.record())?;
    let order = order.ok_or_else(|| invalid("the body's record is numbered unlike its SMLib body"))?;
    let nf = native_index(&order.faces, face, "face")?;
    let (min, max) = native.face_bounds(nf).map_err(|e| KernelError::smlib("face bounds", e))?;
    let (origin, n) = (plane.origin, plane.normal());
    let mut span = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..8 {
        let pick = |bit: usize, lo: f64, hi: f64| if k & bit == 0 { lo } else { hi };
        let c = Vec3::new(pick(1, min[0], max[0]), pick(2, min[1], max[1]), pick(4, min[2], max[2]));
        let h = (c - origin).dot(n);
        span = (span.0.min(h), span.1.max(h));
    }
    if crate::stopped() {
        return Err(cancelled("face bounds"));
    }
    Ok(span)
}

/// The conservative exact height span of the whole body `body` along `plane`'s normal, from its
/// origin: every trimmed face's exact bounding box projected on the direction, combined. This is
/// what the legacy whole-body fallback must also reach past.
pub fn body_height_bounds(body: &Body, plane: &Plane) -> Result<(f64, f64)> {
    if crate::stopped() {
        return Err(cancelled("body bounds"));
    }
    let mut span = (f64::INFINITY, f64::NEG_INFINITY);
    for fi in 0..body.face_count() {
        let (lo, hi) = face_height_bounds(body, fi, plane)?;
        span = (span.0.min(lo), span.1.max(hi));
    }
    if !(span.0.is_finite() && span.1.is_finite()) {
        return Err(invalid("a body with no faces has no height bound"));
    }
    if crate::stopped() {
        return Err(cancelled("body bounds"));
    }
    Ok(span)
}

/// Whether face `face` is a full sphere body's single untrimmed spherical face: one face in the
/// body, a sphere surface, one loop, and that loop is the seam edge used twice in opposite
/// directions. A spherical cap or a sphere split by another feature fails at least one of these.
fn is_closed_whole_sphere_face(record: &brep::Brep, face: usize) -> bool {
    if record.faces.len() != 1 {
        return false;
    }
    let Some(f) = record.faces.get(face) else { return false };
    if !matches!(f.surface, brep::Surface::Sphere { .. }) || f.loops.len() != 1 {
        return false;
    }
    let brep::Loop::Edges { edges } = &f.loops[0] else { return false };
    edges.len() == 2 && edges[0].edge == edges[1].edge && edges[0].forward != edges[1].forward
}

/// The SMLib index of record entity `record` in `order` (empty: the record and SMLib orders are
/// the same, as [`crate::native::smlib_record_ordered`] verifies).
fn native_index(order: &[usize], record: usize, what: &str) -> Result<usize> {
    if order.is_empty() {
        return Ok(record);
    }
    order.iter().position(|&r| r == record).ok_or_else(|| invalid(format!("the {what} {record} is not in the SMLib body's numbering")))
}

/// The record edges of the section a split made (the faces with no origin in the body it
/// split).
fn section_edges(part: &Body) -> Vec<usize> {
    let Some(history) = part.history() else { return Vec::new() };
    let record = part.record();
    let mut edges = std::collections::BTreeSet::new();
    for (face, prov) in history.faces.iter().enumerate() {
        if !prov.origins.is_empty() {
            continue;
        }
        for l in record.faces.get(face).map(|f| f.loops.as_slice()).unwrap_or_default() {
            if let brep::Loop::Edges { edges: used } = l {
                edges.extend(used.iter().map(|e| e.edge as usize));
            }
        }
    }
    edges.into_iter().collect()
}

const SPLIT_BODY: &str = "split body";

/// `body` cut in two by `cut` (SMLib's slice of its tagged copy, giving the parts behind and in
/// front of the tool's surface), the parts in the tool's order of sides (`flip`: the tool's side
/// is its surface's back), each solid of a part its own body. The body whole where the tool
/// cuts nothing.
fn sliced(
    body: &Body,
    flip: bool,
    cut: impl FnOnce(&solidcraft_smlib::Brep) -> solidcraft_smlib::Result<Option<(solidcraft_smlib::Brep, solidcraft_smlib::Brep)>>,
) -> Result<Vec<Body>> {
    let counts = record::counts(&[body]);
    let whole = || crate::boolean_record::operand(body, 0, &counts);
    guard(SPLIT_BODY, || {
        let (sb, ob) = tagged(SPLIT_BODY, body)?;
        let Some((back, front)) = cut(&sb).map_err(|e| failed(SPLIT_BODY, e))? else { return Ok(vec![whole()]) };
        // SMLib's sides are the surface's; the tool's are the face's.
        let sides = if flip { [front, back] } else { [back, front] };
        let (mut parts, mut cut) = (Vec::new(), false);
        for side in &sides {
            let (part, h) = brought_back(SPLIT_BODY, body, &ob, side)?;
            // The section comes from no face of the body.
            cut |= h.faces.iter().any(|f| f.origins.is_empty());
            let part = part.with_checked_history(Some(h), &counts);
            let lumps = part.lumps()?;
            if lumps.len() < 2 {
                parts.push(part);
                continue;
            }
            for lump in lumps {
                let h = crate::boolean_record::through(&lump, 0, part.history());
                parts.push(lump.with_checked_history(h, &counts));
            }
        }
        Ok(if cut { parts } else { vec![whole()] })
    })
}

/// The faces of the surface body `sheet` joined to its face `face` tangentially, through edges
/// along which the faces' normals agree all along ([`crate::tangent_edge`], within the one angle
/// for smooth, [`crate::smooth_edges::ANGLE`]), and through those faces' tangent neighbours in
/// turn: the smooth surface the face is part of, in face order. Only `face` for a closed body
/// (a solid's face splits with its own surface extended).
fn smooth_sheet(sheet: &Body, face: usize) -> Result<Vec<usize>> {
    sheet.require_brep("a split tool")?;
    let r = sheet.record();
    if r.faces.get(face).is_none() {
        return Err(invalid(format!("the tool body has no face {face}")));
    }
    if !r.edges.iter().any(|e| e.uses.len() == 1) {
        return Ok(vec![face]);
    }
    let sides = crate::surfaces::face_sides(r);
    let sign = |f: usize| sides.get(f).map(|forward| if *forward { 1.0 } else { -1.0 });
    let mut joined = std::collections::BTreeSet::from([face]);
    let mut todo = vec![face];
    while let Some(f) = todo.pop() {
        let Some(this) = r.faces.get(f) else { continue };
        for l in &this.loops {
            let brep::Loop::Edges { edges } = l else { continue };
            for u in edges {
                let e = u.edge as usize;
                let Some([a, b]) = r.edges.get(e).map(|edge| edge.uses.as_slice()) else { continue };
                let g = if a.face as usize == f { b.face } else { a.face } as usize;
                if g == f || joined.contains(&g) {
                    continue;
                }
                if crate::tangent_edge::tangent_all_along(r, sign, e, crate::smooth_edges::ANGLE)? {
                    joined.insert(g);
                    todo.push(g);
                }
            }
        }
    }
    Ok(joined.into_iter().collect())
}

/// `body` cut in two by the faces `faces` of the surface body `sheet` as they are (a smooth sheet
/// of several faces, bounded where they end), its sides those of `sheet`'s face `face`: SMLib's
/// slice by the sheet ([`solidcraft_smlib::Brep::split_body_by_sheet`]). A sheet that does not
/// cross the body cuts nothing.
fn split_by_sheet(body: &Body, sheet: &Body, face: usize, faces: &[usize]) -> Result<Vec<Body>> {
    let picked: Vec<(usize, bool)> = faces.iter().map(|f| (*f, false)).collect();
    let c = crate::surfaces::Parts::of(sheet.record(), &picked)?.canonical()?;
    let at = c.faces.iter().position(|p| faces.get(*p) == Some(&face)).ok_or_else(|| failed(SPLIT_BODY, "the tool face is not in its sheet"))?;
    let (tool, order) = crate::native::smlib_record_ordered(&c.brep)?;
    let order = order.ok_or_else(|| failed(SPLIT_BODY, "SMLib numbers the tool sheet's faces unlike its record"))?;
    // SMLib's face `i` is the record's `order.faces[i]` (the same where none is given).
    let k = if order.faces.is_empty() { Some(at) } else { order.faces.iter().position(|f| *f == at) };
    let k = k.ok_or_else(|| failed(SPLIT_BODY, "the tool face has no SMLib face"))?;
    sliced(body, !sheet.face_forward(face), |sb| sb.split_body_by_sheet(&tool, k))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{box_solid, cylinder, extrude, extrude_tapered, measure};
    use solidcore_record::{Loop2, Region2};

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    fn top(b: &Body, z: f64) -> usize {
        b.faces(0.01).unwrap().iter().position(|f| (f.centroid.z - z).abs() < 1e-6 && f.plane_normal.is_some()).unwrap()
    }

    #[test]
    fn plane_splits_a_box_top() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let m0 = measure(&b).unwrap();
        let pl = Plane::new(Vec3::new(4.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let s = split_faces(&b, &[top(&b, 30.0)], &SplitTool::Plane(pl)).unwrap();
        assert_eq!(s.face_count(), 7);
        let m = measure(&s).unwrap();
        assert!(rel(m.volume, m0.volume) < 1e-9 && rel(m.area, m0.area) < 1e-9);
        let mut tops: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| (f.centroid.z - 30.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        assert!((tops[0] - 80.0).abs() < 1e-6 && (tops[1] - 120.0).abs() < 1e-6, "{tops:?}");
        // The side faces the line ends on gained a vertex but kept their area.
        assert!(s.faces(0.01).unwrap().iter().all(|f| f.area > 0.0));
        // Later features work on the split body: a hole through the split top.
        let pin = cylinder(Vec3::new(5.0, 10.0, -1.0), Vec3::Z, 2.0, 40.0).unwrap();
        let holed = crate::boolean(&s, &pin, crate::BoolOp::Cut).unwrap().unwrap();
        let v = measure(&holed).unwrap().volume;
        assert!(rel(v, 6000.0 - std::f64::consts::PI * 4.0 * 30.0) < 1e-3, "{v}");
    }

    /// Faces after a STEP round trip.
    fn round_trip_faces(b: &Body) -> usize {
        let ex = crate::ExportBody { name: "B".into(), body: b, color: None };
        let text = crate::step_export_bodies(&[ex], &crate::StepHeader::default()).unwrap();
        let imp = crate::step_import(&text).unwrap();
        imp.bodies.iter().map(|x| x.body.face_count()).sum()
    }

    #[test]
    fn export_keeps_faces_split_on_purpose() {
        // A box top split by a plane, and a cylinder's side split by a plane across its axis.
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pl = Plane::new(Vec3::new(4.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let s = split_faces(&b, &[top(&b, 30.0)], &SplitTool::Plane(pl)).unwrap();
        assert_eq!(s.face_count(), 7);
        assert_eq!(round_trip_faces(&s), 7);
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let side = c.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let mid = Plane::new(Vec3::new(0.0, 0.0, 5.0), Vec3::X, Vec3::Y).unwrap();
        let cs = split_faces(&c, &[side], &SplitTool::Plane(mid)).unwrap();
        let n = cs.face_count();
        assert!(n > c.face_count());
        // The pieces stay apart; the cylinder's incidental seam pieces still join as before.
        assert_eq!(round_trip_faces(&cs), round_trip_faces(&c) + 1);
        // Without the record (no operation drops it: only Split Face's own removal, which
        // rebuilds without the split) the pieces are incidental: the file has what the body
        // has, and the next operation joins them as it joins any pieces on one surface (SMLib's
        // booleans at their end, the local modifiers through the heal).
        let unrecorded = s.clone().with_split_lines(None);
        assert_eq!(round_trip_faces(&unrecorded), unrecorded.face_count());
        let joined = crate::boolean_record::healed(&unrecorded).unwrap();
        assert_eq!((joined.face_count(), round_trip_faces(&joined)), (6, 6));
        // A split after a split keeps both lines.
        let pl2 = Plane::new(Vec3::new(0.0, 12.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let tops: Vec<usize> =
            s.faces(0.01).unwrap().iter().enumerate().filter(|(_, f)| (f.centroid.z - 30.0).abs() < 1e-6).map(|(i, _)| i).collect();
        let s2 = split_faces(&s, &tops, &SplitTool::Plane(pl2)).unwrap();
        assert_eq!(s2.face_count(), 9);
        assert_eq!(round_trip_faces(&s2), 9);
    }

    #[test]
    fn sketch_curve_splits_a_cylinder_side_and_a_circle_splits_a_top() {
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let m0 = measure(&c).unwrap();
        let side = c.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        // A horizontal line seen from the front (XZ sketch) at z = 5, swept along y.
        let xz = Plane { y: Vec3::Z, ..Plane::XZ };
        let tool = SplitTool::Curves { plane: xz, curves: vec![vec![Seg2::Line { a: Vec2::new(-20.0, 5.0), b: Vec2::new(20.0, 5.0) }]], along: None };
        let s = split_faces(&c, &[side], &tool).unwrap();
        let m = measure(&s).unwrap();
        // (Measured on meshes: curved faces agree to about 1e-4.)
        assert!(rel(m.volume, m0.volume) < 2e-4 && rel(m.area, m0.area) < 2e-4, "{} {} {} {}", m.volume, m0.volume, m.area, m0.area);
        // The side (one face round the whole turn) splits at z = 5: a quarter and three quarters
        // of its area.
        let mut sides: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| f.plane_normal.is_none()).map(|f| f.area).collect();
        sides.sort_by(f64::total_cmp);
        let whole = std::f64::consts::TAU * 10.0 * 20.0;
        assert_eq!(sides.len(), 2);
        assert!(rel(sides[0], whole / 4.0) < 1e-3 && rel(sides[1], whole * 0.75) < 1e-3, "{sides:?}");
        assert!(s.face_count() > c.face_count());
        // A smaller cylinder's side splits the top in a ring and a disc.
        let pin = cylinder(Vec3::ZERO, Vec3::Z, 4.0, 40.0).unwrap();
        let pin_side = pin.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let s = split_faces(&c, &[top(&c, 20.0)], &SplitTool::Face { body: &pin, face: pin_side }).unwrap();
        let m = measure(&s).unwrap();
        assert!(rel(m.volume, m0.volume) < 2e-4 && rel(m.area, m0.area) < 2e-4, "{} {}", m.area, m0.area);
        let mut tops: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| (f.centroid.z - 20.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        let pi = std::f64::consts::PI;
        // (Face areas come from meshes: within their sag, which depends on where seams lie.)
        assert!(rel(tops[0], pi * 16.0) < 2e-3 && rel(tops[1], pi * 84.0) < 2e-3, "{tops:?}");
    }

    /// A plane through a hole in a plate's top: the top splits in two, each piece holding
    /// half of the hole's rim.
    #[test]
    fn plane_through_a_hole_splits_the_face() {
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
        let b = crate::boolean(&plate, &pin, crate::BoolOp::Cut).unwrap().unwrap();
        let m0 = measure(&b).unwrap();
        let pl = Plane::new(Vec3::new(20.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let s = split_faces(&b, &[top(&b, 10.0)], &SplitTool::Plane(pl)).unwrap();
        let m = measure(&s).unwrap();
        assert!(rel(m.volume, m0.volume) < 1e-4 && rel(m.area, m0.area) < 1e-4);
        let tops: Vec<f64> = s.faces(0.01).unwrap().iter().filter(|f| (f.centroid.z - 10.0).abs() < 1e-6).map(|f| f.area).collect();
        let half = (1200.0 - std::f64::consts::PI * 25.0) / 2.0;
        assert_eq!(tops.len(), 2, "{tops:?}");
        assert!(tops.iter().all(|a| rel(*a, half) < 1e-3), "{tops:?}");
    }

    /// Cubic spans of a spline, each with its x control points evenly spaced (so x runs linearly
    /// along it and y is a cubic in x), meeting tangent, extruded from z = -5 to 15.
    fn spans(ys: &[[f64; 4]]) -> Body {
        let chain = ys
            .iter()
            .enumerate()
            .map(|(i, y)| {
                let x0 = -3.0 + 6.0 * i as f64;
                let p = |k: usize| Vec2::new(x0 + 2.0 * k as f64, y[k]);
                Seg2::Cubic { p0: p(0), p1: p(1), p2: p(2), p3: p(3) }
            })
            .collect();
        crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 15.0).unwrap()
    }

    /// The face of `b` farthest to -x (by its centroid).
    fn leftmost(b: &Body) -> usize {
        let faces = b.faces(0.01).unwrap();
        (0..faces.len()).min_by(|i, j| faces[*i].centroid.x.total_cmp(&faces[*j].centroid.x)).unwrap()
    }

    /// Split Body by a face of a smooth sheet cuts with the whole sheet (#3830): three spans
    /// meeting tangent cross the cube 0…10, the face of the first alone does not. The part
    /// under the spline is 10 ∫ y dx over x 0…10 (y a cubic in x on each span: Gauss–Legendre at
    /// three points is exact). Two spans that end inside the cube cut nothing.
    #[test]
    fn a_face_of_a_smooth_sheet_splits_with_the_whole_sheet() {
        let ys = [[5.0, 5.0, 4.0, 4.0], [4.0, 4.0, 6.0, 6.0], [6.0, 6.0, 5.0, 5.0]];
        let bern = |y: &[f64; 4], t: f64| {
            let s = 1.0 - t;
            y[0] * s * s * s + 3.0 * y[1] * s * s * t + 3.0 * y[2] * s * t * t + y[3] * t * t * t
        };
        // ∫ y dx over the span's t0…t1 (dx = 6 dt).
        let integral = |y: &[f64; 4], t0: f64, t1: f64| {
            let (m, h) = (0.5 * (t0 + t1), 0.5 * (t1 - t0));
            let g = (0.6f64).sqrt();
            6.0 * h * (5.0 * bern(y, m - h * g) + 8.0 * bern(y, m) + 5.0 * bern(y, m + h * g)) / 9.0
        };
        let under = 10.0 * (integral(&ys[0], 0.5, 1.0) + integral(&ys[1], 0.0, 1.0) + integral(&ys[2], 0.0, 1.0 / 6.0));
        let sheet = spans(&ys);
        assert_eq!(sheet.face_count(), 3);
        let first = leftmost(&sheet);
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let parts = split_body(&cube, &SplitTool::Face { body: &sheet, face: first }).unwrap();
        let v = volumes(&parts);
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(rel(v[0], under) < 1e-6 && rel(v[1], 1000.0 - under) < 1e-6, "{v:?} vs {under}");

        let short = spans(&ys[..2]);
        let first = leftmost(&short);
        let nicked = split_body(&cube, &SplitTool::Face { body: &short, face: first }).unwrap();
        let info: Vec<_> = nicked.iter().map(|b| (measure(b).unwrap().volume, b.face_count(), b.lumps().unwrap().len())).collect();
        assert_eq!(nicked.len(), 1, "{info:?}");
    }

    fn volumes(parts: &[Body]) -> Vec<f64> {
        let mut v: Vec<f64> = parts.iter().map(|b| measure(b).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    }

    #[test]
    fn split_body_by_plane_and_by_a_face() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pl = Plane::new(Vec3::new(4.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let v = volumes(&split_body(&b, &SplitTool::Plane(pl)).unwrap());
        assert!(v.len() == 2 && rel(v[0], 2400.0) < 1e-9 && rel(v[1], 3600.0) < 1e-9, "{v:?}");
        // A plate with a hole split through the hole: two equal halves.
        let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let pin = cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
        let holed = crate::boolean(&plate, &pin, crate::BoolOp::Cut).unwrap().unwrap();
        let pl = Plane::new(Vec3::new(20.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let v = volumes(&split_body(&holed, &SplitTool::Plane(pl)).unwrap());
        let half = (12000.0 - std::f64::consts::PI * 250.0) / 2.0;
        assert!(v.len() == 2 && rel(v[0], half) < 1e-4 && rel(v[1], half) < 1e-4, "{v:?}");
        // A box split by a cylinder's side: the core and the rest.
        let tool = cylinder(Vec3::new(5.0, 10.0, -5.0), Vec3::Z, 4.0, 40.0).unwrap();
        let side = tool.faces(0.01).unwrap().iter().position(|f| f.plane_normal.is_none()).unwrap();
        let v = volumes(&split_body(&b, &SplitTool::Face { body: &tool, face: side }).unwrap());
        let core = std::f64::consts::PI * 16.0 * 30.0;
        assert!(v.len() == 2 && rel(v[0], core) < 1e-3 && rel(v[1], 6000.0 - core) < 1e-3, "{v:?}");
        // A plane that misses gives the body back.
        let far = Plane::new(Vec3::new(50.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        assert_eq!(split_body(&b, &SplitTool::Plane(far)).unwrap().len(), 1);
    }

    /// Sketch arcs split exactly (a circular edge), a listed face the tool misses is named, and
    /// the map gives each new face its source.
    #[test]
    fn sketch_arc_splits_exactly_and_misses_are_named() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let t = top(&b, 30.0);
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 6.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 };
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 30.0), ..Plane::XY };
        let tool = SplitTool::Curves { plane, curves: vec![vec![arc]], along: None };
        let (s, map) = split_faces_with_map(&b, &[t], &tool).unwrap();
        assert_eq!(map.len(), s.face_count());
        assert_eq!(map.iter().filter(|o| **o == t).count(), 2);
        let mut tops: Vec<f64> = s.faces(0.001).unwrap().iter().filter(|f| (f.centroid.z - 30.0).abs() < 1e-6).map(|f| f.area).collect();
        tops.sort_by(f64::total_cmp);
        let quarter = std::f64::consts::PI * 36.0 / 4.0;
        // (Face areas come from meshes.)
        assert!(rel(tops[0], quarter) < 1e-3 && rel(tops[1], 200.0 - quarter) < 1e-3, "{tops:?}");
        let record = s.record();
        assert!(record.edges.iter().any(|e| matches!(e.curve, brep::Curve::Circle { .. } | brep::Curve::RationalSpline { .. })));
        // A listed face the tool misses is named: the plane z = 10 crosses the sides, not the top.
        let mid = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
        let side = b.faces(0.01).unwrap().iter().position(|f| (f.centroid.x - 10.0).abs() < 1e-6).unwrap();
        assert!(split_faces(&b, &[side], &SplitTool::Plane(mid)).is_ok());
        let e = split_faces(&b, &[side, t], &SplitTool::Plane(mid)).unwrap_err().to_string();
        assert!(e.contains(&format!("face {t}")), "{e}");
    }

    /// RED control for the on-face decision: the section circle crosses a 0.05 mm hole in the
    /// picked top face between the old 33 sample points. Sampling at 33 points says Kept; the
    /// exact whole-interval test must say the section is not on the face.
    #[test]
    fn a_section_through_a_tiny_hole_in_the_picked_face_is_not_kept() {
        let outer = Loop2::polygon(&[Vec2::new(-10.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0), Vec2::new(-10.0, 10.0)]);
        // The hole's centre lies on the r 5 section circle at angle 0.1 rad, between the old
        // samples at 0 and 2*pi/32.
        let hole = Loop2::circle(Vec2::new(5.0 * 0.1f64.cos(), 5.0 * 0.1f64.sin()), 0.05);
        let target = extrude(&Plane::XY, &[Region2 { outer, holes: vec![hole] }], 0.0, 10.0).unwrap().remove(0);
        let face = top(&target, 10.0);
        let tool = cylinder(Vec3::new(0.0, 0.0, 9.0), Vec3::Z, 5.0, 2.0).unwrap();
        let kept = face_split_if_on_face(&tool, &target, face, &Plane::XY, 9.0, 11.0).unwrap();
        assert!(kept.is_none(), "a section crossing a hole in the face was certified as on it");
    }

    /// RED control for error handling: a face index the target does not have is an actual split
    /// error, not a certified geometric miss. The legacy fallback must not swallow it.
    #[test]
    fn a_missing_face_is_an_error_not_a_certified_miss() {
        let target = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let tool = box_solid(Vec3::new(0.0, 0.0, 40.0), Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 30.0), ..Plane::XY };
        assert!(face_split_if_on_face(&tool, &target, 99, &plane, 28.0, 32.0).is_err(), "a missing face silently became a miss");
    }

    /// A stopped job's split is an error, not a geometric miss the legacy trim may hide.
    #[test]
    fn a_stopped_split_is_an_error_not_a_miss() {
        let target = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let tool = box_solid(Vec3::new(2.0, 2.0, 20.0), Vec3::new(4.0, 4.0, 22.0)).unwrap();
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let r = stop.within(|| face_split_if_on_face(&tool, &target, 0, &Plane::XY, 20.0, 32.0));
        let e = r.expect_err("a stopped split silently became a miss").to_string();
        assert!(e.to_lowercase().contains("cancel"), "{e}");
    }

    /// A stop at the closed-sphere boundary is a cancellation, not the miss the legacy trim takes.
    #[test]
    fn a_stopped_sphere_split_is_cancelled_not_a_miss() {
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 40.0), 15.0).unwrap();
        let tool = box_solid(Vec3::new(-1.0, -1.0, 20.0), Vec3::new(1.0, 1.0, 22.0)).unwrap();
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let r = stop.within(|| face_split_if_on_face(&tool, &ball, 0, &Plane::XY, 20.0, 26.0));
        let e = r.expect_err("a stopped sphere split silently became a miss").to_string();
        assert!(e.to_lowercase().contains("cancel"), "{e}");
    }

    /// A full sphere's closed face is the one known construction the legacy trim still serves:
    /// identified by the stored surface, ahead of the splitter, and returned as a miss.
    #[test]
    fn a_sphere_face_is_the_known_legacy_trim_case() {
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 40.0), 15.0).unwrap();
        let tool = box_solid(Vec3::new(-1.0, -1.0, 20.0), Vec3::new(1.0, 1.0, 22.0)).unwrap();
        let r = face_split_if_on_face(&tool, &ball, 0, &Plane::XY, 20.0, 26.0).unwrap();
        assert!(r.is_none(), "the closed sphere face must take the legacy trim path");
    }

    /// A spherical cap is not the full closed sphere: the typed exception must not swallow it.
    #[test]
    fn a_spherical_cap_is_not_the_closed_whole_sphere_exception() {
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 40.0), 15.0).unwrap();
        assert!(is_closed_whole_sphere_face(ball.record(), 0), "the full ball is the exception");
        let cutter = box_solid(Vec3::new(-20.0, -20.0, 40.0), Vec3::new(20.0, 20.0, 60.0)).unwrap();
        let cap = crate::boolean(&ball, &cutter, crate::BoolOp::Cut).unwrap().unwrap();
        let spherical = (0..cap.face_count()).find(|i| matches!(cap.record().faces[*i].surface, brep::Surface::Sphere { .. })).unwrap();
        assert!(!is_closed_whole_sphere_face(cap.record(), spherical), "a trimmed sphere is not the exception");
    }

    /// A freeform (spline) face exactly on a plane is not proved square-planar, so the Extrude
    /// route treats it as certified: the split stops on the plane with the known lower volume.
    #[test]
    fn a_spline_face_exactly_planar_certifies_the_stop() {
        let target = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let top = top(&target, 30.0);
        let mut rec = target.record().clone();
        let (origin, u, v, domain) = {
            let face = &rec.faces[top];
            let Surface::Plane { origin, u_axis, v_axis } = face.surface else { panic!("the box top is a plane") };
            (v3(origin), v3(u_axis), v3(v_axis), face.domain)
        };
        let [[u0, u1], [v0, v1]] = domain;
        let p = |ui: f64, vi: f64| a3(origin + u * ui + v * vi);
        let points = vec![vec![p(u0, v0), p(u0, v1)], vec![p(u1, v0), p(u1, v1)]];
        rec.faces[top].surface = Surface::Spline { u_knots: vec![u0, u0, u1, u1], v_knots: vec![v0, v0, v1, v1], points };
        rec.faces[top].nurbs = None;
        let target = Body::from_record(rec).unwrap();
        assert!(crate::face_surface(&target, top).is_none(), "the spline face is freeform to the analytic query");
        let tool = box_solid(Vec3::new(2.0, 5.0, 20.0), Vec3::new(8.0, 15.0, 40.0)).unwrap();
        let plane = Plane { origin: Vec3::ZERO, ..Plane::XY };
        let parts = face_split_if_on_face(&tool, &target, top, &plane, 20.0, 40.0).unwrap().expect("the section is certified");
        let v = volumes(&parts);
        assert_eq!(v.len(), 1, "one piece starts at z 20: {v:?}");
        assert!(rel(v[0], 6.0 * 10.0 * 10.0) < 1e-6, "{v:?}");
    }

    #[test]
    fn exact_line_face_hits_are_analytic() {
        let boxed = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let top = top(&boxed, 30.0);
        let hits = face_line_hits(&boxed, top, Vec3::new(5.0, 5.0, 10.0), Vec3::Z).unwrap();
        assert_eq!(hits.len(), 1);
        assert!((hits[0].0 - 20.0).abs() < 1e-9 && (hits[0].1 - Vec3::new(5.0, 5.0, 30.0)).len() < 1e-9);
        let cyl = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let side = (0..cyl.face_count()).find(|i| matches!(crate::face_surface(&cyl, *i), Some(crate::FaceSurface::Cylinder { .. }))).unwrap();
        let hits = face_line_hits(&cyl, side, Vec3::new(-10.0, 0.0, 5.0), Vec3::X).unwrap();
        assert_eq!(hits.len(), 2, "a diameter crosses the cylinder side twice: {hits:?}");
        assert!((hits[0].0 - 5.0).abs() < 1e-9 && (hits[1].0 - 15.0).abs() < 1e-9);
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 40.0), 15.0).unwrap();
        let hits = face_line_hits(&ball, 0, Vec3::new(0.0, 0.0, 10.0), Vec3::Z).unwrap();
        assert_eq!(hits.len(), 2, "a diameter crosses the sphere twice: {hits:?}");
        // A slanted planar face: the exact plane answer, not a mesh facet.
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0), Vec2::new(-5.0, 5.0)]),
            holes: vec![],
        };
        let prism = extrude_tapered(&Plane::XY, &region, 20.0, 1.0, 10f64.to_radians(), crate::DraftCorner::default()).unwrap();
        let (face, plane_point, plane_normal) = (0..prism.face_count())
            .find_map(|i| match crate::face_surface(&prism, i) {
                Some(crate::FaceSurface::Plane { normal, point }) if Vec3::from(normal).z.abs() < 0.9 => Some((i, point, Vec3::from(normal))),
                _ => None,
            })
            .expect("a slanted side face");
        let through = Vec3::new(0.0, 0.0, 10.0);
        let dir = Vec3::X;
        let hits = face_line_hits(&prism, face, through, dir).unwrap();
        assert_eq!(hits.len(), 1, "a line crosses one planar side once: {hits:?}");
        let want = (plane_point - through).dot(plane_normal) / dir.dot(plane_normal);
        assert!((hits[0].0 - want).abs() < 1e-9, "{} vs {want}", hits[0].0);
        assert!((hits[0].1 - (through + dir * want)).len() < 1e-9, "{:?}", hits[0].1);
        assert!(face_line_hits(&boxed, 99, Vec3::new(5.0, 5.0, 10.0), Vec3::Z).is_err(), "a missing face is an error");
        assert!(face_line_hits(&boxed, top, Vec3::new(5.0, 5.0, 10.0), Vec3::ZERO).is_err(), "a zero direction is an error");
        assert!(face_line_hits(&boxed, top, Vec3::new(f64::NAN, 5.0, 10.0), Vec3::Z).is_err(), "a non-finite point is an error");
        assert!(face_line_hits(&boxed, top, Vec3::new(5.0, 5.0, 10.0), Vec3::new(f64::NAN, 0.0, 0.0)).is_err(), "a non-finite direction is an error");
    }

    /// A freeform (bilinear spline) face exactly on a plane: the exact query agrees with the
    /// analytic plane it reproduces.
    #[test]
    fn exact_line_hits_on_a_spline_face_match_the_plane() {
        let target = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let top = top(&target, 30.0);
        let mut rec = target.record().clone();
        let (origin, u, v, domain) = {
            let face = &rec.faces[top];
            let Surface::Plane { origin, u_axis, v_axis } = face.surface else { panic!("the box top is a plane") };
            (v3(origin), v3(u_axis), v3(v_axis), face.domain)
        };
        let [[u0, u1], [v0, v1]] = domain;
        let p = |ui: f64, vi: f64| a3(origin + u * ui + v * vi);
        let points = vec![vec![p(u0, v0), p(u0, v1)], vec![p(u1, v0), p(u1, v1)]];
        rec.faces[top].surface = Surface::Spline { u_knots: vec![u0, u0, u1, u1], v_knots: vec![v0, v0, v1, v1], points };
        rec.faces[top].nurbs = None;
        let target = Body::from_record(rec).unwrap();
        let hits = face_line_hits(&target, top, Vec3::new(5.0, 5.0, 10.0), Vec3::Z).unwrap();
        assert_eq!(hits.len(), 1, "the spline reproduces the plane z = 30: {hits:?}");
        assert!((hits[0].0 - 20.0).abs() < 1e-9 && (hits[0].1 - Vec3::new(5.0, 5.0, 30.0)).len() < 1e-9, "{hits:?}");
    }

    /// The target test's tube: both exact crossings of each cylinder, with the pick's levels.
    #[test]
    fn exact_line_hits_on_the_target_tube_cross_twice() {
        let outer = crate::cylinder(Vec3::ZERO, Vec3::Z, 20.0, 20.0).unwrap();
        let inner = crate::cylinder(Vec3::ZERO, Vec3::Z, 18.0, 20.0).unwrap();
        let tube = crate::boolean(&outer, &inner, crate::BoolOp::Cut).unwrap().unwrap();
        let face = |radius: f64| {
            (0..tube.face_count())
                .find(|i| matches!(crate::face_surface(&tube, *i), Some(crate::FaceSurface::Cylinder { radius: r, .. }) if (r - radius).abs() < 1e-9))
                .unwrap_or_else(|| panic!("a cylinder face at radius {radius}"))
        };
        let dir = Vec3::new(0.0, -1.0, 0.0);
        let inner_hits = face_line_hits(&tube, face(18.0), Vec3::new(0.0, -30.0, 10.0), dir).unwrap();
        assert_eq!(inner_hits.len(), 2, "{inner_hits:?}");
        assert!((inner_hits[0].0 + 48.0).abs() < 1e-9 && (inner_hits[1].0 + 12.0).abs() < 1e-9, "{inner_hits:?}");
        let outer_hits = face_line_hits(&tube, face(20.0), Vec3::new(0.0, -30.0, 10.0), dir).unwrap();
        assert_eq!(outer_hits.len(), 2, "{outer_hits:?}");
        assert!((outer_hits[0].0 + 50.0).abs() < 1e-9 && (outer_hits[1].0 + 10.0).abs() < 1e-9, "{outer_hits:?}");
        let from_inside = face_line_hits(&tube, face(20.0), Vec3::new(0.0, -19.0, 10.0), dir).unwrap();
        assert_eq!(from_inside.len(), 2, "{from_inside:?}");
        assert!((from_inside[0].0 + 39.0).abs() < 1e-9 && (from_inside[1].0 - 1.0).abs() < 1e-9, "{from_inside:?}");
    }

    /// A stop while a face query is at its boundary is a cancellation, not a geometric miss.
    #[test]
    fn a_stopped_face_query_is_cancelled_not_a_miss() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let top = top(&b, 30.0);
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let r = stop.within(|| face_line_hits(&b, top, Vec3::new(5.0, 5.0, 10.0), Vec3::Z));
        let e = r.expect_err("a stopped face query").to_string();
        assert!(e.to_lowercase().contains("cancel"), "{e}");
    }

    /// A pre-stopped token surfaces as a cancellation at the section certification boundary, not
    /// a failure.
    #[test]
    fn a_stopped_section_certification_is_cancelled() {
        let target = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let top = top(&target, 30.0);
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let r = stop.within(|| section_lies_on_face(&target, top, &target, &[0], 1e-6));
        let e = r.expect_err("a stopped section certification");
        let why = e.to_string();
        assert!(e.is_cancelled() && why.contains("split prism: cancelled"), "{why}");
    }

    #[test]
    fn a_tool_that_misses_is_an_error() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pl = Plane::new(Vec3::new(50.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        assert!(split_faces(&b, &[0], &SplitTool::Plane(pl)).is_err());
        assert!(split_faces(&b, &[99], &SplitTool::Plane(Plane::XY)).is_err());
    }
}
