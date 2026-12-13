//! A design material can name the stock grade a shop buys it as (`grade`, such as `6061-T6`),
//! where that grade came from (`grade_source`: `library`, the reviewed grade library, or `user`,
//! typed in by a person or an agent), the grade library's grade it was made from (`library`) and
//! the only processes that grade is made by (`processes`, such as `SLS` for a laser-sintering
//! powder). A material without them saves none of these keys, and an older design has none: its
//! materials have no grade, and its masses are unchanged. The last release refuses a design with
//! this change (the newer format number).
//!
//! A definition can also have a part material (`part_material`: a material's name, on a
//! component beside its `metadata`, and on the design for its own bodies), which its bodies are
//! made of unless a body has a material of its own (`materials`, which now overrides it). A
//! design without one saves no `part_material`. An older design with body materials is marked
//! (`legacy_body_materials`) as it is read: which definition owns a body is known only once the
//! design is evaluated, so the session that opens it then gives each definition (not linked to
//! another design) whose closed bodies all have one and the same material that material as its
//! part material and clears those bodies' own; a definition whose bodies differ, or some of which
//! have none, or one of whose bodies a configuration gives a material, keeps every body's own.
//! Masses and the configuration a design matches stay as they were.
//!
//! A bought definition can also carry a declared mass (`declared_mass`: `{mass_g, source}`, the
//! grams its supplier declares and where that value came from, on a component beside its
//! `part_material`); it is used while the component is `purchased`, and kept but not used while it
//! is made. A standard part's belongs to its size: the design keeps it in `standard_masses`
//! (`[{part: {family, size, length}, mass_g, source}]`) whether or not a part of that size is
//! placed. The design's own `declared_mass` is not used in the design: a design that links it
//! keeps it on the link (`links.<id>.declared_mass`) and uses it while it buys the linked
//! component, and each linked body keeps the source design's declaration that covers it there
//! (`inherited[slot].declared`: `{component, part?, mass_g, source, share, file?, contradicted?}`,
//! the bodies of one declared placement sharing one `share`; `file` is the design that declares it,
//! however many links below; `contradicted`, `{by, mass_g}`, is there when a design `by` between
//! that one and this declares the standard size at another value: the mass is then not known).
//! When the link is broken the component takes the link's `declared_mass` as its own, and the
//! Import keeps what its bodies carried (`unlinked`, on the feature: `[{declared?}]`, by the same
//! slots as `inherited`). A design without any saves none of these keys, and an older design has
//! none: its masses are unchanged, and opening it gives it none.

use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(design) = v.as_object_mut() else { return Ok(()) };
    if design.get("materials").and_then(Value::as_object).is_some_and(|materials| !materials.is_empty()) {
        design.insert("legacy_body_materials".into(), Value::Bool(true));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// Only an older design with body materials is marked; it reads back marked, and the mark is
    /// saved while it is set.
    #[test]
    fn an_older_design_with_body_materials_is_marked() {
        let mut v = json!({"materials": {"Body1": "Steel"}});
        super::step(&mut v).unwrap();
        assert_eq!(v["legacy_body_materials"], true);
        for unmarked in [json!({}), json!({"materials": {}}), json!({"materials": null})] {
            let mut v = unmarked.clone();
            super::step(&mut v).unwrap();
            assert_eq!(v, unmarked);
        }
        let mut doc = crate::Document::new("Old");
        doc.materials.insert("Body1".into(), "Steel".into());
        doc.legacy_body_materials = true;
        let read = crate::format::read(&doc.to_json()).unwrap();
        assert!(read.legacy_body_materials);
        assert!(!crate::Document::new("New").to_json().contains("legacy_body_materials"));
    }
}
