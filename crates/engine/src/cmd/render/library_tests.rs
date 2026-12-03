use super::*;
#[test]
fn authored_library_search_is_bounded_and_concepts_are_not_runtime_presets() {
    let mut s = Session::default();
    for (kind, count) in
        [("materials", 600), ("lighting", 280), ("environments", 280), ("surfaces", 48), ("hdr", 24), ("rigs", 24), ("scenes", 24), ("quality", 10)]
    {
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
    let hdr = session.execute("render.library.list", &json!({"kind":"hdr","availability":"usable"})).unwrap();
    assert_eq!(hdr["total"], 0);
    assert!(
        texture_bytes(&session, "SURF-001/base_color", MapRole::BaseColor, 16 * 1024 * 1024, "test")
            .unwrap_err()
            .to_string()
            .contains("texture/HDR pack")
    );
    let request = json!({"id":"HDR-001","name":"No pack","set":{"job":{"method":"gpu_path","options":{}}}});
    assert!(session.execute("render.library.environment.apply", &request).unwrap_err().to_string().contains("texture/HDR pack"));
    session.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Target"})).unwrap();
    let before = session.doc.clone();
    let history = (session.revision, session.undo.len());
    let bind = json!({"name":"No pack","set":{"job":{"method":"gpu_path","options":{}}},"surface":{"id":"SURF-001","body_index":0,"body_name":"Target","scale":1.0}});
    let error = session.execute("render.library.surface.bind", &bind).unwrap_err().to_string();
    assert!(error.contains("all four authored maps"), "{error}");
    assert_eq!(session.doc, before);
    assert_eq!((session.revision, session.undo.len()), history);
}

// --- Synthetic render providers (public-safe, self-authored) -------------------------------
//
// These inputs are invented for these tests: tiny catalog objects identify their items by
// `SURF-9xx`/`HDR-9xx`, and the asset bytes are literals. They are not the public catalog
// records or any optional binary pack.

use crate::render_provider::RenderProvider;
use std::collections::BTreeMap;

type CatalogEntry = (&'static [u8], &'static str);

fn leak(bytes: Vec<u8>) -> &'static [u8] {
    Box::leak(bytes.into_boxed_slice())
}

fn leak_str(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn digest(bytes: &[u8]) -> &'static str {
    leak_str(HdrId::of(bytes).to_string())
}

fn catalog_for(items: Value) -> CatalogEntry {
    let bytes = leak(serde_json::to_vec(&json!({"items": items})).unwrap());
    (bytes, digest(bytes))
}

fn zero_digest() -> &'static str {
    leak_str("0".repeat(64))
}

#[derive(Default, Clone)]
struct TestProvider {
    catalogs: BTreeMap<&'static str, CatalogEntry>,
    assets: BTreeMap<String, &'static [u8]>,
    catalog_errors: BTreeMap<&'static str, String>,
}

impl TestProvider {
    fn with_catalog(mut self, kind: &'static str, items: Value) -> Self {
        self.catalogs.insert(kind, catalog_for(items));
        self
    }
    fn with_raw_catalog(mut self, kind: &'static str, bytes: &'static [u8], sha256: &'static str) -> Self {
        self.catalogs.insert(kind, (bytes, sha256));
        self
    }
    fn with_asset(mut self, key: impl Into<String>, bytes: &'static [u8]) -> Self {
        self.assets.insert(key.into(), bytes);
        self
    }
    fn with_catalog_error(mut self, kind: &'static str, message: impl Into<String>) -> Self {
        self.catalog_errors.insert(kind, message.into());
        self
    }
}

impl RenderProvider for TestProvider {
    fn catalog(&self, kind: &str) -> std::result::Result<Option<CatalogEntry>, String> {
        if let Some(error) = self.catalog_errors.get(kind) {
            return Err(error.clone());
        }
        Ok(self.catalogs.get(kind).copied())
    }
    fn asset(&self, key: &str) -> std::result::Result<Option<&'static [u8]>, String> {
        Ok(self.assets.get(key).copied())
    }
    fn has_asset(&self, key: &str) -> bool {
        self.assets.contains_key(key)
    }
}

fn synthetic_surfaces(id: &str, name: &str) -> Value {
    json!([{
        "id": id,
        "name": name,
        "base_linear_low": [0.4, 0.4, 0.4],
        "base_linear_high": [0.6, 0.6, 0.6],
        "metallic": 0.0,
        "roughness": 0.5,
        "tile_mm": [10.0, 10.0]
    }])
}

fn tiny_png(rgba: [u8; 4]) -> Vec<u8> {
    solidcraft_render::png(1, 1, rgba.to_vec()).unwrap()
}

fn synthetic_surface_manifest(id: &str, maps: &[(&str, Vec<u8>); 4]) -> Value {
    let mut object = serde_json::Map::new();
    for (channel, bytes) in maps {
        object.insert(channel.to_string(), json!({"sha256": HdrId::of(bytes).to_string(), "size_bytes": bytes.len()}));
    }
    json!([{"id": id, "resource_version": "1.0.0", "maps": object}])
}

fn surface_provider_maps(id: &str, name: &str, maps: [(&'static str, Vec<u8>); 4]) -> TestProvider {
    let manifest = synthetic_surface_manifest(id, &maps);
    let mut provider = TestProvider::default().with_catalog("surfaces", synthetic_surfaces(id, name)).with_catalog("surface_manifest", manifest);
    for (channel, bytes) in maps {
        provider = provider.with_asset(format!("{id}/{channel}"), leak(bytes));
    }
    provider
}

fn surface_provider(id: &str, name: &str, base_color: &[u8]) -> TestProvider {
    surface_provider_maps(
        id,
        name,
        [
            ("base_color", base_color.to_vec()),
            ("normal_open_gl", tiny_png([128, 128, 255, 255])),
            ("roughness", tiny_png([80, 80, 80, 255])),
            ("metallic", tiny_png([0, 0, 0, 255])),
        ],
    )
}

fn full_surface_provider(id: &str, name: &str) -> TestProvider {
    surface_provider_maps(
        id,
        name,
        [
            ("base_color", tiny_png([200, 120, 60, 255])),
            ("normal_open_gl", tiny_png([128, 128, 255, 255])),
            ("roughness", tiny_png([80, 80, 80, 255])),
            ("metallic", tiny_png([0, 0, 0, 255])),
        ],
    )
}

fn synthetic_hdr() -> Vec<u8> {
    let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n-Y 2 +X 4\n".to_vec();
    for _ in 0..8 {
        bytes.extend_from_slice(&[128, 64, 32, 129]);
    }
    bytes
}

fn hdr_provider(id: &str, bytes: Vec<u8>) -> TestProvider {
    let sha = HdrId::of(&bytes).to_string();
    TestProvider::default()
        .with_catalog("hdr", json!([{"id": id, "name": "Synthetic HDR", "sha256": sha, "bytes": bytes.len(), "solar_disk": false}]))
        .with_asset(id, leak(bytes))
}

#[test]
fn session_default_has_no_render_provider_and_keeps_public_defaults() {
    let mut s = Session::default();
    assert!(s.render_provider().is_none());
    assert_eq!(s.execute("render.library.list", &json!({"kind":"materials","limit":1})).unwrap()["total"], 600);
    assert_eq!(s.execute("render.library.list", &json!({"kind":"hdr","availability":"usable"})).unwrap()["total"], 0);
    assert!(s.execute("render.library.preview", &json!({"id":"SURF-001"})).unwrap_err().to_string().contains("texture/HDR pack"));
}

#[test]
fn render_provider_catalog_is_session_scoped_and_missing_kinds_fall_back() {
    let provider = Arc::new(surface_provider("SURF-901", "Provider surface", b"provider A base"));
    let mut a = Session::default().with_render_provider(provider);
    let listed = a.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap();
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["items"][0]["id"], "SURF-901");
    assert_eq!(a.execute("render.library.describe", &json!({"kind":"surfaces","id":"SURF-901"})).unwrap()["resource"]["name"], "Provider surface");
    // A catalog the provider does not supply falls back to the public default.
    assert_eq!(a.execute("render.library.list", &json!({"kind":"materials","limit":1})).unwrap()["total"], 600);
    // A different session has neither the provider nor its parsed catalogs.
    let mut plain = Session::default();
    assert_eq!(plain.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap()["total"], 48);
}

#[test]
fn invalid_provider_catalog_is_refused_without_public_fallback() {
    let bytes = leak(serde_json::to_vec(&json!({"items": synthetic_surfaces("SURF-901", "Wrong digest")})).unwrap());
    let bad_sha = TestProvider::default().with_raw_catalog("surfaces", bytes, zero_digest());
    let mut s = Session::default().with_render_provider(Arc::new(bad_sha));
    let error = s.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap_err().to_string();
    assert!(error.contains("SHA-256"), "{error}");
    assert!(s.execute("render.library.list", &json!({"kind":"surfaces"})).is_err(), "the refusal is not cached as a fallback");

    let malformed_bytes = leak(b"not a catalog".to_vec());
    let malformed = TestProvider::default().with_raw_catalog("surfaces", malformed_bytes, digest(malformed_bytes));
    let mut s = Session::default().with_render_provider(Arc::new(malformed));
    let error = s.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap_err().to_string();
    assert!(error.contains("invalid"), "{error}");

    let errored = TestProvider::default().with_catalog_error("materials", "synthetic provider failure");
    let mut s = Session::default().with_render_provider(Arc::new(errored));
    let error = s.execute("render.library.list", &json!({"kind":"materials"})).unwrap_err().to_string();
    assert!(error.contains("synthetic provider failure"), "{error}");
}

#[test]
fn provider_asset_bytes_are_catalog_hash_verified() {
    let base = b"synthetic base color bytes".to_vec();
    let provider = Arc::new(surface_provider("SURF-901", "Provider surface", &base));
    let mut s = Session::default().with_render_provider(provider);
    let reply = s.execute("render.library.preview", &json!({"id":"SURF-901"})).unwrap();
    assert_eq!(reply["id"], "SURF-901");
    let bytes: Vec<u8> = serde_json::from_value(reply["bytes"].clone()).unwrap();
    assert_eq!(bytes, base);
    assert_eq!(reply["sha256"], HdrId::of(&base).to_string());
}

#[test]
fn provider_asset_tamper_missing_limits_and_paths_refuse() {
    let good = b"same length payload!".to_vec();
    let mut provider = surface_provider("SURF-901", "Provider surface", &good);
    provider = provider.with_asset("SURF-901/base_color", leak(b"same length payload?".to_vec()));
    let mut s = Session::default().with_render_provider(Arc::new(provider));
    let error = s.execute("render.library.preview", &json!({"id":"SURF-901"})).unwrap_err().to_string();
    assert!(error.contains("SHA-256"), "{error}");

    let mut provider = surface_provider("SURF-901", "Provider surface", &good);
    provider.assets.remove("SURF-901/base_color");
    let mut s = Session::default().with_render_provider(Arc::new(provider));
    let error = s.execute("render.library.preview", &json!({"id":"SURF-901"})).unwrap_err().to_string();
    assert!(error.contains("texture/HDR pack"), "{error}");

    let provider = Arc::new(surface_provider("SURF-901", "Provider surface", &good));
    let s = Session::default().with_render_provider(provider);
    let error = asset_bytes(&s, "SURF-901/base_color", good.len() as u64 - 1, "test").unwrap_err().to_string();
    assert!(error.contains("admission"), "{error}");
    for key in ["../SURF-901/base_color", "/tmp/SURF-901/base_color", "SURF-901/../base_color", "SURF-901\\base_color"] {
        assert!(asset_bytes(&s, key, 1024, "test").is_err(), "{key} was treated as a catalog key");
    }
}

#[test]
fn provider_hdr_asset_drives_a_real_environment_command_and_availability() {
    let bytes = synthetic_hdr();
    let provider = Arc::new(hdr_provider("HDR-901", bytes.clone()));
    let mut s = Session::default().with_render_provider(provider);
    let listed = s.execute("render.library.list", &json!({"kind":"hdr","availability":"usable"})).unwrap();
    assert_eq!(listed["total"], 1);
    let applied = s
        .execute("render.library.environment.apply", &json!({"id":"HDR-901","name":"Env","set":{"job":{"method":"gpu_path","options":{}}}}))
        .unwrap();
    assert_eq!(applied["id"], "HDR-901");
    assert_eq!(applied["self_contained"], true);
    assert!(s.doc.render.resources.required(&HdrId::of(&bytes)).is_ok());
}

#[test]
fn provider_catalogs_assets_and_errors_are_isolated_in_both_orderings() {
    let a = Arc::new(surface_provider("SURF-901", "Provider A", b"AAAA"));
    let b = Arc::new(surface_provider("SURF-902", "Provider B", b"BBBB"));
    let mut sa = Session::default().with_render_provider(a);
    let mut sb = Session::default().with_render_provider(b);

    let cross = |first: &mut Session, second: &mut Session| {
        let first_id = first.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap()["items"][0]["id"].clone();
        let second_id = second.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap()["items"][0]["id"].clone();
        assert_ne!(first_id, second_id);
        assert_eq!(first.execute("render.library.preview", &json!({"id":first_id})).unwrap()["id"], first_id);
        assert_eq!(second.execute("render.library.preview", &json!({"id":second_id})).unwrap()["id"], second_id);
    };
    cross(&mut sa, &mut sb);
    cross(&mut sb, &mut sa);
    cross(&mut sa, &mut sb);

    // A catalog error stays in the session that supplied it; the other session's public
    // default is neither replaced nor cached into the failing session.
    let broken = Arc::new(TestProvider::default().with_catalog_error("materials", "provider A materials invalid"));
    let mut bad = Session::default().with_render_provider(broken);
    let error = bad.execute("render.library.list", &json!({"kind":"materials"})).unwrap_err().to_string();
    assert!(error.contains("provider A materials invalid"), "{error}");
    assert_eq!(sb.execute("render.library.list", &json!({"kind":"materials","limit":1})).unwrap()["total"], 600);
    assert!(bad.execute("render.library.list", &json!({"kind":"materials"})).is_err());
}

#[test]
fn provider_survives_scratch_and_replace_design_but_a_serialized_design_does_not_supply_one() {
    let provider = Arc::new(surface_provider("SURF-901", "Provider surface", b"provider"));
    let mut s = Session::default().with_render_provider(provider);
    let mut scratch = s.scratch();
    assert!(scratch.render_provider().is_some());
    assert_eq!(scratch.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap()["items"][0]["id"], "SURF-901");

    // The receiver's host source is retained across a fresh design.
    s.replace_design(Session::default());
    assert!(s.render_provider().is_some());
    assert_eq!(s.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap()["items"][0]["id"], "SURF-901");

    // A receiver without one may adopt the explicitly constructed fresh session's source.
    let b = Arc::new(surface_provider("SURF-902", "Provider B", b"BBBB"));
    let mut none = Session::default();
    none.replace_design(Session::default().with_render_provider(b));
    assert_eq!(none.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap()["items"][0]["id"], "SURF-902");
}

fn surface_item(id: &str, name: &str) -> Value {
    synthetic_surfaces(id, name)[0].clone()
}

fn surface_manifest_item(id: &str, maps: &[(&str, Vec<u8>); 4]) -> Value {
    synthetic_surface_manifest(id, maps)[0].clone()
}

#[test]
fn provider_requires_all_four_selected_surface_maps_for_ads_and_binding() {
    let full_maps = [
        ("base_color", tiny_png([200, 120, 60, 255])),
        ("normal_open_gl", tiny_png([128, 128, 255, 255])),
        ("roughness", tiny_png([80, 80, 80, 255])),
        ("metallic", tiny_png([0, 0, 0, 255])),
    ];
    let partial_maps = [
        ("base_color", tiny_png([60, 120, 200, 255])),
        ("normal_open_gl", tiny_png([128, 128, 255, 255])),
        ("roughness", tiny_png([80, 80, 80, 255])),
        ("metallic", tiny_png([0, 0, 0, 255])),
    ];
    let mut provider = TestProvider::default()
        .with_catalog("surfaces", json!([surface_item("SURF-904", "Partial maps"), surface_item("SURF-905", "Other full maps")]))
        .with_catalog("surface_manifest", json!([surface_manifest_item("SURF-904", &partial_maps), surface_manifest_item("SURF-905", &full_maps)]))
        .with_asset("SURF-904/base_color", leak(partial_maps[0].1.clone()))
        .with_asset("SURF-904/normal_open_gl", leak(partial_maps[1].1.clone()))
        .with_asset("SURF-904/roughness", leak(partial_maps[2].1.clone()));
    for (channel, bytes) in full_maps {
        provider = provider.with_asset(format!("SURF-905/{channel}"), leak(bytes));
    }
    let mut s = Session::default().with_render_provider(Arc::new(provider));
    let listed = s.execute("render.library.list", &json!({"kind":"surfaces"})).unwrap();
    let variants = |id: &str| -> Vec<String> {
        listed["items"].as_array().unwrap().iter().find(|item| item["id"] == id).unwrap()["projection"]["variants"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    assert!(variants("SURF-904").iter().all(|v| v == "uniform_opaque"), "partial maps must not advertise mapped variants");
    assert!(variants("SURF-905").iter().any(|v| v == "gpu_planar_maps"), "all four maps must advertise mapped variants");

    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Target"})).unwrap();
    let request = json!({
        "name":"Bound",
        "set":{"width":4,"height":4,"job":{"method":"gpu_path","options":{}}},
        "surface":{"id":"SURF-905","body_index":0,"body_name":"Target","scale":1.0}
    });
    s.execute("render.library.surface.bind", &request).unwrap();
    let doc = s.doc.clone();
    let setup = s.doc.render.setups["Bound"].clone();
    let history = (s.revision, s.undo.len());
    let mut partial = request.clone();
    partial["surface"]["id"] = json!("SURF-904");
    let error = s.execute("render.library.surface.bind", &partial).unwrap_err().to_string();
    assert!(error.contains("all four authored maps") || error.contains("texture/HDR pack"), "{error}");
    assert!(Arc::ptr_eq(&doc, &s.doc), "a refused partial surface must not replace the document");
    assert_eq!(s.doc.render.setups["Bound"], setup, "the existing binding must survive");
    assert_eq!((s.revision, s.undo.len()), history);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn provider_all_four_surface_maps_bind_and_capture_in_real_preflight() {
    use solidcraft_render::job::{Admission, CancelToken, CpuHost, ImageExecutor, ImageHost, ImageRequest, ImageTask, ImageWork, JobOptions};
    // A protocol executor verifies captured inputs without probing a physical GPU.
    struct NumericalGpu;
    impl ImageExecutor for NumericalGpu {
        fn descriptor(&self) -> solidcraft_render::job::Result<solidcraft_render::ExecutorDescriptor> {
            let mut descriptor = CpuHost::cooperative().descriptor()?;
            descriptor.id = solidcraft_render::ExecutorId::new("gpu-path").unwrap();
            descriptor.profiles[0].features.extend([solidcraft_render::RenderFeature::Progressive, solidcraft_render::RenderFeature::Hdri]);
            Ok(descriptor)
        }
        fn admit(
            &self,
            scene: &solidcraft_render::ProductScene,
            request: &ImageRequest,
            options: JobOptions,
        ) -> solidcraft_render::job::Result<Admission> {
            options.validate()?;
            solidcraft_render::job::admit(scene, &ImageRequest { environment: None, textures: None, ..request.clone() })
        }
        fn begin(
            &self,
            scene: solidcraft_render::ProductScene,
            request: ImageRequest,
            _: JobOptions,
            cancel: CancelToken,
        ) -> solidcraft_render::job::Result<Box<dyn ImageWork>> {
            Ok(Box::new(ImageTask::new(scene, ImageRequest { environment: None, textures: None, ..request }, cancel)?))
        }
    }

    let provider = Arc::new(full_surface_provider("SURF-901", "Full surface"));
    let mut s = Session::default().with_render_provider(provider);
    s.set_render_job_host(Some(CpuHost::cooperative())).unwrap();
    s.register_render_job_host(ImageHost::with_executor(Arc::new(NumericalGpu)).unwrap()).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":20,"height":5,"body_name":"Target"})).unwrap();
    let request = json!({
        "name":"Bound",
        "set":{"width":4,"height":4,"job":{"method":"gpu_path","options":{}}},
        "surface":{"id":"SURF-901","body_index":0,"body_name":"Target","scale":1.0}
    });
    let bound = s.execute("render.library.surface.bind", &request).unwrap();
    assert_eq!(bound["name"], "Bound");
    let checked = s.execute("render.preflight", &json!({"setup":"Bound"})).unwrap();
    assert_eq!(checked["resolved"]["executor"], "gpu-path");
    assert_eq!(checked["textures"]["bodies"], 1);
    assert!(checked["textures"]["encoded_bytes"].as_u64().unwrap() >= 4, "all four maps were captured");
}
