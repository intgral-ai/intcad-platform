use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use super::{
    I, Surface,
    orientation::{SectionGapError, test_collars},
    section,
};
use crate::{
    Body, BoolOp,
    history::{BodyHistory, Change, FaceOrigin, FaceProv, History},
    splitface::{
        SplitTool,
        clip_prism::{SelectionError, select_retained},
        split_body,
    },
    trim_prism_to_cylindrical_face,
};

/// Test-only mutation of the actual retained solid's planar mate. It replaces
/// no production predicate and is applied only to the split result produced by
/// the real native `split_body` inside the public entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PlanarMateEdit {
    OverBudget,
    OneUp,
    OneDown,
    WrongDirection,
}

std::thread_local! {
    static EDIT_PLANAR_MATE: std::cell::Cell<Option<PlanarMateEdit>> = const { std::cell::Cell::new(None) };
}

pub(in crate::splitface) fn inject_planar_mate(prism: &Body, start: usize, far: usize, mut parts: Vec<Body>) -> Vec<Body> {
    use solidcore_record::brep::{Curve, Curve2, Loop};

    let Some(edit) = EDIT_PLANAR_MATE.with(|slot| slot.replace(None)) else { return parts };
    let (part_index, cap, section_id) = select_retained(prism, start, far, &parts).unwrap();
    let original = &parts[part_index];
    let record = original.record();
    let history = original.history().unwrap();
    history.check(original, &[prism]).unwrap();
    assert!(matches!(record.faces[section_id].surface, Surface::Cylinder { .. }));
    let (edge_id, mate, start_xyz, end_xyz) = record
        .edges
        .iter()
        .enumerate()
        .find_map(|(id, edge)| {
            let [a, b] = edge.uses.as_slice() else { return None };
            let mate = if a.face as usize == section_id {
                b
            } else if b.face as usize == section_id {
                a
            } else {
                return None;
            };
            let face = &record.faces[mate.face as usize];
            let Curve::Line { start, end } = *edge.parameters() else { return None };
            let [lo, hi] = edge.interval;
            let Loop::Edges { edges } = &face.loops[mate.r#loop as usize] else { return None };
            let Curve2::Spline { knots, points } = &edges[mate.position as usize].pcurve else { return None };
            ((mate.face as usize != cap)
                && matches!(face.parameters(), Surface::Plane { .. })
                && start[0..2] == end[0..2]
                && start[2] != end[2]
                && [lo, hi] == [0.0, 1.0]
                && knots == &[lo, lo, hi, hi]
                && points.len() == 2)
                .then_some((id, *mate, start, end))
        })
        .expect("actual planar mate of a vertical generated line, with affine UV trim");
    let edge = &record.edges[edge_id];
    let budget = record.tolerance.min(edge.tolerance);
    let face_id = mate.face as usize;
    let domain = record.faces[face_id].domain;
    let Surface::Plane { origin, u_axis, v_axis } = *record.faces[face_id].parameters() else { unreachable!() };
    let mut edited = record.clone();
    let Loop::Edges { edges } = &mut edited.faces[face_id].loops[mate.r#loop as usize] else { unreachable!() };
    let Curve2::Spline { points, .. } = &mut edges[mate.position as usize].pcurve else { unreachable!() };
    let original_points = points.clone();
    // Both curves are affine and clamped on [0, 1]. Direct interval arithmetic
    // at t=1/2 is a test-only witness, not a selector predicate.
    let residual = |p: [f64; 2], q: [f64; 2]| {
        let mid = |a, b| I::point(a).add(I::point(b)).unwrap().mul(I::point(0.5)).unwrap();
        let [u, v] = [mid(p[0], q[0]), mid(p[1], q[1])];
        std::array::from_fn::<_, 3, _>(|i| {
            I::point(origin[i])
                .add(u.mul(I::point(u_axis[i])).unwrap())
                .unwrap()
                .add(v.mul(I::point(v_axis[i])).unwrap())
                .unwrap()
                .sub(mid(start_xyz[i], end_xyz[i]))
                .unwrap()
        })
    };
    let clean_upper: f64 = residual(original_points[0], original_points[1]).iter().map(|r| r.abs_upper()).sum();
    assert!(clean_upper < budget, "original midpoint residual {clean_upper:e} vs {budget:e}");
    match edit {
        PlanarMateEdit::OverBudget => {
            let [lo, hi] = domain[0];
            let old_u = original_points[0][0];
            points[0][0] = if old_u <= lo.midpoint(hi) { old_u.midpoint(hi) } else { old_u.midpoint(lo) };
        }
        PlanarMateEdit::OneUp => points[0][0] = points[0][0].next_up(),
        PlanarMateEdit::OneDown => points[0][0] = points[0][0].next_down(),
        PlanarMateEdit::WrongDirection => points.swap(0, 1),
    }
    let bad_lower = residual(points[0], points[1]).iter().map(|r| r.lo.max(-r.hi)).fold(0.0, f64::max);
    let mut restored = edited.clone();
    let Loop::Edges { edges } = &mut restored.faces[face_id].loops[mate.r#loop as usize] else { unreachable!() };
    let Curve2::Spline { points, .. } = &mut edges[mate.position as usize].pcurve else { unreachable!() };
    *points = original_points.clone();
    assert_eq!(&restored, record, "only the planar UV trim may differ");
    let bad = Body::from_record(edited.clone()).expect("edited record remains structurally valid in original order");
    assert_eq!(bad.record(), &edited);
    let bad = bad.with_checked_history(Some(history.clone()), &crate::record::counts(&[prism]));
    assert_eq!(bad.history(), Some(history));
    bad.history().unwrap().check(&bad, &[prism]).unwrap();
    use solidcraft_smlib::CheckLevel::All;
    let clean_check = original.smlib().unwrap().check(All).unwrap();
    let bad_check = bad.smlib().unwrap().check(All).unwrap();
    assert!(clean_check.is_valid());
    assert_eq!(bad_check, clean_check, "the edit must not change native All");
    eprintln!(
        "verified {edit:?}: part={part_index} start={start} far={far} retained_cap={cap} section={section_id} edge={edge_id} mate={mate:?}; \
         active={:?} endpoints={start_xyz:?}..{end_xyz:?}; t=0.5 clean <= {clean_upper:e} mm, edited >= {bad_lower:e} mm, budget {budget:e} mm \
         (record={:e} edge={:e}); structure and history unchanged, native All unchanged: {} failures",
        edge.interval, record.tolerance, edge.tolerance, bad_check.failures,
    );
    parts[part_index] = bad;
    parts
}

fn inject(edit: PlanarMateEdit) {
    EDIT_PLANAR_MATE.with(|slot| slot.set(Some(edit)));
}

#[test]
fn native_selector_refuses_over_budget_planar_mate_trim() {
    let c = case();
    let [start, far] = c.caps;
    trim_prism_to_cylindrical_face(&c.prism, start, far, &c.tube, c.source).expect("unchanged public selector control");
    eprintln!("public clean control accepted; selected Tube face={}", c.source);
    inject(PlanarMateEdit::OverBudget);
    let result = trim_prism_to_cylindrical_face(&c.prism, start, far, &c.tube, c.source);
    assert!(EDIT_PLANAR_MATE.with(|slot| slot.get()).is_none(), "must reach injection after the actual native split");
    assert!(result.is_err(), "the selector accepted an over-budget planar mate trim");
}

#[test]
fn native_selector_accepts_one_ulp_and_refuses_a_wrong_directed_planar_mate() {
    let c = case();
    let [start, far] = c.caps;
    for edit in [PlanarMateEdit::OneUp, PlanarMateEdit::OneDown] {
        inject(edit);
        trim_prism_to_cylindrical_face(&c.prism, start, far, &c.tube, c.source)
            .unwrap_or_else(|e| panic!("{edit:?} one-ULP planar CV must stay inside the original budget: {e}"));
    }
    inject(PlanarMateEdit::WrongDirection);
    let result = trim_prism_to_cylindrical_face(&c.prism, start, far, &c.tube, c.source);
    assert!(EDIT_PLANAR_MATE.with(|slot| slot.get()).is_none(), "must reach injection after the actual native split");
    assert!(result.is_err(), "the selector accepted a reversed planar mate trim");
}

struct Case {
    prism: Body,
    tube: Body,
    source: usize,
    caps: [usize; 2],
    parts: Vec<Body>,
}

fn stock(lo: f64, hi: f64, [bottom, top]: [f64; 2]) -> (Body, [usize; 2]) {
    let plane = Plane { origin: Vec3::new(0.0, hi, 0.0), x: Vec3::X, y: Vec3::Z };
    let region =
        Region2 { outer: Loop2::polygon(&[Vec2::new(1.0, bottom), Vec2::new(5.0, bottom), Vec2::new(5.0, top), Vec2::new(1.0, top)]), holes: vec![] };
    let prism = crate::extrude_planar_regions(&plane, &[region], 0.0, hi - lo).unwrap();
    let caps = [lo, hi].map(|y| {
        let mut faces = prism.record().faces.iter().enumerate().filter(
            |(_, f)| matches!(f.parameters(), Surface::Plane { origin, u_axis, v_axis } if origin[1] == y && u_axis[1] == 0.0 && v_axis[1] == 0.0),
        );
        let (id, _) = faces.next().unwrap();
        assert!(faces.next().is_none());
        id
    });
    (prism, caps)
}

fn case() -> Case {
    let outer = crate::cylinder(Vec3::new(3.0, -2.0, 4.0), Vec3::Z, 13.0, 16.0).unwrap();
    let profile = Region2 { outer: Loop2::circle(Vec2::new(3.0, -2.0), 9.0), holes: vec![] };
    let bore = crate::extrude_planar_regions(&Plane::XY, &[profile], 4.0, 20.0).unwrap();
    let tube = crate::boolean(&outer, &bore, BoolOp::Cut).unwrap().unwrap();
    let tube = crate::decode_native_body(&crate::encode_native_body(&tube).unwrap()).unwrap();
    let source = tube
        .record()
        .faces
        .iter()
        .enumerate()
        .filter_map(|(i, f)| match f.surface {
            Surface::Cylinder { radius, .. } => Some((i, radius)),
            _ => None,
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
        .0;
    let (prism, caps) = stock(-17.0, -13.0, [7.0, 10.0]);
    let parts = split_body(&prism, &SplitTool::Face { body: &tube, face: source }).unwrap();
    assert_eq!(parts.len(), 2);
    Case { prism, tube, source, caps, parts }
}

fn owns(h: &History, id: usize) -> Vec<usize> {
    h.faces.iter().enumerate().filter_map(|(i, f)| f.origins.contains(&FaceOrigin::Face { operand: 0, face: id }).then_some(i)).collect()
}

fn generated(h: &History) -> Vec<usize> {
    h.faces.iter().enumerate().filter_map(|(i, f)| (f.change == Change::Generated && f.origins.is_empty()).then_some(i)).collect()
}

fn owned(c: &Case) -> (&Body, usize, usize) {
    let [start, far] = c.caps;
    let (i, cap, section) = select_retained(&c.prism, start, far, &c.parts).unwrap();
    (&c.parts[i], cap, section)
}

// Isolate selection policy with synthetic but count-checked lineage on the
// otherwise unchanged native body. This is not a source of production history.
fn relabel(c: &Case, part: &Body, at: usize, prov: FaceProv) -> Body {
    let mut h = part.history().unwrap().clone();
    h.faces[at] = prov;
    h.check(part, &[&c.prism]).unwrap();
    let part = part.clone().with_checked_history(Some(h), &crate::record::counts(&[&c.prism]));
    part.history().unwrap().check(&part, &[&c.prism]).unwrap();
    part
}

fn inherited(id: usize) -> FaceProv {
    FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: id }], change: Change::Modified }
}

#[test]
fn generated_native_parts_in_both_travel_directions() {
    let c = case();
    for [start, far] in [c.caps, [c.caps[1], c.caps[0]]] {
        let part = trim_prism_to_cylindrical_face(&c.prism, start, far, &c.tube, c.source).unwrap();
        let h = part.history().unwrap();
        h.check(&part, &[&c.prism]).unwrap();
        let [cap] = owns(h, start).try_into().unwrap();
        assert_eq!(h.faces[cap].change, Change::Kept);
        assert!(owns(h, far).is_empty());
        let [section] = generated(h).try_into().unwrap();
        assert!(matches!(part.record().faces[section].surface, Surface::Cylinder { .. }));
    }
}

#[test]
fn reports_an_unsplit_native_miss() {
    let c = case();
    let (stock, [start, far]) = stock(-30.0, -25.0, [7.0, 10.0]);
    let parts = split_body(&stock, &SplitTool::Face { body: &c.tube, face: c.source }).unwrap();
    assert_eq!(parts.len(), 1);
    assert!(generated(parts[0].history().unwrap()).is_empty());
    assert_eq!(select_retained(&stock, start, far, &parts), Err(SelectionError::Unsplit));
}

#[test]
fn refuses_missing_start_owner() {
    let c = case();
    let [start, far] = c.caps;
    let (part, cap, _) = owned(&c);
    let side = (0..c.prism.face_count()).find(|f| *f != start && *f != far).unwrap();
    let no_owner = relabel(&c, part, cap, inherited(side));
    assert_eq!(select_retained(&c.prism, start, far, &[no_owner]), Err(SelectionError::MissingStart));
}

#[test]
fn counts_start_owners_before_filtering_far() {
    let c = case();
    let [start, far] = c.caps;
    let (part, cap, section) = owned(&c);
    let side = (0..part.face_count()).find(|f| *f != cap && *f != section).unwrap();
    let both = relabel(&c, part, side, inherited(far));
    let parts = [both, part.clone()];
    assert!(parts.iter().all(|p| owns(p.history().unwrap(), start).len() == 1));
    assert_eq!(parts.iter().filter(|p| owns(p.history().unwrap(), far).is_empty()).count(), 1);
    assert_eq!(select_retained(&c.prism, start, far, &parts), Err(SelectionError::AmbiguousStart));
}

#[test]
fn refuses_far_on_the_only_start_owner() {
    let c = case();
    let [start, far] = c.caps;
    let (part, cap, section) = owned(&c);
    let side = (0..part.face_count()).find(|f| *f != cap && *f != section).unwrap();
    let both = relabel(&c, part, side, inherited(far));
    assert_eq!(owns(both.history().unwrap(), start), vec![cap]);
    assert_eq!(owns(both.history().unwrap(), far), vec![side]);
    assert_eq!(select_retained(&c.prism, start, far, &[both]), Err(SelectionError::FarRetained));
}

#[test]
fn requires_exactly_one_generated_face() {
    let c = case();
    let [start, far] = c.caps;
    let (part, cap, section) = owned(&c);
    let side = (0..part.face_count()).find(|f| *f != cap && *f != section).unwrap();
    let part = relabel(&c, part, side, FaceProv { origins: vec![], change: Change::Generated });
    assert_eq!(generated(part.history().unwrap()).len(), 2);
    assert_eq!(select_retained(&c.prism, start, far, &[part]), Err(SelectionError::SectionCount));
}

#[test]
fn requires_a_strict_world_z_gap_at_both_ends() {
    let c = case();
    let (part, _, id) = owned(&c);
    let z = section::restricted_hull(part.record(), id as u32).unwrap()[2];
    // Use the actual section enclosure (including its edge and join allowances).
    // Synthetic collar intervals make equality and one-ULP penetration exact.
    let separated = [I { lo: z.lo - 2.0, hi: z.lo - 1.0 }, I { lo: z.hi + 1.0, hi: z.hi + 2.0 }];
    let check =
        |bounds| test_collars(c.tube.record(), c.source as u32, bounds).require_gap(c.tube.record(), c.source as u32, part.record(), id as u32);
    assert_eq!(check(separated), Ok(()));
    for bounds in [
        [I { hi: z.lo, ..separated[0] }, separated[1]],
        [I { hi: z.lo.next_up(), ..separated[0] }, separated[1]],
        [separated[0], I { lo: z.hi, ..separated[1] }],
        [separated[0], I { lo: z.hi.next_down(), ..separated[1] }],
    ] {
        assert_eq!(check(bounds), Err(SectionGapError::CollarContact));
    }
}

#[test]
fn native_entry_refuses_section_contact_and_overlap_with_source_collars() {
    let c = case();
    // The generated source Tube ends at Z=4 and Z=20. These prisms
    // reach the lower collar, the upper collar, and extend beyond it.
    for heights in [[4.0, 7.0], [17.0, 20.0], [17.0, 21.0]] {
        let (prism, [start, far]) = stock(-17.0, -13.0, heights);
        let result = trim_prism_to_cylindrical_face(&prism, start, far, &c.tube, c.source);
        assert!(
            matches!(&result, Err(crate::KernelError::Failed(detail)) if detail.ends_with("section versus Tube collars: CollarContact")),
            "{heights:?}: {result:?}"
        );
    }
}

#[test]
fn refuses_source_record_or_selected_face_substitution() {
    let c = case();
    let (part, _, id) = owned(&c);
    let record = c.tube.record();
    let copy = record.clone();
    let other = record.faces.iter().enumerate().find(|(i, f)| *i != c.source && matches!(f.surface, Surface::Cylinder { .. })).unwrap().0;
    let collar = super::orientation::selected_collars(record, c.source as u32).unwrap();
    assert_eq!(collar.require_gap(record, c.source as u32, part.record(), id as u32), Ok(()));
    assert_eq!(collar.require_gap(&copy, c.source as u32, part.record(), id as u32), Err(SectionGapError::WrongSource));
    assert_eq!(collar.require_gap(record, other as u32, part.record(), id as u32), Err(SectionGapError::WrongSource));
}

#[test]
fn joins_replay_exact_private_captures() {
    use solidcore_record::brep::{Brep, Curve, Curve2, Loop};

    let Ok(dir) = std::env::var("JOIN_REPLAY") else { return };
    let dir = std::path::PathBuf::from(dir);
    let mut directions = Vec::new();
    for name in ["case-start-y-19.json", "case-start-y-30.json"] {
        let data: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap();
        let prism: Brep = serde_json::from_value(data["prism_record"].clone()).unwrap();
        super::joins::prism_boundary(&prism).expect("original captured prism boundary");
        let start_y = data["start"][1].as_f64().unwrap();
        let mut cap = [None; 2];
        for (i, f) in prism.faces.iter().enumerate() {
            if let Surface::Plane { origin, u_axis, v_axis } = f.parameters() {
                if u_axis[1] == 0.0 && v_axis[1] == 0.0 {
                    assert!(cap[usize::from(origin[1] != start_y)].replace((i, origin[1])).is_none());
                }
            }
        }
        let [(start_id, _), (far_id, far_y)] = cap.map(Option::unwrap);
        let positive = far_y > start_y;
        directions.push(positive);
        let mut matched = 0;
        for p in data["split_parts"].as_array().unwrap() {
            let h = p["history"]["faces"].as_array().unwrap();
            let matches =
                |f: &serde_json::Value, id| f["origins"].as_array().unwrap().iter().any(|o| o["Face"]["operand"] == 0 && o["Face"]["face"] == id);
            let Some(start) = h.iter().position(|f| matches(f, start_id)) else { continue };
            assert!(!h.iter().any(|f| matches(f, far_id)));
            let mut generated = h.iter().enumerate().filter(|(_, f)| f["change"] == "Generated" && f["origins"].as_array().unwrap().is_empty());
            let (section, _) = generated.next().unwrap();
            assert!(generated.next().is_none());
            let (start, section) = (start as u32, section as u32);
            let record: Brep = serde_json::from_value(p["record"].clone()).unwrap();
            super::joins::retained_boundary(&record, start, section, positive).expect("captured retained joins");

            // The generated section's actual planar mate, mutated only in its UV
            // control, exactly as in the durable over-budget/wrong-direction tests.
            let mate = record
                .edges
                .iter()
                .enumerate()
                .find_map(|(id, edge)| {
                    let [a, b] = edge.uses.as_slice() else { return None };
                    let mate = if a.face == section {
                        b
                    } else if b.face == section {
                        a
                    } else {
                        return None;
                    };
                    let face = &record.faces[mate.face as usize];
                    let Curve::Line { .. } = edge.parameters() else { return None };
                    let [lo, hi] = edge.interval;
                    let Loop::Edges { edges } = &face.loops[mate.r#loop as usize] else { return None };
                    let Curve2::Spline { knots, points } = &edges[mate.position as usize].pcurve else { return None };
                    matches!(&face.surface, Surface::Plane { .. })
                        .then_some(())
                        .filter(|_| knots == &[lo, lo, hi, hi] && points.len() == 2)
                        .map(|_| (id, *mate, [lo, hi]))
                })
                .expect("captured planar mate of a generator");
            let (edge_id, mate, [lo, hi]) = mate;
            let mut edited = record.clone();
            let clean = {
                let Loop::Edges { edges } = &mut edited.faces[mate.face as usize].loops[mate.r#loop as usize] else { unreachable!() };
                let Curve2::Spline { points, .. } = &mut edges[mate.position as usize].pcurve else { unreachable!() };
                let clean = points.clone();
                points[0][0] = points[0][0].next_up();
                clean
            };
            super::joins::retained_boundary(&edited, start, section, positive).expect("one-ULP captured planar CV");
            {
                let Loop::Edges { edges } = &mut edited.faces[mate.face as usize].loops[mate.r#loop as usize] else { unreachable!() };
                let Curve2::Spline { points, .. } = &mut edges[mate.position as usize].pcurve else { unreachable!() };
                points[0][0] = if clean[0][0] <= lo.midpoint(hi) { clean[0][0].midpoint(hi) } else { clean[0][0].midpoint(lo) };
            }
            assert!(
                super::joins::retained_boundary(&edited, start, section, positive).is_err(),
                "{name} edge {edge_id} over-budget planar mate accepted"
            );
            {
                let Loop::Edges { edges } = &mut edited.faces[mate.face as usize].loops[mate.r#loop as usize] else { unreachable!() };
                let Curve2::Spline { points, .. } = &mut edges[mate.position as usize].pcurve else { unreachable!() };
                points.swap(0, 1);
            }
            assert!(
                super::joins::retained_boundary(&edited, start, section, positive).is_err(),
                "{name} edge {edge_id} reversed planar mate accepted"
            );
            eprintln!(
                "{name}: captured prism and retained joins accepted; retained cap F{start} section F{section} positive={positive}; one-ULP accepted, over-budget and reversed rejected"
            );
            matched += 1;
        }
        assert_eq!(matched, 1);
    }
    assert_ne!(directions[0], directions[1]);
}

#[test]
fn selected_collars_decline_a_tube_around_another_world_axis() {
    let outer = crate::cylinder(Vec3::ZERO, Vec3::X, 13.0, 16.0).unwrap();
    let bore = crate::cylinder(Vec3::new(-2.0, 0.0, 0.0), Vec3::X, 9.0, 20.0).unwrap();
    let tube = crate::boolean(&outer, &bore, BoolOp::Cut).unwrap().unwrap();
    let tube = crate::decode_native_body(&crate::encode_native_body(&tube).unwrap()).unwrap();
    let source = tube
        .record()
        .faces
        .iter()
        .enumerate()
        .filter_map(|(i, f)| match f.surface {
            Surface::Cylinder { radius, .. } => Some((i, radius)),
            _ => None,
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
        .0;
    assert!(
        matches!(super::orientation::selected_collars(tube.record(), source as u32), Err(super::orientation::TubeOrientationError::Unsupported(_))),
        "a non-world-Z band must not be certified by the world-Z collar witness"
    );
}
