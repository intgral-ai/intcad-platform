//! A definition's part material: what its bodies are made of unless a body has a material of its
//! own (`material.assign`, which wins). `component.material.set` sets or clears it for a
//! component or for the design's own bodies (component 0), `material.adopt_property` makes a
//! component's free property `material` it when that names a material exactly, and
//! `component.metadata` reads it. A design saved before parts had one gets one per part whose
//! closed bodies all share a material when it is first evaluated ([`Session::adopt_part_materials`]).
//! A design material saved as a grade of the grade library that this build's library does not
//! confirm opens as the user's grade ([`Session::review_library_grades`]).

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};
use solidcraft_doc::config::Column;
use solidcraft_doc::{DEFAULT_MATERIAL, GradeSource};

use super::component_id;
use crate::cmd::inspect::encloses_volume;
use crate::cmd::materials::{for_assignment, known};
use crate::params::bad;
use crate::schema::bom::{ACKNOWLEDGE_TEXT, OwnMaterial, PART_MATERIAL_TEXT, PartMaterial};
use crate::{Result, Session};

/// The free property that names what a part should be made of.
const MATERIAL_PROPERTY: &str = "material";

/// `acknowledge_reference`, as `material.assign` reads it.
fn acknowledged(cmd: &str, p: &Value) -> Result<bool> {
    match p.get("acknowledge_reference") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(acknowledged)) => Ok(*acknowledged),
        Some(_) => Err(bad(cmd, ACKNOWLEDGE_TEXT)),
    }
}

/// A component linked to a design file, or inside one, takes its material from that design.
fn not_linked(s: &Session, cmd: &str, id: u64) -> Result<()> {
    if id == 0 {
        return Ok(());
    }
    match s.doc.links.iter().find(|(linked, _)| s.doc.component_within(id, **linked)) {
        Some((_, link)) => Err(bad(
            cmd,
            format!(
                "the component's material comes from its source design `{}`: set the part material there, or give a body here a material of \
                 its own with material.assign",
                link.path
            ),
        )),
        None => Ok(()),
    }
}

/// The part material as saved for `id` (the design's for 0).
fn stored(s: &Session, id: u64) -> Option<&String> {
    if id == 0 { s.doc.part_material.as_ref() } else { s.doc.components.iter().find(|c| c.id == id).and_then(|c| c.part_material.as_ref()) }
}

/// Save `material` as `id`'s part material; only a real change touches the design (an undo
/// step, unsaved changes).
fn store(s: &mut Session, id: u64, material: Option<String>) {
    if stored(s, id) == material.as_ref() {
        return;
    }
    let d = s.doc_mut();
    if id == 0 {
        d.part_material = material;
    } else if let Some(c) = d.components.iter_mut().find(|c| c.id == id) {
        c.part_material = material;
    }
}

/// `id`'s part material as `component.metadata` reads it: its material, the material's grade and
/// where that came from, and its density; `null` without one.
pub(super) fn record_json(s: &Session, id: u64) -> Value {
    let Some(material) = s.doc.part_material(id) else { return Value::Null };
    let (grade, grade_source) = graded(s, material);
    json!({"material": material, "grade": grade, "grade_source": grade_source, "density_g_cm3": s.doc.material_density(material)})
}

/// A material's grade and where it came from, when it has one.
fn graded(s: &Session, material: &str) -> (Option<String>, Option<String>) {
    s.doc
        .user_material(material)
        .and_then(|m| m.graded())
        .map_or((None, None), |(grade, source)| (Some(grade.to_string()), Some(source.as_str().to_string())))
}

/// The reply of both commands: `id`'s part material and which of its bodies follow it.
fn reply(s: &Session, cmd: &str, id: u64, created: Option<Value>, property: Option<String>) -> Result<Value> {
    let name = if id == 0 { s.doc.name.clone() } else { s.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default() };
    let material = s.doc.part_material(id).map(str::to_owned);
    let (grade, grade_source) = material.as_deref().map_or((None, None), |m| graded(s, m));
    let density_g_cm3 = material.as_deref().and_then(|m| s.doc.material_density(m));
    let state = s.model.state();
    let owners = s.doc.model_body_components(&state);
    let mut seen = HashSet::new();
    let (mut following, mut own_material) = (Vec::new(), Vec::new());
    for (body, owner) in state.bodies.iter().zip(owners) {
        let body = body.definition_name();
        if owner != id || !seen.insert(body) {
            continue;
        }
        match s.doc.materials.get(body).and_then(|m| s.doc.usable_material(m)) {
            Some(material) => own_material.push(OwnMaterial { body: body.to_string(), material }),
            None => following.push(body.to_string()),
        }
    }
    let out = PartMaterial {
        component: id,
        name,
        material,
        grade,
        grade_source,
        density_g_cm3,
        created,
        following,
        own_material,
        removed_property: property.is_some().then(|| MATERIAL_PROPERTY.to_string()),
        property,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(out).map_err(|e| bad(cmd, e.to_string()))
}

pub(super) fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.material.set";
    let id = component_id(s, p, cmd)?;
    let material = match p.get("material") {
        Some(Value::String(m)) => Some(m.clone()),
        Some(Value::Null) => None,
        _ => return Err(bad(cmd, PART_MATERIAL_TEXT)),
    };
    let acknowledged = acknowledged(cmd, p)?;
    not_linked(s, cmd, id)?;
    let (material, created) = match material {
        Some(m) => {
            let (canonical, created) = for_assignment(s, cmd, &m, acknowledged)?;
            // Default is no material: the bodies have none to follow.
            ((!canonical.eq_ignore_ascii_case(DEFAULT_MATERIAL)).then_some(canonical), created)
        }
        None => (None, None),
    };
    store(s, id, material);
    reply(s, cmd, id, created, None)
}

/// The material free property text names exactly, in any case: a built-in material or one of the
/// design's by its name, then one of the design's by its grade (when only one has it), then a
/// grade of the grade library. Never a guess.
fn named(s: &Session, cmd: &str, text: &str) -> Result<String> {
    if let Some(m) = s.doc.material_name(text).filter(|m| !m.eq_ignore_ascii_case(DEFAULT_MATERIAL)) {
        return Ok(m);
    }
    let graded: Vec<&str> = s
        .doc
        .user_materials
        .iter()
        .filter(|m| m.grade.as_deref().is_some_and(|g| g.trim().eq_ignore_ascii_case(text)))
        .map(|m| m.name.as_str())
        .collect();
    match graded.as_slice() {
        [one] => return Ok((*one).to_string()),
        [] => {}
        many => {
            let names: Vec<String> = many.iter().map(|m| format!("`{m}`")).collect();
            return Err(bad(
                cmd,
                format!(
                    "the free property material `{text}` is the grade of the design materials {}: set the part material to one of them with \
                     component.material.set",
                    names.join(" and ")
                ),
            ));
        }
    }
    if known(s, cmd, text)? {
        return Ok(text.to_string());
    }
    Err(bad(
        cmd,
        format!(
            "the free property material `{text}` names no material: create it with material.create and a `grade` (or name a grade of the \
             grade library, material.list), or set the part material with component.material.set"
        ),
    ))
}

pub(super) fn adopt(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "material.adopt_property";
    let id = component_id(s, p, cmd)?;
    let acknowledged = acknowledged(cmd, p)?;
    if id == 0 {
        return Err(bad(cmd, "the design has no free properties: set its own bodies' part material with component.material.set (component 0)"));
    }
    not_linked(s, cmd, id)?;
    let c = s.doc.components.iter().find(|c| c.id == id).ok_or_else(|| bad(cmd, format!("no component `{id}`")))?;
    let property =
        c.properties.get(MATERIAL_PROPERTY).filter(|t| !t.trim().is_empty()).cloned().ok_or_else(|| {
            bad(cmd, format!("`{}` has no free property material to adopt: set its part material with component.material.set", c.name))
        })?;
    let name = named(s, cmd, property.trim())?;
    let (material, created) = for_assignment(s, cmd, &name, acknowledged)?;
    store(s, id, Some(material));
    // The property said what the part material now says: one place, in the same undo step.
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id) {
        c.properties.remove(MATERIAL_PROPERTY);
    }
    reply(s, cmd, id, created, Some(property))
}

/// What one definition's bodies tell about its part material, as an older design is opened.
#[derive(Default)]
struct Part {
    /// Its bodies, by definition name.
    bodies: HashSet<String>,
    /// Each closed body's own material (`None`: it has none).
    closed: Vec<Option<String>>,
    /// Whether a configuration changes a body's material, or a feature of it is suppressed,
    /// skipped or failed (bodies that would come back without the material the others share).
    varies: bool,
}

impl Session {
    /// A design material saved as the grade library's grade that this build's grade library does
    /// not confirm (no such grade, or another density or processes: a file edited by hand, or a
    /// grade the library has corrected since) is the user's grade from now on, with a note in the
    /// log, never an error: the bill of materials warns that it is not reviewed, and its saved
    /// values still count. Opening is no change: the result is the saved design. A design that
    /// links this one copies its materials from here, so it takes them as the user's too.
    pub(crate) fn review_library_grades(&mut self) {
        let mut unconfirmed = Vec::new();
        for (i, m) in self.doc.user_materials.iter().enumerate() {
            if m.grade_source != Some(GradeSource::Library) {
                continue;
            }
            match crate::cmd::libraries::library_confirms(m.grade.as_deref(), m.library.as_deref(), m.density, &m.processes) {
                Ok(true) => {}
                Ok(false) => unconfirmed.push(i),
                Err(e) => {
                    log::warn!("the grade library cannot be read, so the design's library grades are not checked: {e}");
                    return;
                }
            }
        }
        if unconfirmed.is_empty() {
            return;
        }
        let d = self.doc_mut();
        for i in unconfirmed {
            if let Some(m) = d.user_materials.get_mut(i) {
                log::warn!(
                    "material `{}`: this build's grade library does not confirm its grade `{}`, so the grade is the user's (not reviewed)",
                    m.name,
                    m.grade.as_deref().unwrap_or_default()
                );
                m.grade_source = Some(GradeSource::User);
            }
        }
        // No feature reads materials: every result stands for the changed design.
        let keep = self.model.results.len();
        self.model.refingerprint_shared(&self.doc, keep);
        self.forget_dirty_answer();
        self.saved = self.doc.clone();
    }

    /// Give an older design (saved before parts had a material of their own) a part material for
    /// each part, and the design's own bodies, whose closed bodies all have one and the same usable
    /// material of their own, and let those bodies follow it: their own assignments, the same
    /// material, are removed, so nothing weighs or looks different for them. A part whose bodies
    /// differ, or some have none, keeps each body's own, and so does a linked part (its material
    /// comes from its source design), a part a configuration changes a body's material of, and a
    /// part with a suppressed or failed feature. Opening is no change: the result is the saved
    /// design. A design opened with its timeline rolled back is left for a later opening.
    pub(crate) fn adopt_part_materials(&mut self) {
        if !self.doc.legacy_body_materials || self.doc.marker.is_some_and(|m| m < self.doc.features.len()) || self.model.is_stale() {
            return;
        }
        let state = self.model.state();
        let owners = self.doc.model_body_components(&state);
        let configured: HashSet<&str> = self
            .doc
            .configs
            .columns
            .iter()
            .filter_map(|c| match c {
                Column::Material(body) => Some(body.as_str()),
                _ => None,
            })
            .collect();
        let mut parts: BTreeMap<u64, Part> = BTreeMap::new();
        for (body, owner) in state.bodies.iter().zip(owners) {
            let name = body.definition_name();
            let part = parts.entry(owner).or_default();
            if !part.bodies.insert(name.to_string()) {
                continue;
            }
            part.varies |= configured.contains(name);
            if encloses_volume(&body.body) {
                part.closed.push(self.doc.materials.get(name).and_then(|m| self.doc.usable_material(m)));
            }
        }
        // Features that are off, or failed, now or in a configuration: their bodies are not here.
        let suppressible: HashSet<u64> =
            self.doc.configs.columns.iter().filter_map(|c| if let Column::Suppress(f) = c { Some(*f) } else { None }).collect();
        for (i, f) in self.doc.features.iter().enumerate() {
            let result = self.model.results.get(i).filter(|r| r.id == f.id).or_else(|| self.model.result(f.id));
            if f.suppressed || suppressible.contains(&f.id) || result.is_none_or(|r| r.skipped || r.error.is_some()) {
                parts.entry(f.component).or_default().varies = true;
            }
        }
        let mut adopted: Vec<(u64, String, Vec<String>)> = Vec::new();
        for (owner, part) in parts {
            let Some(Some(first)) = part.closed.first() else { continue };
            let linked = owner != 0 && self.doc.links.keys().any(|linked| self.doc.component_within(owner, *linked));
            let exists = owner == 0 || self.doc.components.iter().any(|c| c.id == owner);
            if part.varies || linked || !exists || stored(self, owner).is_some() || !part.closed.iter().all(|m| m.as_ref() == Some(first)) {
                continue;
            }
            let same: Vec<String> = part
                .bodies
                .into_iter()
                .filter(|b| self.doc.materials.get(b).and_then(|m| self.doc.usable_material(m)).as_ref() == Some(first))
                .collect();
            adopted.push((owner, first.clone(), same));
        }
        let d = self.doc_mut();
        d.legacy_body_materials = false;
        for (owner, material, same) in adopted {
            if owner == 0 {
                d.part_material = Some(material);
            } else if let Some(c) = d.components.iter_mut().find(|c| c.id == owner) {
                c.part_material = Some(material);
            }
            for body in same {
                d.materials.remove(&body);
            }
        }
        // No feature reads materials: every result stands for the changed design.
        let keep = self.model.results.len();
        self.model.refingerprint_shared(&self.doc, keep);
        self.forget_dirty_answer();
        self.saved = self.doc.clone();
    }
}
