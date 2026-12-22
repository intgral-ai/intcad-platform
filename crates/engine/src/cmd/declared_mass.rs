//! A bought part's declared mass: what its supplier says it weighs, and where that value came
//! from. `component.mass.set` sets or clears it for a purchased component, a standard part (for
//! every definition of its size, kept by the design) or the design itself (used only where another
//! design links this one and buys it); `component.metadata` reads it back. Every mass reader weighs
//! by it through [`solidcraft_doc::declared_mass::Declarations`].

use serde_json::{Value, json};
use solidcraft_doc::declared_mass::{DeclaredMass, MAX_SOURCE_BYTES, StandardMass, usable_mass};
use solidcraft_doc::metadata::check_text;

use super::component_id;
use crate::params::bad;
use crate::schema::bom::{DECLARED_MASS_TEXT, DECLARED_SOURCE_TEXT, DeclaredMassReply, Definition};
use crate::{Result, Session};

/// `id`'s declared mass as `component.metadata` reads it: `{mass_g, source}`, or `null`.
pub(super) fn record_json(s: &Session, id: u64) -> Value {
    s.doc.saved_declared_mass(id).map_or(Value::Null, |m| json!({"mass_g": m.mass_g, "source": m.source}))
}

/// The value asked for: a mass and its source, or `None` to clear it.
fn asked(cmd: &str, p: &Value) -> Result<Option<DeclaredMass>> {
    let mass_g = match p.get("mass_g") {
        Some(Value::Null) => return Ok(None),
        Some(Value::Number(n)) => n.as_f64().filter(|m| usable_mass(*m)).ok_or_else(|| bad(cmd, DECLARED_MASS_TEXT))?,
        _ => return Err(bad(cmd, DECLARED_MASS_TEXT)),
    };
    let source = match p.get("source") {
        Some(Value::String(t)) if !t.trim().is_empty() && t.len() <= MAX_SOURCE_BYTES => t.trim().to_string(),
        _ => return Err(bad(cmd, DECLARED_SOURCE_TEXT)),
    };
    check_text("`source`", &source).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(Some(DeclaredMass { mass_g, source }))
}

/// A component linked to a design file, or inside one, takes its declared mass from that design.
fn not_linked(s: &Session, cmd: &str, id: u64) -> Result<()> {
    if id == 0 {
        return Ok(());
    }
    match s.doc.links.iter().find(|(linked, _)| s.doc.component_within(id, **linked)) {
        Some((_, link)) => Err(bad(
            cmd,
            format!(
                "the component's declared mass comes from its source design `{}`: change it there (component.mass.set with component 0 \
                 in that design), then component.update_links",
                link.path
            ),
        )),
        None => Ok(()),
    }
}

fn name_of(s: &Session, id: u64) -> String {
    if id == 0 { s.doc.name.clone() } else { s.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default() }
}

fn definition(s: &Session, id: u64) -> Definition {
    Definition { component: id, name: name_of(s, id) }
}

pub(super) fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.mass.set";
    let id = component_id(s, p, cmd)?;
    if id != 0 && !s.doc.components.iter().any(|c| c.id == id) {
        return Err(bad(cmd, format!("no component `{id}`")));
    }
    let value = asked(cmd, p)?;
    not_linked(s, cmd, id)?;
    if value.is_some() && id != 0 && !s.doc.bought(id) {
        return Err(bad(
            cmd,
            format!(
                "only bought parts take a declared mass: `{}` is made. Mark it purchased (component.metadata.set with bom_type \
                 purchased) or use a standard part (parts.insert); a made part weighs by its material (component.material.set)",
                name_of(s, id)
            ),
        ));
    }
    let part = s.doc.parts.get(&id).cloned();
    // A standard part's value is its size's: every definition of that size has it.
    let sharing: Vec<u64> = match &part {
        Some(p) => s.doc.parts.iter().filter(|(_, q)| *q == p).map(|(c, _)| *c).collect(),
        None => vec![id],
    };
    let mut changed = Vec::new();
    if s.doc.saved_declared_mass(id) != value {
        let d = s.doc_mut();
        match (&part, &value) {
            (Some(p), _) => {
                d.standard_masses.retain(|m| m.part != *p);
                if let Some(v) = &value {
                    d.standard_masses.push(StandardMass { part: p.clone(), mass_g: v.mass_g, source: v.source.clone() });
                }
            }
            (None, _) if id == 0 => d.declared_mass.clone_from(&value),
            (None, _) => {
                if let Some(c) = d.components.iter_mut().find(|c| c.id == id) {
                    c.declared_mass.clone_from(&value);
                }
            }
        }
        changed = sharing.iter().map(|c| definition(s, *c)).collect();
    }
    // Clearing a component's value clears those its bodies keep from a design no longer linked too.
    if value.is_none() && s.doc.features.iter().any(|f| !f.unlinked.is_empty()) {
        let mut next = (*s.doc).clone();
        let cleared = next.clear_kept_masses(id, &s.model.state());
        if !cleared.is_empty() {
            *s.doc_mut() = next;
            let more: Vec<_> = cleared.into_iter().filter(|c| !changed.iter().any(|d| d.component == *c)).collect();
            changed.extend(more.into_iter().map(|c| definition(s, c)));
        }
    }
    let mut warnings = Vec::new();
    if id == 0 && value.is_some() {
        warnings.push(
            "the design's own declared mass is not used in this design: it is what a design that links this one and buys it weighs it as".to_string(),
        );
    }
    // Other definitions with this part number and no declared mass are other parts: their rows split.
    let mut undeclared = Vec::new();
    let number = s.doc.components.iter().find(|c| c.id == id).and_then(|c| c.metadata.part_number()).filter(|n| !n.trim().is_empty());
    if let (Some(number), Some(_)) = (number, &value) {
        undeclared = s
            .doc
            .components
            .iter()
            .filter(|c| !sharing.contains(&c.id) && c.metadata.part_number() == Some(number) && s.doc.declaration(c.id).is_none())
            .map(|c| definition(s, c.id))
            .collect::<Vec<_>>();
        if !undeclared.is_empty() {
            let names: Vec<String> = undeclared.iter().map(|d| format!("`{}`", d.name)).collect();
            warnings.push(format!(
                "{} {} part number {number} without a declared mass: the bill of materials lists them as different parts until they have the \
                 same value",
                names.join(", "),
                if names.len() == 1 { "shares" } else { "share" }
            ));
        }
    }
    let out = DeclaredMassReply {
        component: id,
        name: name_of(s, id),
        mass_g: value.as_ref().map(|v| v.mass_g),
        source: value.map(|v| v.source),
        part: part.map(|p| json!(p)),
        changed,
        undeclared,
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(out).map_err(|e| bad(cmd, e.to_string()))
}
