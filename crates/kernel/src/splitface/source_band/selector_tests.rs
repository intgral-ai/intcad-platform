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
