use super::*;
#[test]
fn authored_library_search_is_bounded_and_concepts_are_not_runtime_presets() {
    let mut s = Session::default();
    for (kind, count) in [
        ("materials", 600),
        ("lighting", 280),
        ("environments", 280),
        ("surfaces", 48),
        ("hdr", 24),
        ("rigs", 24),
        ("scenes", 24),
        ("quality", 10),
    ] {
        let response = s.execute("render.library.list", &json!({"kind":kind,"limit":1})).unwrap();
        assert_eq!(response["total"], count);
        assert_eq!(response["items"].as_array().unwrap().len(), 1);
        assert_eq!(response["next_offset"], 1);
    }
    let response = s.execute("render.library.describe", &json!({"kind":"materials","id":"MAT-001"})).unwrap();
    assert_eq!(response["projection"]["status"], "specification_only");
    assert_eq!(response["resource"]["status"], "concept");
    for params in [
        json!({"limit":129}),
        json!({"limit":0}),
        json!({"offset":4097}),
        json!({"query":"x".repeat(257)}),
        json!({"kind":"not-a-kind"}),
        json!({"extra":true}),
    ] {
        assert!(s.execute("render.library.list", &params).is_err());
    }
    assert_eq!(s.execute("render.library.list", &json!({"kind":"surfaces","query":"SURF-001"})).unwrap()["total"], 1);
}

#[test]
fn held_selene_catalog_records_are_not_exposed_or_applied() {
    let mut s = Session::default();
    for kind in ["selene_appearances", "selene_shots"] {
        let listed = s.execute("render.library.list", &json!({"kind":kind})).unwrap();
        assert_eq!(listed["kind"], kind);
        assert_eq!(listed["total"], 0);
        assert!(listed["items"].as_array().unwrap().is_empty());
        assert!(listed["next_offset"].is_null());
    }
    for (kind, id) in [("selene_appearances", "SELENE-AP-001"), ("selene_shots", "SELENE-SHOT-001")] {
        assert!(s.execute("render.library.describe", &json!({"kind":kind,"id":id})).is_err());
    }
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Target"})).unwrap();
    let before = s.doc.to_json();
    let history = (s.revision, s.undo.len());
    assert!(s.execute("render.library.appearance.apply", &json!({"id":"SELENE-AP-001","variant":"uniform_opaque","bodies":["Target"]})).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert_eq!((s.revision, s.undo.len()), history);
}

#[test]
fn authored_hdr_orientation_matches_the_documented_longitude_origin() {
    use std::f64::consts::{PI, TAU};
    for u in [0.0, 0.125, 0.25, 0.5, 0.75, 0.999] {
        for rotation in [0.0, 0.3, -1.2] {
            let world_phi = TAU * (u - 0.5) + rotation;
            let native_u = ((world_phi - hdr_rotation(rotation, "test").unwrap()) / TAU).rem_euclid(1.0);
            let distance = (native_u - u).abs();
            assert!(distance.min(1.0 - distance) < 1e-12);
        }
    }
    assert_eq!(hdr_rotation(0.0, "test").unwrap(), PI);
    for v in [f64::NAN, f64::INFINITY, 1e7] {
        assert!(hdr_rotation(v, "test").is_err());
    }
}

#[test]
fn uniform_appearance_requires_acknowledged_projection_and_preserves_physical_data() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Target"})).unwrap();
    let before = s.doc.to_json();
    let before_value: Value = serde_json::from_str(&before).unwrap();
    let undo = s.undo.len();
    assert!(s.execute("render.library.appearance.apply", &json!({"id":"MAT-001","variant":"uniform_opaque","bodies":["Target"]})).is_err());
    assert_eq!(s.doc.to_json(), before);
    let reply = s.execute("render.library.appearance.apply", &json!({"id":"SURF-001","variant":"uniform_opaque","bodies":["Target"]})).unwrap();
    assert_eq!(reply["engineering_properties_unchanged"], true);
    // The middle of SURF-001's linear range, as sRGB codes.
    assert_eq!(reply["appearance"]["color"], json!([196, 202, 207]));
    let after: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(after["user_materials"], before_value["user_materials"]);
    assert_eq!(s.undo.len(), undo + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn studio_adapter_does_not_invent_passive_cards_calibration_or_extra_suns() {
    let mut s = Session::default();
    let request = json!({"id":"RIG-002","variant":"complete","center_mm":[10,20,30],"subject_extent_mm":100.0});
    let reply = s.execute("render.library.studio.prepare", &request).unwrap();
    let lighting: StudioLighting = serde_json::from_value(reply["lighting"].clone()).unwrap();
    assert_eq!(lighting.area_lights.iter().count(), 3);
    assert!(lighting.sun.is_none());
    for id in ["RIG-018", "RIG-019", "RIG-021", "RIG-023", "RIG-024"] {
        let mut p = request.clone();
        p["id"] = json!(id);
        assert!(s.execute("render.library.studio.prepare", &p).is_err());
    }
    let mut with_cards = request.clone();
    with_cards["id"] = json!("RIG-001");
    let complete = s.execute("render.library.studio.prepare", &with_cards).unwrap();
    assert_eq!(complete["stage"].as_array().unwrap().len(), 1);
    assert_eq!(complete["projection"]["passive_cards_omitted"], 0);
    let mut unknown_variant = with_cards.clone();
    unknown_variant["variant"] = json!("silently_drop_cards");
    assert!(s.execute("render.library.studio.prepare", &unknown_variant).is_err());
    with_cards["variant"] = json!("emitters_only");
    assert_eq!(s.execute("render.library.studio.prepare", &with_cards).unwrap()["projection"]["passive_cards_omitted"], 1);
    let mut sun = request;
    sun["id"] = json!("RIG-020");
    let reply = s.execute("render.library.studio.prepare", &sun).unwrap();
    let lighting: StudioLighting = serde_json::from_value(reply["lighting"].clone()).unwrap();
    let actual = lighting.sun.unwrap();
    assert!((actual.angular_radius_rad - 0.00465).abs() < 1e-12);
    assert!(actual.direction[2] > 0.0, "runtime direction points toward the sun, not along incoming photons");
}

#[test]
fn saved_passive_ground_keeps_cad_unchanged_and_is_revalidated_after_product_motion() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Subject"})).unwrap();
    let before = s.doc.clone();
    let history = s.undo.len();
    let request = json!({"name":"Stage","set":{"job":{"method":"cpu_raytrace","options":{"budget":"studio"}}}});
    s.execute("render.stage.ground", &request).unwrap();
    assert_eq!(s.undo.len(), history + 1);
    assert_eq!(s.doc.features, before.features);
    assert_eq!(s.doc.materials, before.materials);
    let setup = s.doc.render.setups["Stage"].clone();
    assert_eq!(setup.stage.len(), 1);
    let original = crate::product_scene::extract(&s).unwrap();
    assert_eq!(original.meshes.len(), 1);
    let mut staged = original.clone();
    super::super::staging::apply(&mut staged, &setup, "test").unwrap();
    assert_eq!(staged.meshes.len(), 2);
    assert!(Arc::ptr_eq(&staged.meshes[0].mesh, &original.meshes[0].mesh));
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.render.setups["Stage"], setup);
    assert!(s.execute("render.stage.ground", &request).is_err(), "never replace a stage silently");
    s.execute("render.stage.clear", &json!({"name":"Stage"})).unwrap();
    assert!(s.doc.render.setups["Stage"].stage.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.render.setups["Stage"], setup);
    let mut intersects = setup;
    let mut panel = intersects.stage.iter().next().unwrap().clone();
    panel.center_mm[2] = 0.0;
    intersects.stage = solidcraft_render::stage::Stage::new(vec![panel]).unwrap();
    assert!(super::super::staging::apply(&mut original.clone(), &intersects, "test").is_err());
}

#[test]
fn complete_authored_rig_keeps_passive_cards_nonemissive_and_scales_exactly_once() {
    let mut s = Session::default();
    let rig = json!({"id":"RIG-001","variant":"complete","center_mm":[10,20,30],"subject_extent_mm":100});
    let prepared = s.execute("render.library.studio.prepare", &rig).unwrap();
    assert_eq!(prepared["projection"]["passive_cards_omitted"], 0);
    assert_eq!(prepared["projection"]["passive_cards_included"], 1);
    assert_eq!(prepared["stage"][0]["center_mm"], json!([90.0, 10.0, 30.0]));
    let stage: solidcraft_render::stage::Stage = serde_json::from_value(prepared["stage"].clone()).unwrap();
    assert_eq!(stage.iter().next().unwrap().reflectance_linear, [0.75; 3]);
    let input = json!({"name":"Rig","set":{"job":{"method":"gpu_path","options":{}}},"rig":rig,"replace_lighting_and_environment":true});
    s.execute("render.library.studio.apply", &input).unwrap();
    assert_eq!(s.doc.render.setups["Rig"].stage, stage);
    assert!(s.doc.features.is_empty());
    assert!(s.doc.materials.is_empty());
    let mut emitter_only = rig;
    emitter_only["variant"] = json!("emitters_only");
    let projected = s.execute("render.library.studio.prepare", &emitter_only).unwrap();
    assert_eq!(projected["projection"]["passive_cards_omitted"], 1);
    assert_eq!(projected["stage"], json!([]));
}

#[test]
fn omitted_optional_pack_keeps_discovery_but_refuses_resource_mutation() {
    let mut session = Session::default();
    let before = session.doc.clone();
    let history = (session.revision, session.undo.len());
    let hdr = session.execute("render.library.list", &json!({"kind":"hdr","availability":"usable"})).unwrap();
    assert_eq!(hdr["total"], 0);
    assert!(
        texture_bytes("SURF-001/base_color", MapRole::BaseColor, 16 * 1024 * 1024, "test")
            .unwrap_err()
            .to_string()
            .contains("texture/HDR pack")
    );
    let request = json!({"id":"HDR-001","name":"No pack","set":{"job":{"method":"gpu_path","options":{}}}});
    assert!(session.execute("render.library.environment.apply", &request).unwrap_err().to_string().contains("texture/HDR pack"));
    assert!(session.execute("render.library.surface.bind", &json!({})).unwrap_err().to_string().contains("texture/HDR pack"));
    assert_eq!(session.doc, before);
    assert_eq!((session.revision, session.undo.len()), history);
}
