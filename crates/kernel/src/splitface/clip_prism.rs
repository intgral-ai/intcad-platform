//! One native prism split against an actual selected, bounded Tube band.

use solidcore_record::brep::{Brep, Curve, Face, Loop, Surface};

use super::{
    SplitTool, failed,
    source_band::{joins, orientation, prism_orientation, section},
    split_body,
};
use crate::{
    Body, Result,
    history::{BodyHistory, Change, FaceOrigin},
};

const OP: &str = "trim prism to cylindrical face";

/// Clip an original rectangular prism to the actual selected band of a supported
/// world-Z Tube. `start` and `far` are the original prism's construction cap
/// indices (not cap positions guessed from the requested stop). They must be
/// opposing lateral caps of the validated native prism. The returned body is the
/// unique native split part inheriting the whole start, with history over
/// `[prism]` only. Unproved inputs, an unsplit body, ambiguous parts and a section
/// outside the selected trim or touching either Tube collar are errors.
pub fn trim_prism_to_cylindrical_face(prism: &Body, start: usize, far: usize, tube: &Body, source_face: usize) -> Result<Body> {
    let source_id = u32::try_from(source_face).map_err(|_| failed(OP, "invalid selected face ID"))?;
    let [Ok(a), Ok(b)] = [u32::try_from(start), u32::try_from(far)] else {
        return Err(failed(OP, "invalid original cap IDs"));
    };
    // Independent local join certificate for the original prism, the
    // boundary-validity precondition of the sign helper. Native `All` remains
    // an additional check, not its premise.
    joins::prism_boundary(prism.record()).map_err(|e| failed(OP, format!("original prism boundary: {e:?}")))?;
    prism_orientation::prism_start_outward(prism.record(), a, b).map_err(|e| failed(OP, format!("original prism: {e:?}")))?;
    let positive = lateral_travel(prism.record(), start, far).ok_or_else(|| failed(OP, "unproved signed lateral travel"))?;
    native_valid(prism, "original prism")?;
    let collars = orientation::selected_collars(tube.record(), source_id).map_err(|e| failed(OP, format!("selected Tube: {e:?}")))?;
    // `split_body` operates on this exact face of this body, not a carrier
    // copied into a helper body or a different wall picked from the split.
    let parts = split_body(prism, &SplitTool::Face { body: tube, face: source_face })?;
    #[cfg(test)]
    let parts = super::source_band::selector_tests::inject_planar_mate(prism, start, far, parts);
    let (index, cap, section) = select_retained(prism, start, far, &parts).map_err(|e| failed(OP, format!("native split selection: {e:?}")))?;
    let part = parts.get(index).ok_or_else(|| failed(OP, "selected part is missing"))?;
    if !inherited_boundary(prism, start, far, part, cap, section) {
        return Err(failed(OP, "retained start or lateral support differs from the original prism"));
    }
    let [Ok(cap), Ok(section_id)] = [u32::try_from(cap), u32::try_from(section)] else {
        return Err(failed(OP, "invalid retained face IDs"));
    };
    // The unsigned hull must fit strictly between both complete collar
    // envelopes even if the eventual raw-UV clearance would be positive.
    collars
        .require_gap(tube.record(), source_id, part.record(), section_id)
        .map_err(|e| failed(OP, format!("section versus Tube collars: {e:?}")))?;
    // Retained input is limited to the checked native split of the witnessed
    // prism, with the exact inherited supports and actual generated trim.
    joins::retained_boundary(part.record(), cap, section_id, positive).map_err(|e| failed(OP, format!("retained boundary: {e:?}")))?;
    prism_orientation::retained_start_outward(part.record(), cap, section_id, positive).map_err(|e| failed(OP, format!("retained shell: {e:?}")))?;
    native_valid(part, "retained solid")?;
    let clearance = section::clearance(tube.record(), source_id, part.record(), section_id)
        .and_then(|proof| proof.lower_bound_for(tube.record(), source_id, part.record(), section_id));
    if clearance.is_none() {
        return Err(failed(OP, "no strict clearance on the actual selected trim"));
    }
    parts.into_iter().nth(index).ok_or_else(|| failed(OP, "selected part is missing"))
}

fn native_valid(body: &Body, description: &str) -> Result<()> {
    let report = body.smlib()?.check(solidcraft_smlib::CheckLevel::All).map_err(|e| failed(OP, e))?;
    if !report.is_valid() {
        return Err(failed(OP, format!("{description}: {report}")));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SelectionError {
    UncheckedHistory,
    Unsplit,
    MissingStart,
    AmbiguousStart,
    FarRetained,
    StartNotKept,
    SectionCount,
}

/// Only for the checked native split results over the original prism.
/// The index is a part identity, not a side order or geometric guess.
pub(super) fn select_retained(prism: &Body, start: usize, far: usize, parts: &[Body]) -> std::result::Result<(usize, usize, usize), SelectionError> {
    use SelectionError::*;
    let has_origin = |origins: &[FaceOrigin], id| origins.contains(&FaceOrigin::Face { operand: 0, face: id });
    let generated = |f: &crate::history::FaceProv| f.change == Change::Generated && f.origins.is_empty();
    let histories = parts
        .iter()
        .map(|p| {
            let h = p.history().ok_or(UncheckedHistory)?;
            h.check(p, &[prism]).map_err(|_| UncheckedHistory)?;
            if !h.faces.iter().all(|f| {
                generated(f)
                    || (f.change != Change::Generated
                        && !f.origins.is_empty()
                        && f.origins.iter().all(|o| matches!(o, FaceOrigin::Face { operand: 0, .. })))
            }) {
                return Err(UncheckedHistory);
            }
            Ok(h)
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if let [part] = parts {
        // `split_body` returns a history-tagged clone of the original on a
        // miss, not a manufactured part with a generated section.
        if std::ptr::eq(prism.record(), part.record()) && !histories[0].faces.iter().any(generated) {
            return Err(Unsplit);
        }
    }
    let mut owners = histories.iter().enumerate().filter(|(_, h)| h.faces.iter().any(|f| has_origin(&f.origins, start)));
    let (index, h) = owners.next().ok_or(MissingStart)?;
    if owners.next().is_some() {
        return Err(AmbiguousStart);
    }
    if h.faces.iter().any(|f| has_origin(&f.origins, far)) {
        return Err(FarRetained);
    }
    let mut caps = h.faces.iter().enumerate().filter(|(_, f)| has_origin(&f.origins, start));
    let (cap, f) = caps.next().ok_or(StartNotKept)?;
    if caps.next().is_some() || f.change != Change::Kept || f.origins.as_slice() != [FaceOrigin::Face { operand: 0, face: start }] {
        return Err(StartNotKept);
    }
    let mut sections = h.faces.iter().enumerate().filter(|(_, f)| generated(f));
    let (section, _) = sections.next().ok_or(SectionCount)?;
    if sections.next().is_some() {
        return Err(SectionCount);
    }
    Ok((index, cap, section))
}

fn support(face: &Face) -> Option<(usize, f64)> {
    let Surface::Plane { origin, u_axis, v_axis } = face.parameters() else { return None };
    let mut normal_axes = (0..3).filter(|&i| u_axis[i] == 0.0 && v_axis[i] == 0.0);
    let axis = normal_axes.next()?;
    normal_axes.next().is_none().then_some((axis, origin[axis]))
}

// Called only after the two actual cap IDs have passed the original prism
// proof. The original ID determines start, not the relative plane coordinates.
fn lateral_travel(record: &Brep, start: usize, far: usize) -> Option<bool> {
    let (axis, a) = support(record.faces.get(start)?)?;
    let (other, b) = support(record.faces.get(far)?)?;
    (axis != 2 && other == axis && a != b).then_some(a < b)
}

fn inherited_boundary(prism: &Body, start: usize, far: usize, part: &Body, cap: usize, section: usize) -> bool {
    if prism.face_count() != 6 || part.face_count() != 6 {
        return false;
    }
    let Some(h) = part.history() else { return false };
    let mut seen = [false; 6];
    for (i, (f, provenance)) in part.record().faces.iter().zip(&h.faces).enumerate() {
        if i == section {
            continue;
        }
        let [FaceOrigin::Face { operand: 0, face }] = provenance.origins.as_slice() else { return false };
        if *face == far || (i == cap) != (*face == start) {
            return false;
        }
        let Some(source) = prism.record().faces.get(*face) else { return false };
        if std::mem::replace(&mut seen[*face], true) {
            return false;
        }
        let Some(plane) = support(source) else { return false };
        if support(f) != Some(plane) {
            return false;
        }
    }
    same_outline(prism.record(), start, part.record(), cap).unwrap_or(false)
}

fn same_outline(prism: &Brep, start: usize, part: &Brep, cap: usize) -> Option<bool> {
    fn lines(record: &Brep, face: usize) -> Option<[[[f64; 3]; 2]; 4]> {
        let [Loop::Edges { edges }] = record.faces.get(face)?.loops.as_slice() else { return None };
        let uses: &[_; 4] = edges.as_slice().try_into().ok()?;
        let mut result = [[[0.0; 3]; 2]; 4];
        for (ends, u) in result.iter_mut().zip(uses) {
            let edge = record.edges.get(u.edge as usize)?;
            let Curve::Line { start, end } = *edge.parameters() else { return None };
            if edge.interval != [0.0, 1.0] {
                return None;
            }
            *ends = [start, end];
        }
        Some(result)
    }
    // Physical segments, not pcurve byte equality: native re-export can
    // alter the UV chart and edge numbering while preserving the full cap.
    let a = lines(prism, start)?;
    let b = lines(part, cap)?;
    let mut matched = [false; 4];
    for [x, y] in a {
        let Some(i) = b.iter().enumerate().position(|(i, p)| !matched[i] && (*p == [x, y] || *p == [y, x])) else { return Some(false) };
        matched[i] = true;
    }
    Some(true)
}
