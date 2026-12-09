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

mod clip_prism;
mod source_band;

pub use clip_prism::trim_prism_to_cylindrical_face;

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
    use crate::{box_solid, cylinder, measure};
    use solidcore_record::{Loop2, Region2};

    #[test]
    fn source_band_carrier_proves_one_turn_of_a_rational_tensor() {
        let body = cylinder(Vec3::new(3.0, -2.0, 5.0), Vec3::Z, 7.0, 11.0).unwrap();
        let record = body.record();
        let face = record.faces.iter().find(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap();
        let bounds = super::source_band::carrier(face, record.tolerance).unwrap_or_else(|| panic!("generated cylindrical carrier: {face:?}"));
        assert!(bounds.radial_error < record.tolerance);
        for ([lo, hi], height) in bounds.axial.into_iter().zip([5.0, 16.0]) {
            assert!(lo <= hi && (lo - height).abs() < 1e-9 && (hi - height).abs() < 1e-9);
        }
    }

    #[test]
    fn source_band_carrier_refuses_wrong_radius_and_repeated_winding() {
        let body = cylinder(Vec3::ZERO, Vec3::Z, 7.0, 11.0).unwrap();
        let record = body.record();
        let original = record.faces.iter().find(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap();
        let mut face = original.clone();
        let Surface::Cylinder { radius, .. } = &mut face.surface else { unreachable!() };
        *radius *= 1.5;
        assert!(super::source_band::carrier(&face, record.tolerance).is_none());
        face = original.clone();

        // Two turns with the same closed seam, radius, weights and axial range.
        let Surface::RationalSpline { homogeneous, u_knots, .. } = face.nurbs.as_mut().unwrap() else { unreachable!() };
        homogeneous.extend_from_within(1..);
        let [lo, hi] = face.domain[0];
        *u_knots = [lo; 3].into_iter().chain((1..8).flat_map(|i| [lo + (hi - lo) * f64::from(i) / 8.0; 2])).chain([hi; 3]).collect();
        assert!(super::source_band::carrier(&face, record.tolerance).is_none());
    }

    #[test]
    fn source_band_carrier_proves_a_generated_bore() {
        let plate = Plane::from_normal(Vec3::ZERO, Vec3::Z).unwrap();
        let bore_profile = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 5.0, 0.0), holes: vec![] };
        let tool = crate::extrude(&plate, &[bore_profile], 0.0, 12.0).unwrap().pop().unwrap();
        let stock = cylinder(Vec3::ZERO, Vec3::Z, 9.0, 12.0).unwrap();
        let body = crate::boolean(&stock, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let record = body.record();
        let bore = record.faces.iter().find(|f| matches!(f.surface, Surface::Cylinder { radius, .. } if radius < 7.0)).unwrap();
        assert!(super::source_band::carrier(bore, record.tolerance).is_some(), "{bore:?}");
    }

    #[test]
    fn source_band_carrier_refuses_a_scaled_label_frame() {
        let body = cylinder(Vec3::ZERO, Vec3::Z, 7.0, 11.0).unwrap();
        let record = body.record();
        let mut face = record.faces.iter().find(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap().clone();
        let Surface::Cylinder { frame, .. } = &mut face.surface else { unreachable!() };
        frame.x_axis = frame.x_axis.map(|x| x * 2.0);
        assert!(super::source_band::carrier(&face, record.tolerance).is_none());
    }

    #[test]
    fn source_band_carrier_refuses_a_retraced_half_circle() {
        let body = cylinder(Vec3::ZERO, Vec3::Z, 7.0, 11.0).unwrap();
        let record = body.record();
        let mut face = record.faces.iter().find(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap().clone();
        let Surface::RationalSpline { homogeneous, .. } = face.nurbs.as_mut().unwrap() else { unreachable!() };
        // Replace the second half by a backwards copy of the first. All four spans
        // retain their individually correct radius and the carrier still closes.
        for i in 1..4 {
            homogeneous[8 - i] = homogeneous[i].clone();
        }
        assert!(super::source_band::carrier(&face, record.tolerance).is_none());
    }

    fn trim_source() -> (brep::Brep, u32) {
        let body = cylinder(Vec3::new(3.0, -2.0, 5.0), Vec3::Z, 7.0, 11.0).unwrap();
        let record = body.record();
        let face = record.faces.iter().position(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap();
        (record.clone(), face as u32)
    }

    fn orientation_tube() -> brep::Brep {
        let outer = cylinder(Vec3::new(3.0, -2.0, 4.0), Vec3::Z, 13.0, 16.0).unwrap();
        let bore_profile = Region2 { outer: Loop2::circle(Vec2::new(3.0, -2.0), 9.0), holes: vec![] };
        let bore = crate::extrude_planar_regions(&Plane::XY, &[bore_profile], 4.0, 20.0).unwrap();
        let tube = crate::boolean(&outer, &bore, crate::BoolOp::Cut).unwrap().unwrap();
        let bytes = crate::encode_native_body(&tube).unwrap();
        crate::decode_native_body(&bytes).unwrap().record().clone()
    }

    fn reverse_orientation(record: &brep::Brep) -> brep::Brep {
        let mut reversed = record.clone();
        let [brep::Shell::Faces { faces, .. }] = reversed.shells.as_mut_slice() else { unreachable!() };
        for face in faces {
            face.forward = !face.forward;
        }
        reversed.canonical().unwrap().brep
    }

    fn orientation_prism() -> brep::Brep {
        let native = solidcraft_smlib::Brep::make_box([-2.0, -7.0, 1.0], [5.0, 18.0, 4.0]).unwrap();
        let stock = crate::native::body_from_smlib(&native).unwrap();
        crate::decode_native_body(&crate::encode_native_body(&stock).unwrap()).unwrap().record().clone()
    }

    fn prism_orientation_y_caps(record: &brep::Brep) -> [u32; 2] {
        [-7.0, 11.0].map(|y| {
            record
                .faces
                .iter()
                .position(
                    |f| matches!(f.parameters(), Surface::Plane { origin, u_axis, v_axis } if origin[1] == y && u_axis[1] == 0.0 && v_axis[1] == 0.0),
                )
                .unwrap() as u32
        })
    }

    #[test]
    fn prism_orientation_rejects_inversion_for_both_start_directions() {
        use super::source_band::prism_orientation::{PrismOrientationError, prism_start_outward};

        let prism = orientation_prism();
        let inverted = reverse_orientation(&prism);
        for record in [&prism, &inverted] {
            record.validate_built().unwrap();
            assert!(solidcraft_smlib::Brep::from_record(record, true).unwrap().is_manifold_solid().unwrap());
        }
        let [lo, hi] = prism_orientation_y_caps(&prism);
        for [start, far] in [[lo, hi], [hi, lo]] {
            assert_eq!(prism_start_outward(&prism, start, far), Ok(()));
        }
        let [lo, hi] = prism_orientation_y_caps(&inverted);
        for [start, far] in [[lo, hi], [hi, lo]] {
            assert_eq!(prism_start_outward(&inverted, start, far), Err(PrismOrientationError::Inward));
        }
    }

    #[test]
    fn prism_orientation_proves_the_unsnapped_uv_join_and_refuses_an_interior_crossing() {
        use super::source_band::prism_orientation::{PrismOrientationError, prism_start_outward};

        let prism = orientation_prism();
        let [start, far] = prism_orientation_y_caps(&prism);
        // Shorten both tips (ordinary connector), extend only the incoming
        // tip (exact retrace), then extend both tips (interior/interior X).
        for (movement, crossing) in [([-1.0, -1.0], false), ([1.0, 0.0], false), ([1.0, 1.0], true)] {
            let mut record = prism.clone();
            let [brep::Loop::Edges { edges }] = record.faces[start as usize].loops.as_mut_slice() else { unreachable!() };
            for (i, edge) in edges[..2].iter_mut().enumerate() {
                let brep::Curve2::Spline { points, .. } = &mut edge.pcurve else { unreachable!() };
                let tip = usize::from(edge.forward == (i == 0));
                for d in 0..2 {
                    let delta = (points[tip][d] - points[1 - tip][d]) * 1e-8;
                    points[tip][d] += delta * movement[i];
                }
            }
            record.validate_built().unwrap();
            assert!(solidcraft_smlib::Brep::from_record(&record, true).unwrap().is_manifold_solid().unwrap());
            let want = if crossing { Err(PrismOrientationError::Unsupported("face winding or corner joins")) } else { Ok(()) };
            assert_eq!(prism_start_outward(&record, start, far), want);
        }
        assert_eq!(prism_start_outward(&prism, start, start), Err(PrismOrientationError::Unsupported("opposing cap IDs")));
    }

    #[test]
    fn tube_orientation_rejects_a_native_manifold_with_inverted_uses() {
        use super::source_band::orientation::{TubeOrientationError, tube_outward};

        let tube = orientation_tube();
        assert_eq!((tube.faces.len(), tube.edges.len()), (4, 6));
        let inverted = reverse_orientation(&tube);
        for record in [&tube, &inverted] {
            record.validate_built().unwrap();
            assert!(solidcraft_smlib::Brep::from_record(record, true).unwrap().is_manifold_solid().unwrap());
        }
        assert_eq!(tube_outward(&tube), Ok(()));
        assert_eq!(tube_outward(&inverted), Err(TubeOrientationError::Inward));
    }

    #[test]
    fn tube_orientation_refuses_unproved_boundary_geometry() {
        use super::source_band::orientation::{TubeOrientationError, tube_outward};

        let mut tube = orientation_tube();
        let cap = tube.faces.iter_mut().find(|f| matches!(f.surface, Surface::Plane { .. })).unwrap();
        let brep::Loop::Edges { edges } = &mut cap.loops[0] else { unreachable!() };
        let brep::Curve2::RationalSpline { homogeneous, .. } = &mut edges[0].pcurve else { unreachable!() };
        homogeneous[1][0] += 0.0625;
        tube.validate_built().unwrap();
        assert!(solidcraft_smlib::Brep::from_record(&tube, true).unwrap().is_manifold_solid().unwrap());
        assert_eq!(tube_outward(&tube), Err(TubeOrientationError::Unsupported("annular cap links")));

        let (mut cylinder, _) = trim_source();
        assert_eq!(tube_outward(&cylinder), Err(TubeOrientationError::Unsupported("tube topology")));
        cylinder.edges.pop();
        assert_eq!(tube_outward(&cylinder), Err(TubeOrientationError::Structure));
    }

    #[test]
    fn tube_collar_refuses_a_cap_plane_crossing_beyond_original_budget() {
        use super::source_band::orientation::{TubeOrientationError, tube_admissible};

        let tube = orientation_tube();
        assert_eq!(super::source_band::orientation::tube_outward(&tube), Ok(()));
        let cap_id = tube
            .faces
            .iter()
            .enumerate()
            .filter_map(|(i, f)| match f.parameters() {
                Surface::Plane { origin, .. } => Some((i, origin[2])),
                _ => None,
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
            .0;
        let cap = &tube.faces[cap_id];
        assert!(cap.nurbs.is_none());
        let [brep::Loop::Edges { edges }, _] = cap.loops.as_slice() else { unreachable!() };
        let [outer] = edges.as_slice() else { unreachable!() };
        let rim = &tube.edges[outer.edge as usize];
        let wall_link = rim.uses.iter().find(|u| u.face as usize != cap_id).unwrap();
        let wall = &tube.faces[wall_link.face as usize];
        let [brep::Loop::Edges { edges }] = wall.loops.as_slice() else { unreachable!() };
        let [vertex, same] = rim.vertices;
        assert_eq!(vertex, same);
        let seam = edges
            .iter()
            .map(|u| &tube.edges[u.edge as usize])
            .find(|e| e.vertices.contains(&vertex) && matches!(e.parameters(), brep::Curve::Line { .. }))
            .unwrap();
        let budget = tube.tolerance.min(rim.tolerance).min(seam.tolerance).min(tube.vertices[vertex as usize].tolerance);
        assert!(budget.is_finite() && budget > 0.0);

        let brep::Curve2::Spline { points, .. } = &edges[wall_link.position as usize].pcurve else { unreachable!() };
        let [p, q] = points.as_slice() else { unreachable!() };
        assert_eq!(p[1], q[1]);
        let end = wall.domain[1].iter().position(|&v| v == p[1]).unwrap();
        let Surface::RationalSpline { homogeneous, .. } = wall.parameters() else { unreachable!() };
        // Use the exact clamped angular knot on the linked rim, not a
        // sampled point on the curve. Its opposite end fixes the ruling.
        let [a, b] = homogeneous[0].as_slice() else { unreachable!() };
        let [at_rim, opposite] = if end == 0 { [a, b] } else { [b, a] };
        let [x, y, rim_z, w] = *at_rim;
        assert_eq!(w, 1.0);
        assert_eq!([x, y, w], [opposite[0], opposite[1], opposite[3]]);
        let far_z = opposite[2];
        assert!(far_z < rim_z);

        // Independent, test-only enclosure of the actual affine cap's height
        // at this ruling. Use its stored axes, even if the cap has a tiny tilt.
        let point = |x| [x, x];
        let add = |[a, b]: [f64; 2], [c, d]: [f64; 2]| [(a + c).next_down(), (b + d).next_up()];
        let sub = |a, [c, d]: [f64; 2]| add(a, [-d, -c]);
        let mul = |[a, b]: [f64; 2], [c, d]: [f64; 2]| {
            let [p, q, r, s] = [a * c, a * d, b * c, b * d];
            [p.min(q).min(r).min(s).next_down(), p.max(q).max(r).max(s).next_up()]
        };
        let det = |[a, b]: [[f64; 2]; 2], [c, d]: [[f64; 2]; 2]| sub(mul(a, d), mul(b, c));
        let height = |face: &brep::Face| {
            let Surface::Plane { origin, u_axis, v_axis } = face.parameters() else { unreachable!() };
            let xy = |p: &[f64; 3]| [point(p[0]), point(p[1])];
            let (u, v) = (xy(u_axis), xy(v_axis));
            let offset = [sub(point(x), point(origin[0])), sub(point(y), point(origin[1]))];
            let [lo, hi] = det(u, v);
            assert!(lo > 0.0 || hi < 0.0, "cap must be transverse to the ruling");
            let reciprocal = [(1.0_f64 / hi).next_down(), (1.0_f64 / lo).next_up()];
            let [s, t] = [mul(det(offset, v), reciprocal), mul(det(u, offset), reciprocal)];
            for (q, domain) in [s, t].into_iter().zip(face.domain) {
                assert!(domain[0] < q[0] && q[1] < domain[1], "ruling must meet the cap chart");
            }
            ([s, t], add(add(point(origin[2]), mul(s, point(u_axis[2]))), mul(t, point(v_axis[2]))))
        };
        let (uv, baseline) = height(cap);
        let baseline_gap = sub(baseline, point(rim_z));
        assert!(baseline_gap[0].abs().max(baseline_gap[1].abs()) < budget / 16.0);

        let mut moved = tube.clone();
        let Surface::Plane { origin, .. } = &mut moved.faces[cap_id].surface else { unreachable!() };
        origin[2] -= 2.0 * budget;
        let (_, root) = height(&moved.faces[cap_id]);
        assert!(far_z < root[0] && root[1] < rim_z, "the moved root must be in the active wall ruling");
        assert!(sub(point(rim_z), root)[0] > budget, "the actual crossing must exceed the original budget");

        let native_structure = |record: &brep::Brep| {
            record.validate_built().unwrap();
            solidcraft_smlib::Brep::from_record(record, true).unwrap().is_manifold_solid().unwrap()
        };
        assert!(native_structure(&tube));
        assert!(native_structure(&moved), "changing only the cap plane must preserve native manifold topology");

        assert_eq!(tube_admissible(&tube), Ok(()), "the unchanged native Tube is the positive control");
        assert!(matches!(tube_admissible(&moved), Err(TubeOrientationError::Unsupported(_))), "over-budget cap-plane crossing was accepted");

        let mut tilted = tube.clone();
        let Surface::Plane { u_axis, v_axis, .. } = &mut tilted.faces[cap_id].surface else { unreachable!() };
        let (k, [lo, hi]) = uv.into_iter().enumerate().find(|(_, [lo, hi])| *lo > 0.0 || *hi < 0.0).unwrap();
        let coordinate = if lo > 0.0 { lo } else { hi };
        [u_axis, v_axis][k][2] -= 2.0 * budget / coordinate;
        let (_, root) = height(&tilted.faces[cap_id]);
        assert!(far_z < root[0] && root[1] < rim_z && sub(point(rim_z), root)[0] > budget);
        assert!(native_structure(&tilted));
        assert!(matches!(tube_admissible(&tilted), Err(TubeOrientationError::Unsupported(_))), "over-budget cap tilt was accepted");

        let mut composed = tube.clone();
        let Surface::Plane { origin, .. } = &mut composed.faces[cap_id].surface else { unreachable!() };
        origin[2] -= 0.75 * budget;
        let (_, root) = height(&composed.faces[cap_id]);
        let [lo, hi] = sub(point(rim_z), root);
        assert!(far_z < root[0] && root[1] < rim_z && 0.5 * budget < lo && hi < budget);
        assert_eq!(super::source_band::orientation::tube_outward(&composed), Ok(()), "the individual cap/rim and wall/rim checks still fit");
        assert_eq!(tube_admissible(&composed), Err(TubeOrientationError::Unsupported("cap collar exceeds original tolerance")));

        for down in [true, false] {
            let mut near = tube.clone();
            let Surface::Plane { origin, .. } = &mut near.faces[cap_id].surface else { unreachable!() };
            origin[2] = if down { origin[2].next_down() } else { origin[2].next_up() };
            assert_eq!(tube_admissible(&near), Ok(()), "one-ULP cap offset stays inside the original collar budget");
        }
    }

    #[test]
    fn tube_collar_refuses_the_wrong_directed_physical_rim() {
        use super::source_band::orientation::{TubeOrientationError, tube_admissible};

        let mut tube = orientation_tube();
        assert_eq!(tube_admissible(&tube), Ok(()));
        let cap = tube.faces.iter_mut().find(|f| matches!(f.parameters(), Surface::Plane { .. })).unwrap();
        assert_eq!(cap.loops.len(), 2);
        cap.loops.swap(0, 1);
        let tube = tube.canonical().unwrap().brep;
        tube.validate_built().unwrap();
        assert!(solidcraft_smlib::Brep::from_record(&tube, true).unwrap().is_manifold_solid().unwrap());
        assert_eq!(tube_admissible(&tube), Err(TubeOrientationError::Unsupported("annular cap links")));
    }

    fn trim_uses(record: &mut brep::Brep, face: u32) -> &mut Vec<brep::OrientedEdge> {
        let [brep::Loop::Edges { edges }] = record.faces[face as usize].loops.as_mut_slice() else { unreachable!() };
        edges
    }

    #[test]
    fn source_trim_proves_routing_with_a_nonzero_seam_corner_gap() {
        let (mut record, face) = trim_source();
        let [[_, ang_hi], [_, ax_hi]] = record.faces[face as usize].domain;
        let seam = trim_uses(&mut record, face)
            .iter_mut()
            .find_map(|u| match &mut u.pcurve {
                brep::Curve2::Spline { points, .. } if points.iter().all(|p| p[0] == ang_hi) => Some(points),
                _ => None,
            })
            .unwrap();
        let end = seam.iter_mut().find(|p| p[1] == ax_hi).unwrap();
        end[1] = ax_hi.next_down();
        let routing = super::source_band::seamed_loop(&record, face).expect("routed loop and bounded seam");
        assert!(routing.material_inside);
        assert!(0.0 < routing.seam_error && routing.seam_error < record.tolerance);
    }

    #[test]
    fn source_trim_refuses_wrong_material_orientation() {
        let (mut record, face) = trim_source();
        let brep::Shell::Faces { faces, .. } = &mut record.shells[0] else { unreachable!() };
        let use_ = faces.iter_mut().find(|f| f.face == face).unwrap();
        use_.forward = !use_.forward;
        assert!(super::source_band::seamed_loop(&record, face).is_none());
    }

    #[test]
    fn source_trim_refuses_a_pcurve_with_the_wrong_lift() {
        let (mut record, face) = trim_source();
        let [[_, ang_hi], _] = record.faces[face as usize].domain;
        let [_, second] = trim_uses(&mut record, face)
            .iter_mut()
            .find_map(|u| match &mut u.pcurve {
                brep::Curve2::Spline { points, .. } if points.iter().all(|p| p[0] == ang_hi) => Some(points.as_mut_slice()),
                _ => None,
            })
            .unwrap()
        else {
            unreachable!()
        };
        second[0] = ang_hi.next_down();
        assert!(super::source_band::seamed_loop(&record, face).is_none());
    }

    #[test]
    fn source_trim_refuses_a_displaced_seam_and_an_extra_loop() {
        let (mut record, face) = trim_source();
        let mut hole = record.clone();
        let [[ang_lo, _], _] = record.faces[face as usize].domain;
        let seam_id = trim_uses(&mut record, face)
            .iter()
            .find(|u| matches!(&u.pcurve, brep::Curve2::Spline { points, .. } if points.iter().all(|p| p[0] == ang_lo)))
            .unwrap()
            .edge;
        let brep::Curve::Line { start, end } = &mut record.edges[seam_id as usize].curve else { unreachable!() };
        start[0] += 1.0;
        end[0] += 1.0;
        assert!(super::source_band::seamed_loop(&record, face).is_none());
        hole.faces[face as usize].loops.push(brep::Loop::Vertex { vertex: 0 });
        assert!(super::source_band::seamed_loop(&hole, face).is_none());
    }

    #[test]
    fn source_trim_refuses_transposition_of_an_otherwise_valid_carrier() {
        let (mut record, face) = trim_source();
        let f = &mut record.faces[face as usize];
        let Surface::RationalSpline { u_knots, v_knots, homogeneous } = f.nurbs.as_mut().unwrap() else { unreachable!() };
        std::mem::swap(u_knots, v_knots);
        *homogeneous = (0..2).map(|v| homogeneous.iter().map(|r| r[v]).collect()).collect();
        f.domain.swap(0, 1);
        assert!(super::source_band::carrier(f, record.tolerance).is_some());
        for u in trim_uses(&mut record, face) {
            let brep::Curve2::Spline { points, .. } = &mut u.pcurve else { unreachable!() };
            for p in points {
                p.swap(0, 1);
            }
        }
        reverse_trim_orientation(&mut record, face);
        assert!(super::source_band::seamed_loop(&record, face).is_none());
    }

    fn reverse_trim_orientation(record: &mut brep::Brep, face: u32) {
        let uses = trim_uses(record, face);
        uses.reverse();
        for u in uses {
            u.forward = !u.forward;
        }
        for u in record.edges.iter_mut().flat_map(|e| e.uses.iter_mut()).filter(|u| u.face == face) {
            u.position = 3 - u.position;
            u.upper = !u.upper;
        }
        let brep::Shell::Faces { faces, .. } = &mut record.shells[0] else { unreachable!() };
        let u = faces.iter_mut().find(|u| u.face == face).unwrap();
        u.forward = !u.forward;
    }

    #[test]
    fn source_trim_keeps_the_material_side_under_chart_axis_reversal() {
        for axis in 0..2 {
            let (mut record, face) = trim_source();
            let f = &mut record.faces[face as usize];
            let [lo, hi] = f.domain[axis];
            let reverse = |x| lo + (hi - x);
            let Surface::RationalSpline { u_knots, homogeneous, .. } = f.nurbs.as_mut().unwrap() else { unreachable!() };
            if axis == 0 {
                homogeneous.reverse();
                u_knots.reverse();
                u_knots.iter_mut().for_each(|k| *k = reverse(*k));
            } else {
                homogeneous.iter_mut().for_each(|row| row.reverse());
            }
            for u in trim_uses(&mut record, face) {
                let brep::Curve2::Spline { points, .. } = &mut u.pcurve else { unreachable!() };
                points.iter_mut().for_each(|p| p[axis] = reverse(p[axis]));
            }
            reverse_trim_orientation(&mut record, face);
            assert!(super::source_band::seamed_loop(&record, face).expect("reversed chart").material_inside);
            assert!(super::source_band::source_rim_bounds(&record, face).is_some(), "rim in reversed chart axis {axis}");
        }
    }

    fn bottom_rim_form(record: &mut brep::Brep, face: u32) -> (&mut Vec<f64>, &mut Vec<[f64; 4]>) {
        let z = record.faces[face as usize].domain[1][0];
        let id = trim_uses(record, face)
            .iter()
            .find(|u| matches!(&u.pcurve, brep::Curve2::Spline { points, .. } if points.iter().all(|p| p[1] == z)))
            .unwrap()
            .edge;
        let edge = &mut record.edges[id as usize];
        let parameters = edge.nurbs.as_mut().unwrap_or(&mut edge.curve);
        let brep::Curve::RationalSpline { knots, homogeneous } = parameters else { unreachable!() };
        (knots, homogeneous)
    }

    #[test]
    fn source_rims_bound_the_complete_lifts_across_an_uncertain_knot_and_nonzero_join() {
        let (mut record, face) = trim_source();
        let [[_, ang_hi], [_, ax_hi]] = record.faces[face as usize].domain;
        let seam = trim_uses(&mut record, face)
            .iter_mut()
            .find_map(|u| match &mut u.pcurve {
                brep::Curve2::Spline { points, .. } if points.iter().all(|p| p[0] == ang_hi) => Some(points),
                _ => None,
            })
            .unwrap();
        seam.iter_mut().find(|p| p[1] == ax_hi).unwrap()[1] = ax_hi.next_down();
        let (knots, _) = bottom_rim_form(&mut record, face);
        knots[3] = knots[3].next_up();
        knots[4] = knots[3];
        let bounds = super::source_band::source_rim_bounds(&record, face).expect("whole-interval rim agreement");
        assert!(bounds.iter().all(|&b| b < record.tolerance));
    }

    #[test]
    fn source_rims_refuse_a_displaced_interior_with_the_same_endpoints() {
        let (mut record, face) = trim_source();
        let (_, h) = bottom_rim_form(&mut record, face);
        h[1][2] += 1.0;
        assert!(super::source_band::seamed_loop(&record, face).is_some());
        assert!(super::source_band::source_rim_bounds(&record, face).is_none());
    }

    #[test]
    fn source_rims_refuse_the_right_locus_at_the_wrong_active_parameter() {
        let (mut record, face) = trim_source();
        let (k, _) = bottom_rim_form(&mut record, face);
        k[3] += (k[5] - k[3]) / 4.0;
        k[4] = k[3];
        assert!(super::source_band::seamed_loop(&record, face).is_some());
        assert!(super::source_band::source_rim_bounds(&record, face).is_none());
    }

    #[test]
    fn source_rims_refuse_wrong_sign_retracing_and_extra_winding() {
        let (original, face) = trim_source();
        let mut reversed = original.clone();
        bottom_rim_form(&mut reversed, face).1.reverse();
        assert!(super::source_band::seamed_loop(&reversed, face).is_some());
        assert!(super::source_band::source_rim_bounds(&reversed, face).is_none());
        let mut retraced = original.clone();
        let (_, h) = bottom_rim_form(&mut retraced, face);
        for i in 1..4 {
            h[8 - i] = h[i];
        }
        assert!(super::source_band::seamed_loop(&retraced, face).is_some());
        assert!(super::source_band::source_rim_bounds(&retraced, face).is_none());
        let mut twice = original;
        let (k, h) = bottom_rim_form(&mut twice, face);
        let (lo, hi) = (k[0], k[11]);
        h.extend_from_within(1..);
        *k = [lo; 3].into_iter().chain((1..8).flat_map(|i| [lo + (hi - lo) * f64::from(i) / 8.0; 2])).chain([hi; 3]).collect();
        assert!(super::source_band::source_rim_bounds(&twice, face).is_none());
    }

    #[test]
    fn source_rims_refuse_a_different_axis_with_the_same_seam_vertex() {
        let (mut record, face) = trim_source();
        let (_, h) = bottom_rim_form(&mut record, face);
        let [_, y0, z0, w0] = h[0];
        for p in &mut h[1..8] {
            let scale = p[3] / w0;
            let old_y = p[1];
            p[1] = y0 * scale - (p[2] - z0 * scale);
            p[2] = z0 * scale + (old_y - y0 * scale);
        }
        assert!(super::source_band::seamed_loop(&record, face).is_some());
        assert!(super::source_band::source_rim_bounds(&record, face).is_none());
    }

    fn section_fixture() -> (Body, usize, Vec<Body>) {
        section_fixture_at(7.0, 10.0)
    }

    fn section_fixture_at(lo: f64, hi: f64) -> (Body, usize, Vec<Body>) {
        let cylinder = cylinder(Vec3::ZERO, Vec3::Z, 12.0, 20.0).unwrap();
        let side = cylinder.record().faces.iter().position(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap();
        let stock = box_solid(Vec3::new(-2.0, -16.0, lo), Vec3::new(2.0, -9.0, hi)).unwrap();
        let parts = split_body(&stock, &SplitTool::Face { body: &cylinder, face: side }).unwrap();
        assert_eq!(parts.len(), 2);
        (cylinder, side, parts)
    }

    fn generated_section_records() -> Vec<(brep::Brep, usize)> {
        let (_, _, parts) = section_fixture();
        parts
            .into_iter()
            .map(|part| {
                let i = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap();
                assert!(matches!(part.record().faces[i].surface, Surface::Cylinder { .. }));
                (part.record().clone(), i)
            })
            .collect()
    }

    fn retained_orientation_controls() -> Vec<(brep::Brep, u32, u32, bool)> {
        let target = cylinder(Vec3::ZERO, Vec3::Z, 12.0, 20.0).unwrap();
        let face = target.record().faces.iter().position(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap();
        let stock = box_solid(Vec3::new(-2.0, -16.0, 7.0), Vec3::new(2.0, -9.0, 10.0)).unwrap();
        let parts = split_body(&stock, &SplitTool::Face { body: &target, face }).unwrap();
        assert_eq!(parts.len(), 2);
        let original_caps =
            [-16.0, -9.0].map(|y| {
                stock.record().faces.iter().position(|f| {
                matches!(f.parameters(), Surface::Plane { origin, u_axis, v_axis } if origin[1] == y && u_axis[1] == 0.0 && v_axis[1] == 0.0)
            }).unwrap()
            });
        parts
            .iter()
            .map(|part| {
                let h = part.history().unwrap();
                let belongs = |cap| h.faces.iter().position(|f| f.origins.contains(&FaceOrigin::Face { operand: 0, face: cap }));
                let (start, positive) = match original_caps.map(belongs) {
                    [Some(start), None] => (start, true),
                    [None, Some(start)] => (start, false),
                    _ => unreachable!(),
                };
                let section = h.faces.iter().position(|f| f.origins.is_empty()).unwrap();
                (part.record().clone(), start as u32, section as u32, positive)
            })
            .collect()
    }

    #[test]
    fn retained_orientation_rejects_a_canonical_inversion_in_each_direction() {
        use super::source_band::prism_orientation::{PrismOrientationError, retained_start_outward};

        let controls = retained_orientation_controls();
        assert_ne!(controls[0].3, controls[1].3);
        for (record, start, section, positive) in controls {
            assert_eq!(retained_start_outward(&record, start, section, positive), Ok(()));
            let reversed = reverse_orientation(&record);
            reversed.validate_built().unwrap();
            assert!(solidcraft_smlib::Brep::from_record(&reversed, true).unwrap().is_manifold_solid().unwrap());
            assert_eq!(retained_start_outward(&reversed, start, section, positive), Err(PrismOrientationError::Inward));
        }
    }

    #[test]
    fn retained_orientation_refuses_retiming_and_the_wrong_travel_direction() {
        use super::source_band::prism_orientation::{PrismOrientationError, retained_start_outward};

        for (mut record, start, section, positive) in retained_orientation_controls() {
            assert_eq!(
                retained_start_outward(&record, start, section, !positive),
                Err(PrismOrientationError::Unsupported("section not strictly behind start"))
            );
            let [brep::Loop::Edges { edges }] = record.faces[section as usize].loops.as_mut_slice() else { unreachable!() };
            let knots = edges
                .iter_mut()
                .find_map(|u| match &mut u.pcurve {
                    brep::Curve2::Spline { points, knots } if points.len() == 13 => Some(knots),
                    _ => None,
                })
                .unwrap();
            let shifted = knots[4] + (knots[7] - knots[4]) / 4.0;
            knots[4..7].fill(shifted);
            record.validate_built().unwrap();
            assert!(solidcraft_smlib::Brep::from_record(&record, true).unwrap().is_manifold_solid().unwrap());
            assert_eq!(
                retained_start_outward(&record, start, section, positive),
                Err(PrismOrientationError::Unsupported("restricted generated section"))
            );
        }
    }

    #[test]
    fn generated_section_bounds_active_arcs_and_generators() {
        for (record, i) in generated_section_records() {
            let face = &record.faces[i];
            let [brep::Loop::Edges { edges }] = face.loops.as_slice() else { unreachable!() };
            assert_eq!(edges.len(), 4);
            assert_eq!(edges.iter().filter(|e| matches!(&e.pcurve, brep::Curve2::Spline { points, .. } if points.len() == 13)).count(), 2);
            for use_ in edges {
                let edge = &record.edges[use_.edge as usize];
                let bound = super::source_band::generated::lift_bound(face, use_, edge, record.tolerance)
                    .unwrap_or_else(|| panic!("active lift for pcurve {:?}", use_.pcurve));
                assert!(bound < record.tolerance.min(edge.tolerance));
            }
        }
    }

    #[test]
    fn generated_section_refuses_cubic_interior_excursion_and_retiming() {
        let (record, i) = generated_section_records().pop().unwrap();
        let face = &record.faces[i];
        let [brep::Loop::Edges { edges }] = face.loops.as_slice() else { unreachable!() };
        let original = edges.iter().find(|u| matches!(&u.pcurve, brep::Curve2::Spline { points, .. } if points.len() == 13)).unwrap();
        let edge = &record.edges[original.edge as usize];
        let mut changed = original.clone();
        let brep::Curve2::Spline { points, .. } = &mut changed.pcurve else { unreachable!() };
        let angular = usize::from((points[12][1] - points[0][1]).abs() > (points[12][0] - points[0][0]).abs());
        points[1][1 - angular] += 0.05; // Same curve endpoints and active interval.
        assert!(super::source_band::generated::lift_bound(face, &changed, edge, record.tolerance).is_none());
        let mut changed = original.clone();
        let brep::Curve2::Spline { knots, .. } = &mut changed.pcurve else { unreachable!() };
        let shifted = knots[4] + (knots[7] - knots[4]) / 4.0;
        knots[4..7].fill(shifted); // Same geometric pcurve locus, wrong timing against the edge.
        assert!(super::source_band::generated::lift_bound(face, &changed, edge, record.tolerance).is_none());
    }

    #[test]
    fn section_atlas_pairs_both_native_orders_with_shifted_axis() {
        let (source, side, parts) = section_fixture();
        let source = source.record();
        let mut angular_axes = [false; 2];
        for part in parts {
            let f = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap();
            let generated = part.record();
            let pair = super::source_band::atlas::pair(source, side as u32, generated, f as u32).expect("selected-source atlas");
            assert_eq!(pair.world_axis, 2);
            angular_axes[pair.generated.angular_axis] = true;
            assert_ne!(pair.source.reference_heights[0], pair.generated.reference_heights[0], "native form shifts the axial origin");
            assert_eq!(pair.source.angular_axis, 0);
            assert_eq!(pair.source.natural_outward, pair.generated.natural_outward ^ (pair.generated.angular_axis == 1));
            for chart in [pair.source, pair.generated] {
                assert!(chart.angular_knots.windows(2).all(|w| w[0] < w[1]));
                assert!(chart.axial_knots[0] < chart.axial_knots[1]);
                assert!(chart.carrier_error < source.tolerance);
                assert!(chart.height_error < source.tolerance);
            }
            assert!(
                [pair.source_seam_error, pair.source_rim_errors[0], pair.source_rim_errors[1], pair.pair_error]
                    .iter()
                    .all(|&r| r < source.tolerance.min(generated.tolerance))
            );
        }
        assert_eq!(angular_axes, [true, true]);
    }

    #[test]
    fn section_atlas_refuses_wrong_radius_and_cyclic_phase() {
        let (target, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let f = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap();
        let mut generated = part.record().clone();
        let mut wrong_radius = generated.clone();
        let Surface::Cylinder { radius, .. } = &mut wrong_radius.faces[f].surface else { unreachable!() };
        *radius += 1.0;
        assert!(super::source_band::atlas::pair(target.record(), side as u32, &wrong_radius, f as u32).is_none());
        let Surface::RationalSpline { homogeneous, .. } = generated.faces[f].nurbs.as_mut().unwrap() else { unreachable!() };
        // The same labelled circle, but the stored angular form starts a quarter-turn away.
        let rotate = |points: &mut Vec<Vec<[f64; 4]>>| {
            points.pop();
            points.rotate_left(2);
            points.push(points[0].clone());
        };
        if homogeneous.len() == 9 {
            rotate(homogeneous);
        } else {
            for row in homogeneous {
                row.pop();
                row.rotate_left(2);
                row.push(row[0]);
            }
        }
        generated.validate_built().unwrap();
        assert!(super::source_band::atlas::pair(target.record(), side as u32, &generated, f as u32).is_none());
    }

    #[test]
    fn section_atlas_requires_actual_selected_rim_interiors() {
        let (target, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let f = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap();
        let mut source = target.record().clone();
        bottom_rim_form(&mut source, side as u32).1[1][2] += 1.0;
        assert!(super::source_band::seamed_loop(&source, side as u32).is_some());
        assert!(super::source_band::atlas::pair(&source, side as u32, part.record(), f as u32).is_none());
    }

    #[test]
    fn section_atlas_pairs_different_raw_knot_positions() {
        let (source, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let f = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap();
        let mut record = part.record().clone();
        let Surface::RationalSpline { u_knots, v_knots, homogeneous } = record.faces[f].nurbs.as_mut().unwrap() else { unreachable!() };
        let knots = if homogeneous.len() == 9 { u_knots } else { v_knots };
        let moved = knots[3] + (knots[5] - knots[3]) / 8.0;
        knots[3..5].fill(moved); // Same Bézier cells, now with a different raw parameter interval.
        let pair = super::source_band::atlas::pair(source.record(), side as u32, &record, f as u32).expect("exact cell-wise normalization");
        assert_ne!(pair.source.angular_knots[1], moved);
        assert_eq!(pair.generated.angular_knots[1], moved);
        assert!(pair.pair_error < source.record().tolerance);
    }

    #[test]
    fn section_atlas_checks_same_circle_and_seam_with_incompatible_cell_timing() {
        let (source, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let f = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap();
        let mut record = part.record().clone();
        let Surface::RationalSpline { homogeneous, .. } = record.faces[f].nurbs.as_mut().unwrap() else { unreachable!() };
        let angular_u = homogeneous.len() == 9;
        // Geometric progression within each of two quadratic spans is a fractional-linear
        // change of parameter: same circular loci, endpoints and seam, but wrong cell timing.
        for (angle, scale) in [(1, 2.0), (2, 4.0), (3, 2.0)] {
            for axial in 0..2 {
                let p = if angular_u { &mut homogeneous[angle][axial] } else { &mut homogeneous[axial][angle] };
                *p = p.map(|x| x * scale);
            }
        }
        record.validate_built().unwrap();
        assert!(super::source_band::atlas::pair(source.record(), side as u32, &record, f as u32).is_none());
    }

    #[test]
    fn section_clearance_proves_the_native_rectangle_on_both_solid_sides() {
        let (source, side, parts) = section_fixture();
        for part in parts {
            let id = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap() as u32;
            let (source, side, solid) = (source.record(), side as u32, part.record());
            let proof = super::source_band::section::clearance(source, side, solid, id).expect("contained native section");
            assert!(proof.lower_bound_for(source, side, solid, id).unwrap() > 0.0);
            assert!(proof.lower_bound_for(source, side, solid, id ^ 1).is_none());
            assert!(proof.lower_bound_for(source, side ^ 1, solid, id).is_none());
            assert!(proof.lower_bound_for(&source.clone(), side, solid, id).is_none());
            assert!(proof.lower_bound_for(source, side, &solid.clone(), id).is_none());
        }
    }

    #[test]
    fn section_clearance_refuses_an_outside_section_and_uncertain_rim_contact() {
        for [lo, hi] in [[22.0, 25.0], [17.0, 20.0]] {
            let (source, side, parts) = section_fixture_at(lo, hi);
            for part in parts {
                let id = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap() as u32;
                assert!(super::source_band::atlas::pair(source.record(), side as u32, part.record(), id).is_some());
                assert!(super::source_band::section::clearance(source.record(), side as u32, part.record(), id).is_none());
            }
        }
    }

    #[test]
    fn section_clearance_refuses_the_opposite_loop_orientation_on_the_same_atlas() {
        let (source, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let id = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap() as u32;
        let mut record = part.record().clone();
        reverse_trim_orientation(&mut record, id);
        assert!(super::source_band::atlas::pair(source.record(), side as u32, &record, id).is_some());
        assert!(super::source_band::section::clearance(source.record(), side as u32, &record, id).is_none());
    }

    #[test]
    fn section_clearance_over_an_entire_interval_refuses_seam_uncertainty_and_long_complement() {
        use super::source_band::{atlas, section};
        let (source, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let id = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap();
        let (source, generated) = (source.record(), part.record());
        let pair = atlas::pair(source, side as u32, generated, id as u32).unwrap();
        let [a, b, _, d, e] = pair.generated.angular_knots;
        let near = a + (b - a) / 8.0;
        let middle = a + (b - a) / 4.0;
        let [v0, v1] = generated.faces[id].domain[1 - pair.generated.angular_axis];
        let heights = [[v0; 2], [v1; 2]];
        let check = |lo, hi| section::test_margins(source, side as u32, generated, id as u32, [[lo; 2], [hi; 2]], heights);
        assert!(check(near, middle).is_some());
        assert!(check(a, middle).is_none());
        assert!(check(a.next_up(), middle).is_none());
        assert!(check(near, e - (e - d) / 8.0).is_none());
    }

    #[test]
    fn section_clearance_must_prove_even_one_retimed_edge() {
        let (source, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let id = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap() as u32;
        let mut record = part.record().clone();
        let [brep::Loop::Edges { edges }] = record.faces[id as usize].loops.as_mut_slice() else { unreachable!() };
        let knots = edges
            .iter_mut()
            .find_map(|u| match &mut u.pcurve {
                brep::Curve2::Spline { knots, points } if points.len() == 13 => Some(knots),
                _ => None,
            })
            .unwrap();
        let moved = knots[4] + (knots[7] - knots[4]) / 4.0;
        knots[4..7].fill(moved);
        assert!(super::source_band::atlas::pair(source.record(), side as u32, &record, id).is_some());
        assert!(super::source_band::section::clearance(source.record(), side as u32, &record, id).is_none());
    }

    #[test]
    fn section_clearance_rejects_an_interior_crossing_with_the_same_join_endpoints() {
        use super::source_band::{atlas, section};
        let (source, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let id = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap() as u32;
        let mut record = part.record().clone();
        let (source, side) = (source.record(), side as u32);
        let angular = atlas::pair(source, side, &record, id).unwrap().generated.angular_axis;
        let axial = 1 - angular;
        let uses = trim_uses(&mut record, id);
        let generator = uses
            .iter()
            .filter_map(|u| match &u.pcurve {
                brep::Curve2::Spline { points, .. } if points.len() == 2 => Some([points[0][angular], points[0][axial].min(points[1][axial])]),
                _ => None,
            })
            .min_by(|a, b| a[0].total_cmp(&b[0]))
            .unwrap();
        let corner = uses
            .iter()
            .enumerate()
            .filter_map(|(i, u)| match &u.pcurve {
                brep::Curve2::Spline { points, .. } if points.len() == 13 => Some((i, points[0][axial])),
                _ => None,
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
            .0;
        let brep::Curve2::Spline { points, .. } = &mut uses[corner].pcurve else { unreachable!() };
        let first = points[0][angular] < points[12][angular];
        let index = |i| if first { i } else { 12 - i };
        points[index(0)][angular] = generator[0] - 1e-7;
        for i in 0..4 {
            points[index(i)][axial] = generator[1];
        }
        assert!(points[index(3)][angular] > generator[0]);
        assert!(section::clearance(source, side, &record, id).is_some(), "collinear tail and return connector cancel");

        let brep::Curve2::Spline { points, .. } = &mut trim_uses(&mut record, id)[corner].pcurve else { unreachable!() };
        // Only one interior axial coefficient changes. At the unique crossing of
        // the generator angle the Bernstein basis for this coefficient is positive.
        // The curve crosses the generator interior, not its joined endpoint.
        points[index(1)][axial] += 1e-8;
        assert!(section::clearance(source, side, &record, id).is_none(), "noncollinear interior crossing");
    }

    #[test]
    fn section_clearance_refuses_a_one_ulp_interior_terminal_crossing() {
        use super::source_band::{atlas, section};
        let (source, side, mut parts) = section_fixture();
        let part = parts.pop().unwrap();
        let id = part.history().unwrap().faces.iter().position(|f| f.origins.is_empty()).unwrap() as u32;
        let mut record = part.record().clone();
        let (source, side) = (source.record(), side as u32);
        let angular = atlas::pair(source, side, &record, id).unwrap().generated.angular_axis;
        let axial = 1 - angular;
        let uses = trim_uses(&mut record, id);
        let generator = uses
            .iter()
            .filter_map(|u| match &u.pcurve {
                brep::Curve2::Spline { points, .. } if points.len() == 2 => Some([points[0][angular], points[0][axial].min(points[1][axial])]),
                _ => None,
            })
            .min_by(|a, b| a[0].total_cmp(&b[0]))
            .unwrap();
        let corner = uses
            .iter()
            .enumerate()
            .filter_map(|(i, u)| match &u.pcurve {
                brep::Curve2::Spline { points, .. } if points.len() == 13 => Some((i, points[0][axial])),
                _ => None,
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
            .0;
        let brep::Curve2::Spline { points, .. } = &mut uses[corner].pcurve else { unreachable!() };
        let first = points[0][angular] < points[12][angular];
        let index = |i| if first { i } else { 12 - i };
        points[index(0)][angular] = generator[0] - 1e-7;
        for i in 0..4 {
            points[index(i)][axial] = generator[1];
        }
        assert!(section::clearance(source, side, &record, id).is_some(), "collinear tail and return connector cancel");

        let brep::Curve2::Spline { points, .. } = &mut trim_uses(&mut record, id)[corner].pcurve else { unreachable!() };
        // One interior control moves by a single stored ULP. At the unique interior
        // crossing of the generator angle its Bernstein weight is positive, so the
        // arc crosses inside the generator, above the joined bottom endpoint.
        let old = points[index(1)][axial];
        points[index(1)][axial] = old.next_up();
        assert_eq!(points[index(0)][axial], generator[1]);
        assert_eq!(points[index(3)][axial], generator[1]);
        assert!(section::clearance(source, side, &record, id).is_none(), "one-ULP noncollinear interior crossing");
    }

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

    #[test]
    fn a_tool_that_misses_is_an_error() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pl = Plane::new(Vec3::new(50.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        assert!(split_faces(&b, &[0], &SplitTool::Plane(pl)).is_err());
        assert!(split_faces(&b, &[99], &SplitTool::Plane(Plane::XY)).is_err());
    }
}
