use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn folder(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-relink-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn part(path: &Path, height: u32) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": height, "corner": [0,0,0]}));
    run(&mut s, "file.save", json!({"path": path}));
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

fn properties_part(path: &Path, material: &str, density: Option<f64>, color: [u8; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    if let Some(density) = density {
        s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
            name: material.into(),
            density,
            appearance: None,
            physical_card: None,
            ..Default::default()
        });
    }
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": material}));
    s.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom(color, 0.4));
    run(&mut s, "file.save", json!({"path": path}));
    s
}

fn assert_link_properties(s: &mut Session, component: u64, material: &str, mass: f64, color: [u8; 3]) {
    let p = run(s, "component.properties", json!({"component": component}));
    assert_eq!(p["bodies"][0]["material"], material, "{p}");
    assert!((p["total"]["mass_g"].as_f64().unwrap() - mass).abs() < 1e-6, "{p}");
    let state = s.model.state();
    let b = state.bodies.iter().find(|b| b.component == component).unwrap();
    let look = s.doc.model_body_look(b).unwrap();
    assert_eq!(look.color, color);
    assert!((s.doc.model_body_opacity(b) - 0.4).abs() < 1e-9);
}

#[test]
fn linked_design_properties_keep_material_and_appearance_after_insert_and_reload() {
    let dir = folder("properties-insert");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    // The assembly already owns this body name; properties must follow the new name.
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Cube"}));
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert_link_properties(&mut s, c, "Steel", 7.85, [12, 34, 56]);
    assert_eq!(s.doc.body_material("Cube"), "Default");
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    assert_link_properties(&mut cold, c, "Steel", 7.85, [12, 34, 56]);
    run(&mut cold, "component.insert_design", json!({"path": file, "reuse": true}));
    assert_eq!(cold.doc.links.len(), 1);
    assert_link_properties(&mut cold, c, "Steel", 7.85, [12, 34, 56]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_follow_source_only_edits_and_keep_local_overrides() {
    let dir = folder("properties-update");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Aluminum"}));
    part.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom([80, 90, 100], 0.4));
    run(&mut part, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"].as_array().unwrap().len(), 1);
    assert_link_properties(&mut s, c, "Aluminum", 2.7, [80, 90, 100]);
    run(&mut s, "edit.undo", json!({}));
    assert_link_properties(&mut s, c, "Steel", 7.85, [12, 34, 56]);
    run(&mut s, "edit.redo", json!({}));
    assert_link_properties(&mut s, c, "Aluminum", 2.7, [80, 90, 100]);
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "Brass"}));
    s.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom([1, 2, 3], 0.4));
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Steel"}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_link_properties(&mut s, c, "Brass", solidcraft_doc::material_density("Brass").unwrap(), [1, 2, 3]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_do_not_replace_conflicting_custom_materials() {
    let dir = folder("properties-custom");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Custom alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Custom alloy".into(),
        density: 9.0,
        appearance: None,
        physical_card: None,
        ..Default::default()
    });
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let p = run(&mut s, "component.properties", json!({"component": c}));
    let assigned = p["bodies"][0]["material"].as_str().unwrap();
    assert_ne!(assigned, "Custom alloy");
    assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.2).abs() < 1e-6, "{p}");
    assert_eq!(s.doc.material_density("Custom alloy"), Some(9.0));
    assert_eq!(s.doc.user_materials.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_keep_distinct_names_for_equal_material_properties() {
    let dir = folder("properties-equal-density");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Source alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Different alloy".into(),
        density: 4.2,
        appearance: None,
        physical_card: None,
        ..Default::default()
    });
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert_link_properties(&mut s, c, "Source alloy", 4.2, [12, 34, 56]);
    let count = s.doc.user_materials.len();
    for _ in 0..2 {
        assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"].as_array().unwrap().len(), 1);
        assert_eq!(s.doc.user_materials.len(), count);
    }
    assert_eq!(s.doc.user_material("Different alloy").unwrap().density, 4.2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reused_design_insertion_is_free_even_before_a_link_exists() {
    let dir = folder("reuse-grounding");
    let file = dir.join("part.solidcraft");
    part(&file, 30);
    let mut s = Session::default();
    for count in 1..=2 {
        let inserted = run(&mut s, "component.insert_design", json!({"path": file, "reuse": true}));
        let occurrence = inserted["occurrence"].as_u64().unwrap();
        assert!(!s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().grounded);
        assert_eq!(s.doc.links.len(), 1);
        assert_eq!(s.undo.len(), count, "each paste is one undo step");
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [10, 0, 0]}));
        run(&mut s, "edit.undo", json!({}));
    }
    let mut ordinary = Session::default();
    let inserted = run(&mut ordinary, "component.insert_design", json!({"path": file}));
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    assert!(ordinary.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().grounded);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reused_design_insertion_uses_the_requested_position_and_survives_undo_and_reopen() {
    let dir = folder("reuse-position");
    let file = dir.join("part.sc");
    part(&file, 30);
    for first_reuses in [false, true] {
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": file, "translate": [20, 0, 0], "reuse": first_reuses}));
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let second = run(&mut s, "component.insert_design", json!({"path": file, "translate": [40, 5, 7], "reuse": true}));
        assert_eq!(first["component"], second["component"]);
        assert_eq!(s.doc.links.len(), 1);
        assert_eq!(s.doc.features.len(), 1);
        assert_eq!(s.undo.len(), undo + 1);
        let occurrence = second["occurrence"].as_u64().unwrap();
        assert_linked_bounds(&mut s, occurrence, [40.0, 5.0, 7.0], [50.0, 25.0, 37.0]);
        assert_linked_bounds(&mut s, first["occurrence"].as_u64().unwrap(), [20.0, 0.0, 0.0], [30.0, 20.0, 30.0]);
        assert!(!s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().grounded);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        assert_linked_bounds(&mut s, occurrence, [40.0, 5.0, 7.0], [50.0, 25.0, 37.0]);
        let assembly = dir.join("assembly.sc");
        run(&mut s, "file.save", json!({"path": assembly}));
        let mut cold = Session::default();
        run(&mut cold, "doc.open", json!({"path": assembly}));
        assert_linked_bounds(&mut cold, occurrence, [40.0, 5.0, 7.0], [50.0, 25.0, 37.0]);
        let at_origin = run(&mut cold, "component.insert_design", json!({"path": file, "reuse": true}))["occurrence"].as_u64().unwrap();
        assert_linked_bounds(&mut cold, at_origin, [0.0, 0.0, 0.0], [10.0, 20.0, 30.0]);
    }
    let _ = std::fs::remove_dir_all(dir);
}

fn assert_linked_bounds(s: &mut Session, occurrence: u64, min: [f64; 3], max: [f64; 3]) {
    let p = run(s, "occurrence.properties", json!({"occurrence": occurrence}));
    assert_eq!(p["body_count"], 1);
    assert!((p["total"]["volume_mm3"].as_f64().unwrap() - 6000.0).abs() < 1e-6, "{p}");
    for (key, expected) in [("min", min), ("max", max)] {
        for (axis, expected) in expected.into_iter().enumerate() {
            assert!((p["total"]["bbox"][key][axis].as_f64().unwrap() - expected).abs() < 1e-6, "{key}[{axis}] != {expected}: {p}");
        }
    }
}

#[test]
fn reused_design_insertion_ignores_existing_moves_and_uses_the_destination_parent() {
    let dir = folder("reuse-parent");
    let file = dir.join("part.sc");
    part(&file, 30);
    for capture in [false, true] {
        let mut s = Session::default();
        let first = run(&mut s, "component.insert_design", json!({"path": file, "translate": [20, 0, 0]}));
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence": first["occurrence"], "translate": [0, 10, 0], "axis": [0, 0, 1], "angle": "90 deg", "capture": capture, "move_grounded": true}),
        );
        let original = s.doc.occurrences.clone();
        let pending = s.pending_moves.clone();
        let parent = run(&mut s, "component.create", json!({"name": "Parent", "activate": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": parent["occurrence"], "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        for explicit_parent in [true, false] {
            let mut params = json!({"path": file, "translate": [40, 5, 7], "reuse": true});
            if explicit_parent {
                params["parent"] = json!("Parent");
            } else {
                run(&mut s, "component.activate", json!({"component": parent["component"]}));
            }
            let inserted = run(&mut s, "component.insert_design", params);
            assert_eq!(inserted["component"], first["component"]);
            assert_linked_bounds(&mut s, inserted["occurrence"].as_u64().unwrap(), [75.0, 40.0, 7.0], [95.0, 50.0, 37.0]);
            assert_eq!(s.doc.occurrences.first(), original.first());
            assert_eq!(s.pending_moves, pending);
        }
        let before = s.doc.to_json();
        for parent in [json!("missing"), first["component"].clone()] {
            assert!(s.execute("component.insert_design", &json!({"path": file, "parent": parent, "reuse": true})).is_err());
            assert_eq!(s.doc.to_json(), before);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_update_density_without_geometry_and_keep_edited_cards() {
    let dir = folder("properties-density");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Custom alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    part.doc_mut().user_materials[0].density = 4.8;
    run(&mut part, "file.save", json!({}));
    assert_eq!(run(&mut s, "component.update_links", json!({}))["updated"].as_array().unwrap().len(), 1);
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.8).abs() < 1e-6, "{p}");
    let name = p["bodies"][0]["material"].as_str().unwrap().to_string();
    let count = s.doc.user_materials.len();
    for _ in 0..2 {
        assert_eq!(run(&mut s, "component.update_links", json!({}))["unchanged"].as_array().unwrap().len(), 1);
        assert_eq!(s.doc.user_materials.len(), count, "unchanged source does not duplicate a disambiguated material");
    }
    s.doc_mut().user_materials.iter_mut().find(|m| m.name == name).unwrap().density = 6.0;
    part.doc_mut().user_materials[0].density = 5.0;
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_link_properties(&mut s, c, &name, 6.0, [12, 34, 56]);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    assert_link_properties(&mut cold, c, &name, 6.0, [12, 34, 56]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_keep_opaque_pbr_and_face_color_after_reload() {
    use solidcore_record::Vec3;
    use solidcraft_doc::appearance::{FaceLook, Look};
    let dir = folder("properties-optics");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut look = Look::custom([12, 34, 56], 1.0);
    look.pbr = Some(solidcraft_doc::pbr_appearance::PbrParameters::new(0.8, 0.23, 1.5).unwrap());
    part.doc_mut().appearances.bodies.insert("Cube".into(), look.clone());
    let top = Vec3::new(5.0, 5.0, 10.0);
    part.doc_mut().appearances.faces.push(FaceLook {
        body: "Cube".into(),
        point: top,
        look: Look::custom([190, 20, 30], 0.65),
        name: None,
        strict_name: false,
        certificate: None,
    });
    run(&mut part, "file.save", json!({}));
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Cube"}));
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert!(!s.doc.appearances.faces.iter().any(|face| face.body == "Cube"), "the assembly's existing body keeps its appearance");
    let check = |s: &Session| {
        let state = s.model.state();
        let body = state.bodies.iter().find(|b| b.component == c).unwrap();
        assert_eq!(s.doc.model_body_look(body), Some(look.clone()));
        let face = solidcraft_doc::appearance::face_index_at(body, top).unwrap();
        let face_looks = s.doc.face_colors(body);
        let face_look = &face_looks.iter().find(|(f, _)| *f == face).unwrap().1;
        assert_eq!(face_look.color, [190, 20, 30]);
        assert!((face_look.opacity - 0.65).abs() < 1e-6);
    };
    check(&s);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    check(&cold);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_face_overrides_update_independently_and_preserve_local_edits_and_removals() {
    use solidcore_record::Vec3;
    use solidcraft_doc::appearance::{FaceLook, Look};
    let dir = folder("properties-faces");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    let top = Vec3::new(5.0, 5.0, 10.0);
    let side = Vec3::new(10.0, 5.0, 5.0);
    for (point, color) in [(top, [190, 20, 30]), (side, [20, 190, 30])] {
        part.doc_mut().appearances.faces.push(FaceLook {
            body: "Cube".into(),
            point,
            look: Look::custom(color, 1.0),
            name: None,
            strict_name: false,
            certificate: None,
        });
    }
    run(&mut part, "file.save", json!({}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let color = |s: &Session, point| {
        let state = s.model.state();
        let body = state.bodies.iter().find(|b| b.component == c).unwrap();
        let index = solidcraft_doc::appearance::face_index_at(body, point).unwrap();
        s.doc.face_colors(body).into_iter().find(|(face, _)| *face == index).map(|(_, look)| look.color)
    };
    assert_eq!(color(&s, top), Some([190, 20, 30]));
    assert_eq!(color(&s, side), Some([20, 190, 30]));
    part.doc_mut().appearances.faces[0].look = Look::custom([30, 40, 200], 1.0);
    part.doc_mut().appearances.faces.pop();
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(color(&s, top), Some([30, 40, 200]));
    assert_eq!(color(&s, side), None, "a removed source override reveals the body's look");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(color(&s, side), Some([20, 190, 30]));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(color(&s, side), None);
    let mut local = s.doc.appearances.faces[0].clone();
    local.look = Look::custom([200, 180, 30], 1.0);
    s.doc_mut().appearances.faces.push(local);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    part.doc_mut().appearances.faces[0].look = Look::custom([40, 50, 60], 1.0);
    run(&mut part, "file.save", json!({}));
    run(&mut cold, "component.update_links", json!({}));
    assert_eq!(color(&cold, top), Some([200, 180, 30]), "a local face edit survives a source edit after reopening");
    cold.doc_mut().appearances.faces.clear();
    part.doc_mut().appearances.faces[0].look = Look::custom([60, 70, 80], 1.0);
    run(&mut part, "file.save", json!({}));
    run(&mut cold, "component.update_links", json!({}));
    assert_eq!(color(&cold, top), None, "an explicit local removal is not restored by a source update");
    // A link saved by the earlier material-only implementation must be read again,
    // even when the file read cache already knows the current source bytes.
    cold.doc_mut().links.get_mut(&c).unwrap().inherited[0].faces = None;
    run(&mut cold, "component.update_links", json!({}));
    assert_eq!(color(&cold, top), Some([60, 70, 80]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_properties_update_every_component_and_session_sharing_a_cached_source() {
    let dir = folder("properties-shared-read");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Source alloy", Some(4.2), [12, 34, 56]);
    let mut s = Session::default();
    let a = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let b = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let mut other = Session::default();
    let c = run(&mut other, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    part.doc_mut().user_materials[0].density = 4.8;
    run(&mut part, "file.save", json!({}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().unwrap().len(), 2, "{updated}");
    for component in [a, b] {
        let p = run(&mut s, "component.properties", json!({"component": component}));
        assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.8).abs() < 1e-6, "{p}");
    }
    run(&mut other, "component.update_links", json!({}));
    let p = run(&mut other, "component.properties", json!({"component": c}));
    assert!((p["total"]["mass_g"].as_f64().unwrap() - 4.8).abs() < 1e-6, "{p}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_face_removal_without_a_body_look_does_not_reveal_baked_source_paint() {
    use solidcraft_doc::appearance::{FaceLook, Look};
    let dir = folder("properties-unpainted-body");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    part.doc_mut().appearances.bodies.clear();
    part.doc_mut().appearances.faces.push(FaceLook {
        body: "Cube".into(),
        point: solidcore_record::Vec3::new(5.0, 5.0, 10.0),
        look: Look::custom([190, 20, 30], 0.65),
        name: None,
        strict_name: false,
        certificate: None,
    });
    run(&mut part, "file.save", json!({}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file}));
    assert_eq!(s.doc.face_colors(&s.model.state().bodies[0]).len(), 1);
    assert!(s.doc.appearances.bodies.is_empty());
    s.doc_mut().appearances.faces.clear();
    assert!(s.doc.face_colors(&s.model.state().bodies[0]).is_empty(), "local removal must reveal the body's material, not duplicate STEP paint");
    part.doc_mut().appearances.faces[0].look = Look::custom([20, 190, 30], 0.8);
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert!(s.doc.face_colors(&s.model.state().bodies[0]).is_empty(), "source edits must preserve the local removal");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unchanged_linked_face_overrides_do_not_reorder_assignments_or_report_updates() {
    use solidcraft_doc::appearance::{FaceLook, Look};
    let dir = folder("properties-face-cache");
    let file = dir.join("source.solidcraft");
    let mut part = properties_part(&file, "Steel", None, [12, 34, 56]);
    part.doc_mut().appearances.faces.push(FaceLook {
        body: "Cube".into(),
        point: solidcore_record::Vec3::new(5.0, 5.0, 10.0),
        look: Look::custom([190, 20, 30], 0.65),
        name: None,
        strict_name: false,
        certificate: None,
    });
    run(&mut part, "file.save", json!({}));
    let mut s = Session::default();
    for _ in 0..2 {
        run(&mut s, "component.insert_design", json!({"path": file}));
    }
    let before = s.doc.clone();
    for _ in 0..2 {
        let result = run(&mut s, "component.update_links", json!({}));
        assert!(result["updated"].as_array().unwrap().is_empty(), "{result}");
        assert_eq!(result["unchanged"].as_array().unwrap().len(), 2, "{result}");
        assert_eq!(s.doc, before, "unchanged links preserve assignment order and inherited baselines");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_survive_save_as_and_relink_with_undo() {
    let dir = folder("properties-relink");
    let first = dir.join("first.solidcraft");
    let second = dir.join("second.solidcraft");
    properties_part(&first, "Steel", None, [12, 34, 56]);
    properties_part(&second, "Aluminum", None, [80, 90, 100]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": first}))["component"].as_u64().unwrap();
    let baseline = s.doc.links[&c].inherited.clone();
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let saved_as = dir.join("saved-as.solidcraft");
    run(&mut s, "file.save", json!({"path": saved_as}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": saved_as}));
    assert_eq!(cold.doc.links[&c].inherited, baseline);
    run(&mut cold, "component.relink", json!({"component": c, "path": second}));
    assert_link_properties(&mut cold, c, "Aluminum", 2.7, [80, 90, 100]);
    run(&mut cold, "edit.undo", json!({}));
    assert_link_properties(&mut cold, c, "Steel", 7.85, [12, 34, 56]);
    run(&mut cold, "edit.redo", json!({}));
    assert_link_properties(&mut cold, c, "Aluminum", 2.7, [80, 90, 100]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn linked_design_properties_repair_old_links_without_overwriting_assignments() {
    let dir = folder("properties-legacy");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    s.doc_mut().links.get_mut(&c).unwrap().inherited.clear();
    s.doc_mut().materials.remove("Cube");
    s.doc_mut().appearances.bodies.remove("Cube");
    run(&mut s, "component.update_links", json!({}));
    assert_link_properties(&mut s, c, "Steel", 7.85, [12, 34, 56]);
    s.doc_mut().links.get_mut(&c).unwrap().inherited.clear();
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "Brass"}));
    s.doc_mut().appearances.bodies.insert("Cube".into(), solidcraft_doc::appearance::Look::custom([1, 2, 3], 0.4));
    run(&mut s, "component.update_links", json!({}));
    assert_link_properties(&mut s, c, "Brass", solidcraft_doc::material_density("Brass").unwrap(), [1, 2, 3]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_repairs_a_moved_source_for_every_instance_in_one_undo_step() {
    let dir = folder("moved");
    let old = dir.join("old.solidcraft");
    let moved = dir.join("moved.solidcraft");
    let assembly = dir.join("assembly.solidcraft");
    part(&old, 30);
    let mut s = Session::default();
    run(&mut s, "file.save", json!({"path": assembly}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": old}));
    let component = inserted["component"].as_u64().unwrap();
    let first = inserted["occurrence"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [70,30,10]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [0,12,0], "capture": false}));
    let occurrences = s.doc.occurrences.clone();
    let pending = s.pending_moves.clone();
    let before = serde_json::to_value(&*s.doc).unwrap();
    let undo = s.undo.len();
    std::fs::rename(&old, &moved).unwrap();
    part(&moved, 45);
    let result = run(&mut s, "component.relink", json!({"component": component, "path": moved}));
    assert_eq!(result["previous_path"], "old.solidcraft");
    assert_eq!(result["path"], "moved.solidcraft");
    assert_eq!(result["geometry_changed"], true);
    assert_eq!(result["warnings"], json!([]));
    assert_eq!(s.doc.occurrences, occurrences);
    assert_eq!(s.pending_moves, pending);
    assert_eq!(s.undo.len(), undo + 1);
    assert!((volume(&mut s) - 18000.0).abs() < 1e-5);
    let after = serde_json::to_value(&*s.doc).unwrap();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
    assert_eq!(s.pending_moves, pending);
    assert!((volume(&mut s) - 12000.0).abs() < 1e-5);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), after);
    run(&mut s, "file.save", json!({}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": assembly}));
    assert_eq!(run(&mut reopened, "component.links", json!({}))["links"][0]["path"], "moved.solidcraft");
    assert_eq!(run(&mut reopened, "component.links", json!({}))["links"][0]["found"], true);
    assert!((volume(&mut reopened) - 18000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_rejects_bad_sources_and_targets_without_touching_the_design_or_undo() {
    let dir = folder("failures");
    let source = dir.join("source.solidcraft");
    let assembly = dir.join("assembly.solidcraft");
    let empty = dir.join("empty.solidcraft");
    let corrupt = dir.join("corrupt.solidcraft");
    part(&source, 30);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": source}))["component"].as_u64().unwrap();
    run(&mut s, "file.save", json!({"path": assembly}));
    run(&mut Session::default(), "file.save", json!({"path": empty}));
    std::fs::write(&corrupt, b"not a design").unwrap();
    let before = serde_json::to_value(&*s.doc).unwrap();
    let undo = s.undo.len();
    for params in [
        json!({}),
        json!({"component": component}),
        json!({"component": false, "path": source}),
        json!({"component": 0, "path": source}),
        json!({"component": "unknown", "path": source}),
        json!({"component": component, "path": "   "}),
        json!({"component": component, "path": false}),
        json!({"component": component, "path": dir.join("missing.solidcraft")}),
        json!({"component": component, "path": dir.join("source.step")}),
        json!({"component": component, "path": empty}),
        json!({"component": component, "path": corrupt}),
        json!({"component": component, "path": assembly}),
    ] {
        assert!(s.execute("component.relink", &params).is_err(), "{params}");
        assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before, "{params}");
        assert_eq!(s.undo.len(), undo);
        assert!((volume(&mut s) - 6000.0).abs() < 1e-5);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Relink takes any design Insert Design takes: a plain JSON design too, and back to a container.
#[test]
fn relink_takes_a_json_design_as_insert_design_does() {
    let dir = folder("json");
    let (container, plain) = (dir.join("source.sc"), dir.join("source.json"));
    part(&container, 30);
    part(&plain, 45);
    assert!(!solidcraft_io::is_design_container(&std::fs::read(&plain).unwrap()), "file.save writes a .json design as plain JSON");
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": container}))["component"].as_u64().unwrap();
    let to_json = run(&mut s, "component.relink", json!({"component": component, "path": plain}));
    assert_eq!(to_json["geometry_changed"], true);
    assert!((volume(&mut s) - 9000.0).abs() < 1e-5);
    run(&mut s, "component.relink", json!({"component": component, "path": container}));
    assert!((volume(&mut s) - 6000.0).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relink_keeps_joint_definitions_and_reports_solver_diagnostics() {
    let dir = folder("joints");
    let original = dir.join("original.solidcraft");
    let replacement = dir.join("replacement.solidcraft");
    part(&original, 30);
    part(&replacement, 45);
    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": original}));
    let component = inserted["component"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
    // Explicit points can keep solving after the source changes, even if the intended
    // connection no longer exists. The source-change warning must still be present.
    run(
        &mut s,
        "joint.create",
        json!({"name": "Seat", "type": "rigid", "a": {"occurrence": 0, "point": [0,0,0]}, "b": {"occurrence": occurrence, "point": [0,0,0]}}),
    );
    let joints = s.doc.assembly.joints.clone();
    let identical = dir.join("identical.solidcraft");
    std::fs::copy(&original, &identical).unwrap();
    let result = run(&mut s, "component.relink", json!({"component": component, "path": identical}));
    assert_eq!(result["geometry_changed"], false, "renaming a source is not a geometry change");
    assert_eq!(result["warnings"], json!([]));
    assert_eq!(s.doc.assembly.joints, joints);
    let result = run(&mut s, "component.relink", json!({"component": component, "path": replacement}));
    assert_eq!(s.doc.assembly.joints, joints);
    assert!(result["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("check this component's joints"))));
    // A deliberately lost named face exercises the ordinary solver diagnostics, without
    // requiring relink to guess which face of a different design was intended.
    let joint = s.doc_mut().assembly.joints.first_mut().unwrap();
    joint.b.snap = solidcraft_doc::joints::Snap::FaceCenter {
        pick: solidcore_record::Vec3::ZERO,
        path: Vec::new(),
        face: Some("no-such-linked-face".to_string()),
        x: None,
    };
    s.refresh();
    let result = run(&mut s, "component.relink", json!({"component": component, "path": replacement}));
    assert!(result["joint_errors"].as_array().unwrap().iter().any(|e| e["name"] == "Seat"));
    assert!(result["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("joint Seat:"))));
    let _ = std::fs::remove_dir_all(dir);
}

/// A linked body whose source has no material has none here either, not the library's
/// Default (which would weigh it at the default density), so its mass is unknown like any body
/// without a material. A material the source gains later still follows, and so does losing it.
/// An assembly saved when linking wrote Default reads that as no material too.
#[test]
fn a_linked_body_whose_source_has_no_material_has_none() {
    let dir = folder("properties-no-material");
    let file = dir.join("source.solidcraft");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut part, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let linked = |s: &Session| s.model.state().bodies.iter().find(|b| b.component == c).map(|b| b.name.clone()).unwrap();
    assert_eq!(s.doc.materials.get(&linked(&s)), None, "no material, not Default");
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!(p["bodies"][0]["mass_status"], "unknown", "{p}");
    assert!(p["total"]["mass_g"].is_null(), "{p}");
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Aluminum"}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(s.doc.materials.get(&linked(&s)).map(String::as_str), Some("Aluminum"), "the source's new material follows");
    assert_link_mass(&mut s, c, 2.7);
    run(&mut part, "material.assign", json!({"bodies": ["Cube"], "material": "Default"}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(s.doc.materials.get(&linked(&s)), None, "and so does losing it");
    // Saved before: the link wrote the library's Default onto the body.
    let name = linked(&s);
    s.doc_mut().materials.insert(name, "Default".into());
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!(p["bodies"][0]["mass_status"], "unknown", "{p}");
    let _ = std::fs::remove_dir_all(dir);
}

fn assert_link_mass(s: &mut Session, component: u64, mass: f64) {
    let p = run(s, "component.properties", json!({"component": component}));
    assert!((p["total"]["mass_g"].as_f64().unwrap_or(f64::NAN) - mass).abs() < 1e-6, "{p}");
}

/// A linked design's bodies have the material its source design gives them through its part
/// material, and follow it when the source changes. The linked component takes no part material
/// here: its material comes from the source design, which the refusal names. A body here can
/// still have its own.
#[test]
fn a_linked_designs_bodies_follow_its_part_material_and_the_link_takes_none_here() {
    let dir = folder("part-material");
    let file = dir.join("source.solidcraft");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut part, "component.material.set", json!({"component": 0, "material": "Brass"}));
    run(&mut part, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let weighs = |s: &mut Session| run(s, "component.properties", json!({"component": c}))["total"]["mass_g"].as_f64().unwrap_or(f64::NAN);
    let brass = solidcraft_doc::material_density("Brass").unwrap();
    assert!((weighs(&mut s) - brass).abs() < 1e-9, "{}", weighs(&mut s));

    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let refused = s.execute("component.material.set", &json!({"component": c, "material": "Steel"})).unwrap_err().to_string();
    assert!(refused.contains("source design") && refused.contains("source.solidcraft"), "{refused}");
    assert_eq!((&*s.doc, s.undo.len()), (&*doc, undo), "nothing changes");

    run(&mut part, "component.material.set", json!({"component": 0, "material": "Aluminum"}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert!((weighs(&mut s) - 2.7).abs() < 1e-9, "{}", weighs(&mut s));
    let body = s.model.state().bodies.iter().find(|b| b.component == c).map(|b| b.name.clone()).unwrap();
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
    assert!((weighs(&mut s) - 7.85).abs() < 1e-9, "a body's own material here wins: {}", weighs(&mut s));
    let _ = std::fs::remove_dir_all(dir);
}

/// An assembly saved before parts had a material of their own gives none to a linked part as
/// it opens: the linked bodies keep the material their source gave them.
#[test]
fn an_older_assembly_gives_no_part_material_to_a_linked_part() {
    let dir = folder("part-material-older");
    let file = dir.join("source.solidcraft");
    properties_part(&file, "Steel", None, [12, 34, 56]);
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let assembly = dir.join("assembly.json");
    run(&mut s, "file.save_as", json!({"path": assembly}));
    let mut old: Value = serde_json::from_str(&std::fs::read_to_string(&assembly).unwrap()).unwrap();
    old["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT - 1));
    if let Some(o) = old.as_object_mut() {
        o.remove("format_pending");
    }
    std::fs::write(&assembly, old.to_string()).unwrap();
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": assembly}));
    let read = run(&mut opened, "component.metadata", json!({"component": c}));
    assert!(read.get("part_material").is_some_and(Value::is_null), "{read}");
    assert_eq!(opened.doc.materials, s.doc.materials);
    assert_link_properties(&mut opened, c, "Steel", 7.85, [12, 34, 56]);
    let _ = std::fs::remove_dir_all(dir);
}

/// A design can declare what it weighs as a whole (component 0), for when another design buys it:
/// in its own design the value is not used. A component linked to it that this design buys weighs
/// that value, in the properties and the bill of materials, and follows the source when it
/// changes; the value is saved with the link. The linked component takes no declared mass here:
/// the refusal names the source design, and nothing changes.
#[test]
fn a_linked_bought_part_weighs_its_source_designs_declared_mass() {
    let dir = folder("declared-mass");
    let file = dir.join("module.solidcraft");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    let set = run(&mut part, "component.mass.set", json!({"component": "root", "mass_g": 50, "source": "module datasheet"}));
    assert_eq!((set["component"].as_u64(), set["mass_g"].as_f64()), (Some(0), Some(50.0)), "{set}");
    let own = run(&mut part, "component.properties", json!({"component": "root"}));
    assert_eq!(own["total"]["mass_status"], "unknown", "not used in its own design: {own}");
    run(&mut part, "file.save", json!({"path": file}));

    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!(p["total"]["mass_status"], "unknown", "made here, the value is not used: {p}");
    run(&mut s, "component.metadata.set", json!({"component": c, "part_number": "MOD-1", "bom_type": "purchased"}));
    assert_link_mass(&mut s, c, 50.0);
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(
        (r["rows"][0]["mass_g"].as_f64(), r["rows"][0]["mass_status"].as_str(), r["rows"][0]["mass_source"].as_str()),
        (Some(50.0), Some("declared"), Some("module datasheet")),
        "{r}"
    );

    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let refused = s.execute("component.mass.set", &json!({"component": c, "mass_g": 60, "source": "a guess"})).unwrap_err().to_string();
    assert!(refused.contains("source design") && refused.contains("module.solidcraft"), "{refused}");
    assert_eq!((&*s.doc, s.undo.len()), (&*doc, undo), "nothing changes");

    run(&mut part, "component.mass.set", json!({"component": 0, "mass_g": 55, "source": "module datasheet, rev B"}));
    run(&mut part, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_link_mass(&mut s, c, 55.0);
    let assembly = dir.join("assembly.solidcraft");
    run(&mut s, "file.save", json!({"path": assembly}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": assembly}));
    assert_link_mass(&mut cold, c, 55.0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A linked design's declared masses come with its bodies: a sub-design holding two screws of one
/// size declared at 4 g weighs 8 g here, and its row is declared. Where this design declares that
/// size at another value, the linked screws' mass is not known: the row holding them is unknown
/// and warned about with the size and both values. The same value here agrees again.
#[test]
fn a_linked_designs_declared_masses_come_with_its_bodies_and_another_value_here_is_a_mismatch() {
    let dir = folder("declared-mass-mismatch");
    let file = dir.join("sub.solidcraft");
    let mut sub = Session::default();
    let mut screws = Vec::new();
    for x in [0, 30] {
        let r = run(&mut sub, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [x, 0, 0]}));
        screws.push(r["component"].as_u64().unwrap());
    }
    run(&mut sub, "component.mass.set", json!({"component": screws[0], "mass_g": 4, "source": "catalogue A"}));
    run(&mut sub, "file.save", json!({"path": file}));

    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut s, "component.metadata.set", json!({"component": c, "part_number": "SUB-1"}));
    assert_link_mass(&mut s, c, 8.0);
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!(p["total"]["mass_status"], "declared", "{p}");
    let row =
        |r: &Value, pn: &str| r["rows"].as_array().and_then(|rows| rows.iter().find(|row| row["part_number"] == pn)).cloned().unwrap_or_default();
    let r = run(&mut s, "assembly.bom", json!({}));
    let sub_row = row(&r, "SUB-1");
    assert_eq!(
        (sub_row["mass_g"].as_f64(), sub_row["mass_status"].as_str(), sub_row["mass_source"].as_str()),
        (Some(8.0), Some("declared"), Some("catalogue A")),
        "{r}"
    );

    let own = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [100, 0, 0]}));
    let own = own["component"].as_u64().unwrap();
    run(&mut s, "component.mass.set", json!({"component": own, "mass_g": 5, "source": "catalogue B"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let sub_row = row(&r, "SUB-1");
    assert_eq!((&sub_row["mass_g"], sub_row["mass_status"].as_str()), (&Value::Null, Some("unknown")), "{r}");
    let warning = r["warnings"].as_array().and_then(|w| w.iter().find(|w| w["code"] == "mass_declared_mismatch")).cloned().unwrap_or_default();
    assert_eq!(warning["rows"], json!([sub_row["item"]]), "{r}");
    let details = warning["details"].to_string();
    assert!(details.contains("M5") && details.contains('4') && details.contains('5'), "names the size and both values: {r}");
    assert!(!r["warnings"].as_array().unwrap().iter().any(|w| w["code"] == "mass_unknown"), "the mismatch says why: {r}");
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!((&p["total"]["mass_g"], p["total"]["mass_status"].as_str()), (&Value::Null, Some("unknown")), "{p}");
    let warned = p["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with("mass_declared_mismatch"))));
    assert!(warned, "{p}");

    run(&mut s, "component.mass.set", json!({"component": own, "mass_g": 4, "source": "catalogue B"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(row(&r, "SUB-1")["mass_status"], "declared", "{r}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A linked body removed here leaves the others what each has in its own design: the next body
/// does not take the removed one's declared mass, nor the material that one was given there since
/// when Update Links reads the design again.
#[test]
fn a_linked_body_removed_here_leaves_the_others_their_own_properties() {
    let dir = folder("declared-mass-removed");
    let file = dir.join("kit.solidcraft");
    let mut kit = Session::default();
    for (k, (name, mass)) in [("Light", 5), ("Heavy", 20)].into_iter().enumerate() {
        run(&mut kit, "component.create", json!({"name": name}));
        run(&mut kit, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40 * k, 0, 0], "body_name": format!("{name}Body")}));
        run(&mut kit, "material.assign", json!({"bodies": [format!("{name}Body")], "material": "Steel"}));
        run(&mut kit, "component.activate", json!({"component": 0}));
        run(&mut kit, "component.metadata.set", json!({"component": name, "part_number": name, "bom_type": "purchased"}));
        run(&mut kit, "component.mass.set", json!({"component": name, "mass_g": mass, "source": "catalogue"}));
    }
    run(&mut kit, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    assert_link_mass(&mut s, c, 25.0);
    run(&mut s, "solid.remove", json!({"bodies": ["LightBody"]}));
    assert_link_mass(&mut s, c, 20.0);
    run(&mut kit, "component.mass.set", json!({"component": "Heavy", "mass_g": 21, "source": "catalogue, rev B"}));
    run(&mut kit, "material.assign", json!({"bodies": ["LightBody"], "material": "Aluminum"}));
    run(&mut kit, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_link_mass(&mut s, c, 21.0);
    assert_eq!(s.doc.materials.get("HeavyBody").map(String::as_str), Some("Steel"));
    let _ = std::fs::remove_dir_all(dir);
}

/// The placement of the component `Linked` in an `assembly.mass_properties` reply.
fn linked(r: &Value) -> Value {
    let placed = r["occurrences"].as_array().unwrap().iter().find(|o| o["name"].as_str().is_some_and(|n| n.starts_with("Linked")));
    placed.unwrap_or_else(|| panic!("no linked placement: {r}")).clone()
}

/// What a URDF's links weigh, in grams: those with a mass of their own, not the token a simulator
/// needs of one without.
fn link_masses(p: &solidcraft_io::UrdfPackage) -> Vec<f64> {
    p.model.links.iter().filter_map(|l| l.inertial.map(|i| i.mass * 1000.0)).filter(|grams| *grams > 0.01).collect()
}

/// Two designs that declare one standard size at different masses disagree for every design above
/// them, however many links up: the screw's mass is unknown there too, in the bill of materials,
/// the properties, the assembly's mass properties and the URDF, each naming both values and the
/// designs they are from, though the screw has a material that could weigh it. When the two agree
/// (before, and again after Update Links) every design weighs both screws as declared, with no
/// warning. A design that buys the part between them weighs that part's own declared mass.
#[test]
fn a_disagreement_between_linked_designs_is_known_in_every_design_above_them() {
    let dir = folder("declared-mass-above");
    let screw = |s: &mut Session, x: i32, mass: f64| {
        let r = run(s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [x, 0, 0]}));
        run(s, "component.mass.set", json!({"component": r["component"], "mass_g": mass, "source": "catalogue"}));
        r["component"].clone()
    };
    let mut child = Session::default();
    let theirs = screw(&mut child, 0, 3.0);
    run(&mut child, "component.material.set", json!({"component": theirs, "material": "Steel"}));
    run(&mut child, "file.save", json!({"path": dir.join("child.solidcraft")}));
    let mut middle = Session::default();
    run(&mut middle, "component.insert_design", json!({"path": dir.join("child.solidcraft"), "name": "Linked"}));
    let own = screw(&mut middle, 100, 3.0);
    run(&mut middle, "component.mass.set", json!({"component": "root", "mass_g": 40, "source": "module datasheet"}));
    run(&mut middle, "file.save", json!({"path": dir.join("middle.solidcraft")}));
    // Each design above links the one below it and nothing else.
    let mut above: Vec<(&str, Session)> = Vec::new();
    for (name, below) in [("top", "middle"), ("over", "top")] {
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": dir.join(format!("{below}.solidcraft")), "name": "Linked"}));
        run(&mut s, "file.save", json!({"path": dir.join(format!("{name}.solidcraft"))}));
        above.push((name, s));
    }
    let coded = |list: &Value| -> Vec<String> {
        let list = list.as_array().cloned().unwrap_or_default();
        list.iter().filter_map(Value::as_str).filter(|w| w.starts_with("mass_")).map(str::to_string).collect()
    };
    for (step, mass) in [("agree", 3.0), ("disagree", 3.1), ("agree again", 3.0)] {
        run(&mut middle, "component.mass.set", json!({"component": own, "mass_g": mass, "source": "catalogue"}));
        run(&mut middle, "file.save", json!({}));
        for (name, s) in &mut above {
            let at = format!("{step}, {name}");
            run(s, "component.update_links", json!({}));
            run(s, "file.save", json!({}));
            let mut cold = Session::default();
            run(&mut cold, "doc.open", json!({"path": dir.join(format!("{name}.solidcraft"))}));
            for s in [s, &mut cold] {
                let bom = run(s, "assembly.bom", json!({}));
                let properties = run(s, "component.properties", json!({"component": "root"}));
                let dynamics = run(s, "assembly.mass_properties", json!({}));
                let placed = linked(&dynamics);
                let options = solidcraft_io::urdf::UrdfOptions::default();
                let urdf = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &options).unwrap();
                let carried: f64 = link_masses(&urdf).iter().sum();
                let row = &bom["rows"][0];
                let codes: Vec<&str> =
                    bom["warnings"].as_array().unwrap().iter().filter_map(|w| w["code"].as_str()).filter(|c| c.starts_with("mass_")).collect();
                let said = [coded(&properties["warnings"]), coded(&dynamics["warnings"]), coded(&json!(urdf.warnings))];
                if step == "disagree" {
                    assert_eq!(
                        (&row["mass_g"], &row["mass_status"], &bom["total_mass_g"]),
                        (&Value::Null, &json!("unknown"), &Value::Null),
                        "{at}: {bom}"
                    );
                    assert_eq!(codes, ["mass_declared_mismatch"], "{at}: {bom}");
                    let detail =
                        bom["warnings"].as_array().unwrap().iter().find(|w| w["code"] == "mass_declared_mismatch").unwrap()["details"].to_string();
                    assert_eq!(
                        (&properties["total"]["mass_g"], &properties["total"]["mass_status"]),
                        (&Value::Null, &json!("unknown")),
                        "{at}: {properties}"
                    );
                    assert_eq!(placed["mass_status"], "unknown", "{at}: {dynamics}");
                    let bodies = placed["bodies"].as_array().unwrap();
                    assert_eq!(bodies.iter().filter(|b| b["mass_kg"].is_null() && b["mass_status"] == "unknown").count(), 1, "{at}: {dynamics}");
                    assert!((carried - 3.1).abs() < 1e-6, "{at}: the links carry {carried} g, the middle design's own screw's 3.1 g only");
                    for text in said.iter().map(|w| w.join("\n")).chain([detail]) {
                        for words in ["M5", "at 3 g", "at 3.1 g", "child.solidcraft", "middle.solidcraft"] {
                            assert!(text.contains(words), "{at}: `{words}` in {text}");
                        }
                        assert!(!text.contains(" here"), "{at}: this design declares neither: {text}");
                    }
                    assert!(said.iter().all(|w| w.len() == 1), "{at}: once each: {said:?}");
                } else {
                    assert!((row["mass_g"].as_f64().unwrap_or(f64::NAN) - 6.0).abs() < 1e-6 && row["mass_status"] == "declared", "{at}: {bom}");
                    assert!((properties["total"]["mass_g"].as_f64().unwrap_or(f64::NAN) - 6.0).abs() < 1e-6, "{at}: {properties}");
                    assert!((placed["mass"]["mass_kg"].as_f64().unwrap_or(f64::NAN) - 0.006).abs() < 1e-9, "{at}: {dynamics}");
                    assert!((carried - 6.0).abs() < 1e-6, "{at}: the links carry {carried} g");
                    assert!(codes.is_empty() && said.iter().all(Vec::is_empty), "{at}: {codes:?} {said:?}");
                }
            }
        }
        if step == "disagree" {
            let (_, top) = &mut above[0];
            run(top, "component.metadata.set", json!({"component": "Linked", "bom_type": "purchased"}));
            let bom = run(top, "assembly.bom", json!({}));
            assert_eq!((bom["rows"][0]["mass_g"].as_f64(), &bom["rows"][0]["mass_status"]), (Some(40.0), &json!("declared")), "{bom}");
            assert!(!bom.to_string().contains("mass_declared_mismatch"), "{bom}");
            run(top, "edit.undo", json!({}));
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A design that declares nothing itself hands on what it links as it is: each placement of the
/// linked part weighs its declared mass in every design above, and where a design further up
/// declares the size at another value, the warnings there and above name the design the first value
/// is declared in, not the one it came through.
#[test]
fn a_silent_design_between_hands_on_each_placements_mass_and_where_it_is_declared() {
    let dir = folder("declared-mass-between");
    let screw = |s: &mut Session, mass: f64| {
        let r = run(s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20}));
        run(s, "component.mass.set", json!({"component": r["component"], "mass_g": mass, "source": "catalogue"}));
    };
    let mut child = Session::default();
    screw(&mut child, 3.0);
    // A bought kit of two bodies, one three times the other, declared at 2 g together.
    let kit = run(&mut child, "component.create", json!({"name": "Kit"}))["component"].clone();
    for (x, height) in [(100, 5), (120, 15)] {
        run(&mut child, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": [x, 0, 0]}));
    }
    run(&mut child, "component.activate", json!({"component": 0}));
    run(&mut child, "component.metadata.set", json!({"component": kit, "bom_type": "purchased"}));
    run(&mut child, "component.mass.set", json!({"component": kit, "mass_g": 2, "source": "weighed"}));
    run(&mut child, "file.save", json!({"path": dir.join("child.solidcraft")}));
    let mut designs: Vec<Session> = Vec::new();
    for (name, below) in [("quiet", "child"), ("top", "quiet"), ("over", "top")] {
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": dir.join(format!("{below}.solidcraft")), "name": "Linked"}));
        if name == "quiet" {
            run(&mut s, "occurrence.copy", json!({"component": "Linked", "translate": [50, 0, 0]}));
        }
        run(&mut s, "file.save", json!({"path": dir.join(format!("{name}.solidcraft"))}));
        let bom = run(&mut s, "assembly.bom", json!({}));
        assert_eq!((bom["total_mass_g"].as_f64().map(f64::round), &bom["rows"][0]["mass_status"]), (Some(10.0), &json!("declared")), "{name}: {bom}");
        let dynamics = run(&mut s, "assembly.mass_properties", json!({}));
        let bodies = dynamics["occurrences"].as_array().unwrap().iter().flat_map(|o| o["bodies"].as_array().unwrap());
        let mut grams: Vec<f64> = bodies.map(|b| b["mass_kg"].as_f64().unwrap_or(f64::NAN) * 1000.0).collect();
        grams.sort_by(f64::total_cmp);
        let each = [0.5, 0.5, 1.5, 1.5, 3.0, 3.0];
        assert!(grams.len() == each.len() && grams.iter().zip(each).all(|(g, e)| (g - e).abs() < 1e-6), "{name}: {grams:?}");
        designs.push(s);
    }
    let [_, top, over] = designs.as_mut_slice() else { panic!("three designs") };
    screw(top, 3.1);
    run(top, "file.save", json!({}));
    run(over, "component.update_links", json!({}));
    for (s, theirs) in [(top, "at 3.1 g here"), (over, "at 3.1 g in `top.solidcraft`")] {
        let bom = run(s, "assembly.bom", json!({}));
        let warning = bom["warnings"].as_array().unwrap().iter().find(|w| w["code"] == "mass_declared_mismatch");
        let details = warning.unwrap_or_else(|| panic!("no mismatch: {bom}"))["details"].to_string();
        assert!(details.contains("at 3 g in `child.solidcraft`") && details.contains(theirs) && !details.contains("quiet"), "{details}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Where this design itself contradicts a linked design's declared mass, the screw's mass is
/// unknown in the assembly's mass properties and the URDF as in the bill of materials: it is left
/// out, never weighed by its material beside a warning that says its mass is unknown.
#[test]
fn a_contradicted_declared_mass_is_left_out_of_dynamics() {
    let dir = folder("declared-mass-dynamics");
    let insert = |s: &mut Session, mass: i32| {
        let r = run(s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20}));
        run(s, "component.mass.set", json!({"component": r["component"], "mass_g": mass, "source": "catalogue"}));
        r["component"].clone()
    };
    let mut sub = Session::default();
    let theirs = insert(&mut sub, 4);
    run(&mut sub, "component.material.set", json!({"component": theirs, "material": "Steel"}));
    run(&mut sub, "file.save", json!({"path": dir.join("sub.solidcraft")}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": dir.join("sub.solidcraft"), "name": "Linked"}));
    insert(&mut s, 5);
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    let linked = linked(&r);
    assert_eq!((&linked["mass"], &linked["mass_status"]), (&Value::Null, &json!("unknown")), "{r}");
    assert_eq!((&linked["bodies"][0]["mass_kg"], &linked["bodies"][0]["mass_status"]), (&Value::Null, &json!("unknown")), "{r}");
    assert_eq!((&r["assumed_material"], &r["not_in_dynamics"]), (&json!([]), &json!([])), "{r}");
    let about: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("unknown")).collect();
    assert!(about.len() == 1 && about[0].starts_with("mass_declared_mismatch") && about[0].contains("at 5 g here"), "once, with why: {r}");
    let options = solidcraft_io::urdf::UrdfOptions::default();
    let urdf = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &options).unwrap();
    let carried = link_masses(&urdf);
    assert!(carried.len() == 1 && (carried[0] - 5.0).abs() < 1e-6, "only this design's own screw has a mass: {carried:?}");
    let about: Vec<&String> = urdf.warnings.iter().filter(|w| w.contains("unknown")).collect();
    assert!(about.len() == 1 && about[0].starts_with("mass_declared_mismatch"), "once, with why: {:?}", urdf.warnings);
    let _ = std::fs::remove_dir_all(dir);
}

/// Everything that says what a design weighs: its bill of materials, its components' properties,
/// its assembly's mass properties and its URDF. A design a mass comes from goes by its file's
/// name: a link gives its path, a body a broken link left the name alone.
fn weighed(s: &mut Session) -> Value {
    let bom = run(s, "assembly.bom", json!({}));
    let rows: Vec<Value> =
        bom["rows"].as_array().unwrap().iter().map(|r| json!([r["part_number"], r["mass_g"], r["mass_status"], r["mass_source"]])).collect();
    let root = run(s, "component.properties", json!({"component": 0}));
    let dynamics = run(s, "assembly.mass_properties", json!({}));
    let placed: Vec<Value> =
        dynamics["occurrences"].as_array().unwrap().iter().map(|o| json!([o["occurrence"], o["mass"], o["mass_status"], o["bodies"]])).collect();
    let mut declared = root["declared"].clone();
    for d in declared.as_array_mut().into_iter().flatten() {
        d["file"] = json!(d["file"].as_str().and_then(|f| f.rsplit(['/', '\\']).next()));
    }
    let options = solidcraft_io::urdf::UrdfOptions::default();
    let urdf = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &options).unwrap();
    json!({"rows": rows, "total_mass_g": bom["total_mass_g"], "properties": root["total"], "declared": declared, "placed": placed,
        "urdf": link_masses(&urdf), "warnings": [bom["warnings"], root["warnings"], dynamics["warnings"], urdf.warnings]})
}

/// Break Link forgets the design file, not what its bought parts weigh: two screws of one size
/// declared there, in a component placed twice here, weigh their catalogue mass as before, with
/// its source and the design that declares it, in every reading; undone, saved and read again,
/// and in a design that links this one. Where this design declares that size at another value the
/// mass is unknown, as it was while linked, until the kept one is cleared here.
#[test]
fn break_link_keeps_what_the_designs_own_declared_parts_weigh() {
    let dir = folder("break-link-masses");
    let screw = |s: &mut Session, x: u32, mass: f64| {
        let r = run(s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [x, 0, 0]}));
        run(s, "component.mass.set", json!({"component": r["component"], "mass_g": mass, "source": "catalogue A"}));
        run(s, "component.material.set", json!({"component": r["component"], "material": "Steel"}));
        r["component"].as_u64().unwrap()
    };
    let mut sub = Session::default();
    screw(&mut sub, 0, 4.0);
    screw(&mut sub, 30, 4.0);
    run(&mut sub, "file.save", json!({"path": dir.join("sub.solidcraft")}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": dir.join("sub.solidcraft"), "name": "Linked"}))["component"].as_u64().unwrap();
    run(&mut s, "component.metadata.set", json!({"component": c, "part_number": "SUB-1"}));
    run(&mut s, "occurrence.copy", json!({"component": c, "translate": [0, 50, 0]}));
    let linked = weighed(&mut s);
    assert_eq!(linked["rows"], json!([["SUB-1", 8.0, "declared", "catalogue A"]]), "{linked}");
    assert_eq!(linked["total_mass_g"], 16.0, "{linked}");

    assert_eq!(linked["declared"][0]["file"], "sub.solidcraft", "{linked}");
    let same = |s: &mut Session, when: &str| assert_eq!(weighed(s), linked, "{when}");
    run(&mut s, "component.break_link", json!({"component": c}));
    assert!(s.doc.links.is_empty());
    same(&mut s, "broken");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.links.len(), 1, "undone in one step");
    same(&mut s, "undone");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc.links.is_empty());
    same(&mut s, "redone");
    run(&mut s, "file.save", json!({"path": dir.join("top.solidcraft")}));
    let mut cold = Session::default();
    run(&mut cold, "doc.open", json!({"path": dir.join("top.solidcraft")}));
    same(&mut cold, "opened again");
    let mut above = Session::default();
    let top = run(&mut above, "component.insert_design", json!({"path": dir.join("top.solidcraft")}))["component"].as_u64().unwrap();
    assert_link_mass(&mut above, top, 16.0);

    let own = screw(&mut s, 100, 5.0);
    let r = run(&mut s, "assembly.bom", json!({}));
    let row = |r: &Value| r["rows"].as_array().unwrap().iter().find(|row| row["part_number"] == "SUB-1").cloned().unwrap();
    assert_eq!((&row(&r)["mass_g"], &row(&r)["mass_status"]), (&Value::Null, &json!("unknown")), "{r}");
    let warning = r["warnings"].as_array().unwrap().iter().find(|w| w["code"] == "mass_declared_mismatch").cloned().unwrap_or_default();
    assert!(warning["details"].to_string().contains("at 4 g in `sub.solidcraft` and at 5 g here"), "{r}");
    let cleared = run(&mut s, "component.mass.set", json!({"component": c, "mass_g": null}));
    assert_eq!(cleared["changed"], json!([{"component": c, "name": "Linked"}]), "{cleared}");
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(row(&r)["mass_status"], "measured", "they weigh by their own material now: {r}");
    assert!(!r.to_string().contains("mass_declared_mismatch"), "{r}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "component.mass.set", json!({"component": own, "mass_g": 4, "source": "catalogue A"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!((&row(&r)["mass_g"], &row(&r)["mass_status"]), (&json!(8.0), &json!("declared")), "{r}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The mass a design declares for itself, used here while it is linked and bought, is the
/// component's own once the link is broken: it weighs the same with the same source, and it can
/// be changed here now. A component made here keeps the value without using it, and says so.
#[test]
fn break_link_gives_the_component_its_designs_own_declared_mass() {
    let dir = folder("break-link-own-mass");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut part, "component.mass.set", json!({"component": 0, "mass_g": 50, "source": "module datasheet"}));
    run(&mut part, "file.save", json!({"path": dir.join("module.solidcraft")}));
    for bought in [true, false] {
        let mut s = Session::default();
        let c = run(&mut s, "component.insert_design", json!({"path": dir.join("module.solidcraft"), "name": "Linked"}))["component"].clone();
        if bought {
            run(&mut s, "component.metadata.set", json!({"component": c, "bom_type": "purchased"}));
        }
        let (status, mass) = if bought { ("declared", json!(50.0)) } else { ("unknown", Value::Null) };
        let before = weighed(&mut s);
        assert_eq!((&before["total_mass_g"], &before["properties"]["mass_status"]), (&mass, &json!(status)), "{before}");
        run(&mut s, "component.break_link", json!({"component": c}));
        let mut broken = weighed(&mut s);
        if bought {
            assert!(broken["declared"][0]["file"].is_null(), "the component's own now: {broken}");
            broken["declared"][0]["file"] = before["declared"][0]["file"].clone();
            assert_eq!(broken, before);
        } else {
            assert_eq!((&broken["rows"], &broken["total_mass_g"]), (&before["rows"], &before["total_mass_g"]), "{broken}");
            assert!(broken["warnings"][0].to_string().contains("mass_declared_on_make"), "{broken}");
        }
        let kept = run(&mut s, "component.metadata", json!({"component": c}))["declared_mass"].clone();
        assert_eq!(kept, json!({"mass_g": 50.0, "source": "module datasheet"}));
        if bought {
            run(&mut s, "component.mass.set", json!({"component": c, "mass_g": 55, "source": "weighed here"}));
            assert_eq!(weighed(&mut s)["total_mass_g"], 55.0);
            run(&mut s, "edit.undo", json!({}));
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(weighed(&mut s), before, "undone in one step");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A disagreement between two designs below stays known once the link is broken, and a body
/// removed afterwards leaves the others what each of them weighs.
#[test]
fn break_link_keeps_a_disagreement_and_each_bodys_own_mass() {
    let dir = folder("break-link-disagreement");
    let screw = |s: &mut Session, mass: u32| {
        let r = run(s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20}));
        run(s, "component.mass.set", json!({"component": r["component"], "mass_g": mass, "source": "catalogue"}));
    };
    let mut low = Session::default();
    screw(&mut low, 4);
    run(&mut low, "file.save", json!({"path": dir.join("low.solidcraft")}));
    let mut mid = Session::default();
    run(&mut mid, "component.insert_design", json!({"path": dir.join("low.solidcraft")}));
    screw(&mut mid, 5);
    run(&mut mid, "file.save", json!({"path": dir.join("mid.solidcraft")}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": dir.join("mid.solidcraft"), "name": "Linked"}))["component"].clone();
    let before = weighed(&mut s);
    assert!(before["warnings"][0].to_string().contains("at 4 g in `low.solidcraft` and at 5 g in `mid.solidcraft`"), "{before}");
    run(&mut s, "component.break_link", json!({"component": c}));
    assert_eq!(weighed(&mut s), before);

    let mut kit = Session::default();
    for (k, (name, mass)) in [("Light", 5), ("Heavy", 20)].into_iter().enumerate() {
        run(&mut kit, "component.create", json!({"name": name}));
        run(&mut kit, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40 * k, 0, 0], "body_name": format!("{name}Body")}));
        run(&mut kit, "component.activate", json!({"component": 0}));
        run(&mut kit, "component.metadata.set", json!({"component": name, "bom_type": "purchased"}));
        run(&mut kit, "component.mass.set", json!({"component": name, "mass_g": mass, "source": "catalogue"}));
    }
    run(&mut kit, "file.save", json!({"path": dir.join("kit.solidcraft")}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": dir.join("kit.solidcraft")}))["component"].as_u64().unwrap();
    run(&mut s, "component.break_link", json!({"component": c}));
    assert_link_mass(&mut s, c, 25.0);
    run(&mut s, "solid.remove", json!({"bodies": ["LightBody"]}));
    assert_link_mass(&mut s, c, 20.0);
    let _ = std::fs::remove_dir_all(dir);
}

/// Two bodies beside another of their name: the first is `Part (2)` here, as the second is in
/// its own design. With one of them removed the other keeps its own mass, linked and once the
/// link is broken, also while the timeline was rolled back to before it, and in a design that an
/// earlier build saved with that design's names. Naming them builds nothing again.
#[test]
fn bodies_named_like_each_other_keep_their_own_mass_after_break_link() {
    let dir = folder("break-link-names");
    let mut kit = Session::default();
    for (k, (name, body, mass)) in [("Light", "Part", 5), ("Heavy", "Part (2)", 20)].into_iter().enumerate() {
        run(&mut kit, "component.create", json!({"name": name}));
        run(&mut kit, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40 * k, 0, 0], "body_name": body}));
        run(&mut kit, "component.activate", json!({"component": 0}));
        run(&mut kit, "component.metadata.set", json!({"component": name, "bom_type": "purchased"}));
        run(&mut kit, "component.mass.set", json!({"component": name, "mass_g": mass, "source": "catalogue"}));
    }
    run(&mut kit, "file.save", json!({"path": dir.join("parts.solidcraft")}));
    let start = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 40, 0], "body_name": "Part"}));
        let c = run(&mut s, "component.insert_design", json!({"path": dir.join("parts.solidcraft")}))["component"].as_u64().unwrap();
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["Part", "Part (2)", "Part (2) (2)"]);
        (s, c)
    };
    let keeps_the_light_one = |s: &mut Session, c: u64, when: &str| {
        assert_link_mass(s, c, 25.0);
        run(s, "solid.remove", json!({"bodies": ["Part (2) (2)"]}));
        let p = run(s, "component.properties", json!({"component": c}));
        assert_eq!((&p["total"]["mass_g"], &p["total"]["mass_status"]), (&json!(5.0), &json!("declared")), "{when}: {p}");
    };
    let (mut s, c) = start();
    keeps_the_light_one(&mut s, c, "linked");
    let (mut s, c) = start();
    run(&mut s, "component.break_link", json!({"component": c}));
    keeps_the_light_one(&mut s, c, "broken");
    let (mut s, c) = start();
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    run(&mut s, "component.break_link", json!({"component": c}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    keeps_the_light_one(&mut s, c, "broken while rolled back");
    let (mut s, c) = start();
    let feature = s.doc.links[&c].feature;
    s.doc_mut().feature_mut(feature).unwrap().body_names = vec!["Part".into(), "Part (2)".into()];
    s.refresh();
    let built = s.model.result(feature).unwrap().state.clone();
    run(&mut s, "component.break_link", json!({"component": c}));
    assert_eq!(s.doc.feature(feature).unwrap().body_names, ["Part (2)", "Part (2) (2)"]);
    assert!(std::sync::Arc::ptr_eq(&built, &s.model.result(feature).unwrap().state), "not built again");
    keeps_the_light_one(&mut s, c, "saved by an earlier build, then broken");
    let _ = std::fs::remove_dir_all(dir);
}

/// Bodies that share one declared mass and were moved to components placed another number of
/// times each go on one link up with their own part of it, linked here or no longer.
#[test]
fn parted_bodies_of_one_declared_mass_weigh_their_part_one_link_up_after_break_link() {
    let dir = folder("break-link-parted");
    let mut kit = Session::default();
    run(&mut kit, "component.create", json!({"name": "Kit"}));
    run(&mut kit, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Small"}));
    run(&mut kit, "solid.box", json!({"length": 30, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Large"}));
    run(&mut kit, "component.activate", json!({"component": 0}));
    run(&mut kit, "component.metadata.set", json!({"component": "Kit", "bom_type": "purchased"}));
    run(&mut kit, "component.mass.set", json!({"component": "Kit", "mass_g": 2, "source": "catalogue"}));
    run(&mut kit, "file.save", json!({"path": dir.join("kit.solidcraft")}));
    for (k, (broken, moved, total)) in [(true, "Small", 2.5), (false, "Small", 2.5), (true, "Large", 3.5)].into_iter().enumerate() {
        let file = dir.join(format!("middle{k}.solidcraft"));
        let mut middle = Session::default();
        let c = run(&mut middle, "component.insert_design", json!({"path": dir.join("kit.solidcraft")}))["component"].clone();
        if broken {
            run(&mut middle, "component.break_link", json!({"component": c}));
        }
        run(&mut middle, "component.activate", json!({"component": 0}));
        let own = run(&mut middle, "component.from_bodies", json!({"bodies": [moved]}))["components"][0]["component"].clone();
        run(&mut middle, "occurrence.copy", json!({"component": own, "translate": [0, 60, 0]}));
        assert_link_mass(&mut middle, 0, total);
        run(&mut middle, "file.save", json!({"path": file}));
        let mut top = Session::default();
        let c = run(&mut top, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
        assert_link_mass(&mut top, c, total);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A body that kept its mass keeps it in the component it is moved to after Break Link: a Paste
/// New of that component has it too, and cleared there it goes from that body alone. Bodies that
/// shared one mass divide it by volume once they are parted. Break Link itself builds nothing
/// again: what is kept is no part of the model.
#[test]
fn a_body_moved_after_break_link_takes_its_declared_mass_along() {
    let dir = folder("break-link-moved");
    let (_, file) = two_screws(&dir, "sub.solidcraft");
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let feature = s.doc.links[&c].feature;
    let built = s.model.result(feature).unwrap().state.clone();
    run(&mut s, "component.break_link", json!({"component": c}));
    assert!(std::sync::Arc::ptr_eq(&built, &s.model.result(feature).unwrap().state), "not built again");
    run(&mut s, "component.activate", json!({"component": 0}));
    let body = s.model.state().bodies[0].name.clone();
    let own = run(&mut s, "component.from_bodies", json!({"bodies": [body]}));
    let own = own["components"][0]["component"].as_u64().unwrap();
    assert_link_mass(&mut s, own, 4.0);
    assert_link_mass(&mut s, c, 4.0);
    let listed = run(&mut s, "component.properties", json!({"component": own}))["declared"].clone();
    assert_eq!((&listed[0]["component"], &listed[0]["file"]), (&json!(own), &json!("sub.solidcraft")), "{listed}");
    let copy = run(&mut s, "component.paste_new", json!({"component": own, "translate": [0, 60, 0]}))["component"].as_u64().unwrap();
    assert_link_mass(&mut s, copy, 4.0);
    let undo = s.undo.len();
    let cleared = run(&mut s, "component.mass.set", json!({"component": own, "mass_g": null}));
    assert_eq!(cleared["changed"][0]["component"], json!(own), "{cleared}");
    assert_eq!(run(&mut s, "component.properties", json!({"component": own}))["total"]["mass_status"], "measured");
    assert_link_mass(&mut s, c, 4.0);
    assert_link_mass(&mut s, copy, 4.0);
    assert_eq!(run(&mut s, "component.mass.set", json!({"component": own, "mass_g": null}))["changed"], json!([]), "nothing more to clear");
    assert_eq!(s.undo.len(), undo + 1);

    // A bought kit of two bodies, one three times the other, declared at 2 g together.
    let mut kit = Session::default();
    run(&mut kit, "component.create", json!({"name": "Kit"}));
    run(&mut kit, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Small"}));
    run(&mut kit, "solid.box", json!({"length": 30, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Large"}));
    run(&mut kit, "component.activate", json!({"component": 0}));
    run(&mut kit, "component.metadata.set", json!({"component": "Kit", "bom_type": "purchased"}));
    run(&mut kit, "component.mass.set", json!({"component": "Kit", "mass_g": 2, "source": "catalogue"}));
    run(&mut kit, "file.save", json!({"path": dir.join("kit.solidcraft")}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": dir.join("kit.solidcraft")}))["component"].as_u64().unwrap();
    run(&mut s, "component.break_link", json!({"component": c}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let own = run(&mut s, "component.from_bodies", json!({"bodies": ["Small"]}));
    let own = own["components"][0]["component"].as_u64().unwrap();
    assert_link_mass(&mut s, own, 0.5);
    assert_link_mass(&mut s, c, 1.5);
    for (part, mass) in [(own, 0.5), (c, 1.5)] {
        let copy = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 60, 0]}))["component"].as_u64().unwrap();
        assert_link_mass(&mut s, copy, mass);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// What was declared a link further down keeps saying so after Break Link: a screw of the lowest
/// design weighs what that design says and names it, not the silent design it came through.
#[test]
fn break_link_names_the_design_that_declares_a_mass_further_down() {
    let dir = folder("break-link-further-down");
    let (_, low) = two_screws(&dir, "low.solidcraft");
    let mut mid = Session::default();
    run(&mut mid, "component.insert_design", json!({"path": low}));
    run(&mut mid, "file.save", json!({"path": dir.join("mid.solidcraft")}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": dir.join("mid.solidcraft")}))["component"].as_u64().unwrap();
    run(&mut s, "component.break_link", json!({"component": c}));
    assert_link_mass(&mut s, c, 8.0);
    let listed = run(&mut s, "component.properties", json!({"component": c}))["declared"].clone();
    assert_eq!((&listed[0]["file"], &listed[0]["source"]), (&json!("low.solidcraft"), &json!("catalogue A")), "{listed}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A design of two M5 screws declared at 4 g each and made of steel, saved as `name` in `dir`.
fn two_screws(dir: &Path, name: &str) -> (Session, PathBuf) {
    let mut sub = Session::default();
    for x in [0, 30] {
        let r = run(&mut sub, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [x, 0, 0]}));
        run(&mut sub, "component.mass.set", json!({"component": r["component"], "mass_g": 4, "source": "catalogue A"}));
        run(&mut sub, "component.material.set", json!({"component": r["component"], "material": "Steel"}));
    }
    let file = dir.join(name);
    run(&mut sub, "file.save", json!({"path": file}));
    (sub, file)
}

/// Paste New of a linked component is a copy without the link, so it keeps what Break Link keeps:
/// a copy of one placed twice weighs its screws' catalogue mass and is the same part in the bill
/// of materials, and stays so when the design changes and the links are updated; pasted into
/// another design it weighs the same. A bought design's own mass goes with its copy too.
#[test]
fn paste_new_keeps_what_break_link_keeps() {
    let dir = folder("paste-new-masses");
    let (mut sub, file) = two_screws(&dir, "sub.solidcraft");
    let mut s = Session::default();
    let r = run(&mut s, "component.insert_design", json!({"path": file, "name": "Linked"}));
    let c = r["component"].as_u64().unwrap();
    run(&mut s, "component.metadata.set", json!({"component": c, "part_number": "SUB-1"}));
    run(&mut s, "occurrence.copy", json!({"component": c, "translate": [0, 50, 0]}));
    let copy = run(&mut s, "component.paste_new", json!({"component": c, "translate": [0, 100, 0]}))["component"].as_u64().unwrap();
    assert!(copy != c && s.doc.links.len() == 1, "the copy is not linked");
    assert_link_mass(&mut s, copy, 8.0);
    let bom = run(&mut s, "assembly.bom", json!({}));
    let row = &bom["rows"][0];
    assert_eq!(bom["rows"].as_array().map(Vec::len), Some(1), "one part: {bom}");
    assert_eq!((&row["mass_g"], &row["mass_source"], &bom["total_mass_g"]), (&json!(8.0), &json!("catalogue A"), &json!(24.0)), "{bom}");
    let screw = sub.doc.parts.keys().next().copied().unwrap();
    run(&mut sub, "component.mass.set", json!({"component": screw, "mass_g": 5, "source": "catalogue B"}));
    run(&mut sub, "file.save", json!({}));
    run(&mut s, "component.update_links", json!({}));
    assert_link_mass(&mut s, c, 10.0);
    assert_link_mass(&mut s, copy, 8.0);

    let mut other = Session::default();
    other.doc_mut().name = "Other".into();
    s.doc_mut().name = "Source".into();
    let placed = s.doc.occurrences.iter().find(|o| o.component == c).unwrap().id;
    other.foreign_copy = crate::ForeignCopy::of(&s, Vec::new(), vec![vec![placed]]).ok().map(std::sync::Arc::new);
    run(&mut other, "component.paste_from_design", json!({}));
    let pasted = other.doc.components.iter().find(|c| c.name == "Linked").unwrap().id;
    assert!(other.doc.links.is_empty());
    assert_link_mass(&mut other, pasted, 10.0);

    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut part, "component.mass.set", json!({"component": 0, "mass_g": 50, "source": "module datasheet"}));
    run(&mut part, "file.save", json!({"path": dir.join("module.solidcraft")}));
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": dir.join("module.solidcraft")}))["component"].clone();
    run(&mut s, "component.metadata.set", json!({"component": c, "bom_type": "purchased"}));
    let copy = run(&mut s, "component.paste_new", json!({"component": c, "translate": [0, 50, 0]}))["component"].as_u64().unwrap();
    assert_link_mass(&mut s, copy, 50.0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A declared mass is what the supplier says, not what the shape gives: a body cut here keeps it,
/// linked or after Break Link, as a bought part of this design does. Cleared, the body weighs by
/// its material and the shape it has now.
#[test]
fn a_body_cut_after_break_link_keeps_its_declared_mass_until_it_is_cleared() {
    let dir = folder("break-link-cut");
    let (_, file) = two_screws(&dir, "sub.solidcraft");
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": c}));
    let whole = volume(&mut s);
    let cut = |s: &mut Session, z: i32| {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 3, "corner": [-10, -10, z], "operation": "cut"}));
        volume(s)
    };
    let linked = cut(&mut s, -20);
    assert!(linked < whole, "the cut takes some of a screw: {linked} of {whole}");
    assert_link_mass(&mut s, c, 8.0);
    run(&mut s, "component.break_link", json!({"component": c}));
    assert_link_mass(&mut s, c, 8.0);
    let now = cut(&mut s, -17);
    assert!(now < linked, "{now} of {linked}");
    assert_link_mass(&mut s, c, 8.0);
    run(&mut s, "component.mass.set", json!({"component": c, "mass_g": null}));
    let steel = solidcraft_doc::material_density("Steel").unwrap();
    assert_link_mass(&mut s, c, now * steel / 1000.0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A design whose link an older build broke has no record of what its bodies weighed: it opens
/// and weighs them by their material, as that build did. One that is still linked weighs its
/// declared masses, and breaking the link now keeps them.
#[test]
fn a_design_saved_after_break_link_by_an_older_build_opens() {
    let dir = folder("break-link-older");
    let (_, file) = two_screws(&dir, "sub.solidcraft");
    let mut s = Session::default();
    let c = run(&mut s, "component.insert_design", json!({"path": file}))["component"].as_u64().unwrap();
    let material = {
        run(&mut s, "component.break_link", json!({"component": c}));
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let removed = saved["features"].as_array_mut().unwrap().iter_mut().filter_map(|f| f.as_object_mut()?.remove("unlinked")).count();
        assert_eq!(removed, 1, "the record is on the Import");
        let mut old = Session::default();
        *old.doc_mut() = solidcraft_doc::Document::from_json(&saved.to_string()).unwrap();
        old.refresh();
        run(&mut old, "component.properties", json!({"component": c}))["total"].clone()
    };
    assert_eq!(material["mass_status"], "measured", "{material}");
    run(&mut s, "edit.undo", json!({}));
    let saved = s.doc.to_json();
    assert!(!saved.contains("\"unlinked\""), "a linked design saves what it did");
    let mut old = Session::default();
    *old.doc_mut() = solidcraft_doc::Document::from_json(&saved).unwrap();
    old.refresh();
    run(&mut old, "component.break_link", json!({"component": c}));
    assert_link_mass(&mut old, c, 8.0);
    let _ = std::fs::remove_dir_all(dir);
}
