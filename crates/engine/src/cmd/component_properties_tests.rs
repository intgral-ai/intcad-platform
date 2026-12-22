use crate::Session;
use serde_json::{Value, json};
use solidcore_record::Vec2;
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap()
}
fn close(actual: &Value, expected: f64) {
    assert!((actual.as_f64().unwrap() - expected).abs() < 1e-6, "{actual} != {expected}");
}
fn box_in(s: &mut Session, name: &str) -> (u64, u64, String) {
    let c = run(s, "component.create", json!({"name": name, "grounded": false}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let body = s.model.state().bodies.last().unwrap().name.clone();
    (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap(), body)
}

#[test]
fn assembly_counts_instances_and_resolves_original_materials() {
    let mut s = Session::default();
    let (component, occurrence, body) = box_in(&mut s, "Block");
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}));
    let rho = s.doc.density(&body);
    let root = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(root["body_count"], 2);
    close(&root["total"]["mass_g"], 2.0 * rho);
    close(&root["total"]["volume_mm3"], 2000.0);
    close(&root["total"]["center_of_mass"][0], 15.0);
    let first = run(&mut s, "component.properties", json!({"component": component}));
    assert_eq!(first["body_count"], 1);
    close(&first["total"]["center_of_mass"][0], 5.0);
    let second = run(&mut s, "occurrence.properties", json!({"occurrence": copy["occurrence"]}));
    close(&second["total"]["center_of_mass"][0], 25.0);
    assert_eq!(second["bodies"][0]["material"], "Steel");
    assert_eq!(first["path"], json!([occurrence]));
}

#[test]
fn mass_centroid_is_density_weighted_and_pending_moves_are_read_only() {
    let mut s = Session::default();
    let (a, oa, steel) = box_in(&mut s, "Steel block");
    run(&mut s, "material.assign", json!({"bodies": [steel], "material": "Steel"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (_, ob, plastic) = box_in(&mut s, "Plastic block");
    run(&mut s, "material.assign", json!({"bodies": [plastic], "material": "ABS Plastic"}));
    run(&mut s, "occurrence.move", json!({"occurrence": ob, "translate": [30, 0, 0], "capture": false}));
    let doc = s.doc.clone();
    let moves = s.pending_moves.clone();
    let r = run(&mut s, "component.properties", json!({"component": 0}));
    let ra = s.doc.density(&steel);
    let rb = s.doc.density(&plastic);
    close(&r["total"]["center_of_mass"][0], (5.0 * ra + 35.0 * rb) / (ra + rb));
    close(&r["total"]["bbox"]["max"][0], 40.0);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
    assert_eq!(s.pending_moves, moves);
    run(&mut s, "occurrence.move", json!({"occurrence": oa, "translate": [10, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
    let r = run(&mut s, "component.properties", json!({"component": a}));
    close(&r["total"]["center_of_mass"][0], 5.0);
    close(&r["total"]["center_of_mass"][1], 5.0);
}

#[test]
fn nested_instances_require_a_path_and_can_exclude_descendants() {
    let mut s = Session::default();
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    let parent = run(&mut s, "component.create", json!({"name": "Assembly"}));
    let (_, child_occurrence, _) = box_in(&mut s, "Child");
    let copy = run(&mut s, "occurrence.copy", json!({"component": parent["component"], "translate": [100, 0, 0]}));
    assert!(s.execute("occurrence.properties", &json!({"occurrence": child_occurrence})).is_err());
    let r = run(&mut s, "occurrence.properties", json!({"occurrence": child_occurrence, "path": [copy["occurrence"], child_occurrence]}));
    close(&r["total"]["center_of_mass"][0], 105.0);
    let r = run(&mut s, "component.properties", json!({"component": parent["component"]}));
    assert_eq!(r["body_count"], 1);
    let r = run(&mut s, "component.properties", json!({"component": parent["component"], "descendants": false}));
    assert_eq!(r["body_count"], 0);
    assert!(r["total"]["center_of_mass"].is_null());
    assert!(r["total"]["bbox"].is_null());
}

#[test]
fn body_reassignment_offsets_preserve_world_properties() {
    let mut s = Session::default();
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let body = s.model.state().bodies.first().unwrap().name.clone();
    let c = run(&mut s, "component.create", json!({"name": "Moved", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "translate": [100, 0, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": [body], "component": c["component"]}));
    let r = run(&mut s, "component.properties", json!({"component": c["component"]}));
    close(&r["total"]["center_of_mass"][0], 5.0);
}

fn panel_blank(s: &mut Session, width: f64, height: f64) {
    run(s, "sheet.manage_rules", json!({"name": "Panel 0.8", "thickness": "0.8", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [width, height]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Blank", "body_name": "Panel"}));
}

fn perforated_panel(s: &mut Session) {
    panel_blank(s, 20.0, 10.0);
    run(s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "1", "pattern": "square"}));
    run(s, "material.assign", json!({"bodies": ["Panel"], "material": "Steel"}));
}

/// Two radius-1 holes centred at (2, 2) and (12, 2), through a 20 x 10 x 0.8 blank.
fn perforated_panel_expected() -> (f64, f64, [f64; 3]) {
    let removed = 2.0 * std::f64::consts::PI * 0.8;
    let volume = 160.0 - removed;
    let area = 448.0 - 0.8 * std::f64::consts::PI;
    (volume, area, [(160.0 * 10.0 - removed * 7.0) / volume, (160.0 * 5.0 - removed * 2.0) / volume, 0.4])
}

#[test]
fn perforated_sheet_properties_include_holes_and_their_off_centre_volume_moment() {
    let mut s = Session::default();
    perforated_panel(&mut s);
    let (volume, area, center) = perforated_panel_expected();
    let density = s.doc.density("Panel");
    let doc = s.doc.clone();
    let undo = s.undo.len();
    for command in ["component.properties", "inspect.measure"] {
        let result = run(&mut s, command, json!({}));
        close(&result["total"]["volume_mm3"], volume);
        close(&result["total"]["mass_g"], volume * density / 1000.0);
        close(&result["total"]["area_mm2"], area);
        for (axis, expected) in center.iter().enumerate() {
            close(&result["bodies"][0]["center_of_mass"][axis], *expected);
        }
    }
    let inspected = run(&mut s, "document.inspect", json!({"measure": true}));
    close(&inspected["bodies"][0]["volume_mm3"], volume);
    close(&inspected["bodies"][0]["area_mm2"], area);
    for key in ["faces", "edges", "vertices"] {
        assert_eq!(inspected["bodies"][0][key], inspected["bodies"][0]["kernel"][key], "document.inspect retains kernel {key}");
    }
    assert!(inspected["bodies"][0].get("sheet_metal").is_none());
    let picked = run(&mut s, "inspect.measure", json!({"items": [{"type": "body", "name": "Panel"}]}));
    close(&picked["items"][0]["volume_mm3"], volume);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
    assert_eq!(s.undo.len(), undo, "measuring must not add an undo step");
}

#[test]
fn perforated_sheet_instances_keep_physical_properties_in_nested_world_placements() {
    let mut s = Session::default();
    let parent = run(&mut s, "component.create", json!({"name": "Subassembly", "grounded": false}));
    let child = run(&mut s, "component.create", json!({"name": "Sheet", "grounded": false}));
    perforated_panel(&mut s);
    let sheet_density = s.doc.density("Panel");
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": parent["component"], "translate": [40, 0, 0]}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": parent["occurrence"], "translate": [20, 0, 10], "axis": [0, 0, 1], "angle": "90 deg", "capture": false}),
    );
    box_in(&mut s, "Ballast");
    let ballast_body = s.model.state().bodies.last().unwrap().name.clone();
    run(&mut s, "material.assign", json!({"bodies": [ballast_body], "material": "Aluminum"}));
    let ballast_mass = s.doc.density(&ballast_body);
    let (volume, area, center) = perforated_panel_expected();
    let sheet_mass = volume * sheet_density / 1000.0;
    let first = [20.0 - center[1], center[0], 10.0 + center[2]];
    let second = [40.0 + center[0], center[1], center[2]];
    let doc = s.doc.clone();
    let moves = s.pending_moves.clone();
    let undo = s.undo.len();
    for (parent_occurrence, expected) in [(&parent["occurrence"], first), (&copy["occurrence"], second)] {
        let properties =
            run(&mut s, "occurrence.properties", json!({"occurrence": child["occurrence"], "path": [parent_occurrence, child["occurrence"]]}));
        close(&properties["total"]["volume_mm3"], volume);
        close(&properties["total"]["mass_g"], sheet_mass);
        close(&properties["total"]["area_mm2"], area);
        for (axis, coordinate) in expected.iter().enumerate() {
            close(&properties["total"]["center_of_mass"][axis], *coordinate);
        }
    }
    let properties = run(&mut s, "component.properties", json!({"component": "root"}));
    let mass = 2.0 * sheet_mass + ballast_mass;
    close(&properties["total"]["volume_mm3"], 2.0 * volume + 1000.0);
    close(&properties["total"]["mass_g"], mass);
    for axis in 0..3 {
        close(&properties["total"]["center_of_mass"][axis], (sheet_mass * (first[axis] + second[axis]) + ballast_mass * 5.0) / mass);
    }
    let measured = run(&mut s, "inspect.measure", json!({}));
    close(&measured["total"]["volume_mm3"], 2.0 * volume + 1000.0);
    close(&measured["total"]["mass_g"], mass);
    assert_eq!(measured["bodies"].as_array().unwrap().iter().filter(|b| b["sheet_metal"] == true).count(), 2);
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
    assert_eq!(s.pending_moves, moves);
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn perforated_sheet_centroid_follows_a_folded_panel_and_unfolds() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let mut s = Session::default();
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    panel_blank(&mut s, 30.0, 10.0);
    run(
        &mut s,
        "sheet.fold",
        json!({"points": [[10, 0, 0], [10, 10, 0]], "angle": "90 deg", "radius": "0.8", "position": "centerline", "fixed": [2, 5, 0]}),
    );
    let before = run(&mut s, "component.properties", json!({"component": "root"}));
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "0", "pattern": "square"}));
    let sheet = &s.model.state().sheets[0];
    let holes = sheet.perforation_holes(&sheet.perforations[0]).unwrap();
    assert_eq!(holes.len(), 2);
    // Fold boundaries carry kernel roundoff; keep the analytic centres and the
    // same sub-micrometre tolerance used by the property checks below.
    for (hole, expected) in holes.iter().zip([Vec2::new(1.0, 1.0), Vec2::new(21.0, 1.0)]) {
        assert!(hole.dist(expected) < 1e-6, "{hole:?} != {expected:?}");
    }
    // The right panel turns up by 90 degrees about a y-parallel bend axis at
    // z = radius + thickness. Its mid-plane is radius + thickness/2 from that axis.
    let allowance = FRAC_PI_2 * (0.8 + 0.44 * 0.8);
    let bend_start = 10.0 - allowance / 2.0;
    let right_hole = [bend_start + 1.2, 1.0, 1.6 + 21.0 - bend_start - allowance];
    let old_volume = before["total"]["volume_mm3"].as_f64().unwrap();
    let hole_volume = PI * 0.8;
    let volume = old_volume - 2.0 * hole_volume;
    let result = run(&mut s, "component.properties", json!({"component": "root"}));
    close(&result["total"]["volume_mm3"], volume);
    for (axis, left) in [1.0, 1.0, 0.4].iter().enumerate() {
        let old = before["total"]["center_of_mass"][axis].as_f64().unwrap();
        close(&result["total"]["center_of_mass"][axis], old + hole_volume * (2.0 * old - left - right_hole[axis]) / volume);
    }
    run(&mut s, "sheet.unfold", json!({}));
    let result = run(&mut s, "component.properties", json!({"component": "root"}));
    let volume = 240.0 - 2.0 * hole_volume;
    close(&result["total"]["volume_mm3"], volume);
    for (axis, expected) in [(240.0 * 15.0 - 2.0 * hole_volume * 11.0) / volume, (240.0 * 5.0 - 2.0 * hole_volume) / volume, 0.4].iter().enumerate() {
        close(&result["total"]["center_of_mass"][axis], *expected);
    }
}

#[test]
fn perforated_sheet_correction_rejects_invalid_metadata_without_partial_changes() {
    let mut s = Session::default();
    perforated_panel(&mut s);
    let state = s.model.state();
    let measured = solidcraft_kernel::measure(&state.bodies[0].body).unwrap();
    for pitch in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut sheet = state.sheets[0].clone();
        sheet.perforations[0].pitch = pitch;
        let mut actual = measured.clone();
        assert!(sheet.correct_perforation_properties(&mut actual, &solidcraft_doc::IDENTITY).is_err());
        assert_eq!(actual.volume, measured.volume);
        assert_eq!(actual.area, measured.area);
        assert_eq!(actual.centroid, measured.centroid);
    }
    let mut scaled = solidcraft_doc::IDENTITY;
    scaled[0][0] = 2.0;
    let mut sheared = solidcraft_doc::IDENTITY;
    sheared[0][1] = 0.5;
    for placement in [scaled, sheared] {
        let mut actual = measured.clone();
        assert!(state.sheets[0].correct_perforation_properties(&mut actual, &placement).is_err());
        assert_eq!((actual.volume, actual.area, actual.centroid), (measured.volume, measured.area, measured.centroid));
    }
}

#[test]
fn perforated_sheet_body_transfer_preserves_world_mass_and_centroid() {
    let mut s = Session::default();
    perforated_panel(&mut s);
    let moved = run(&mut s, "component.create", json!({"name": "MovedSheet", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": moved["occurrence"], "translate": [100, 0, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Panel"], "component": moved["component"]}));
    let (volume, _, center) = perforated_panel_expected();
    let mass = volume * s.doc.density("Panel") / 1000.0;
    for command in ["component.properties", "inspect.measure"] {
        let result = run(&mut s, command, json!({"component": "root"}));
        close(&result["total"]["volume_mm3"], volume);
        close(&result["total"]["mass_g"], mass);
        for (axis, expected) in center.iter().enumerate() {
            close(&result["bodies"][0]["center_of_mass"][axis], *expected);
        }
    }
}

#[test]
fn perforated_sheet_inertia_removes_analytic_hole_cylinders_and_turns_with_the_sheet() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Sheet", "grounded": false}));
    perforated_panel(&mut s);
    let (volume, _, center) = perforated_panel_expected();
    let old_center = [10.0, 5.0, 0.4];
    let mut expected = [[0.0; 3]; 3];
    let dimensions: [f64; 3] = [20.0, 10.0, 0.8];
    for i in 0..3 {
        expected[i][i] = 160.0 * (dimensions[(i + 1) % 3].powi(2) + dimensions[(i + 2) % 3].powi(2)) / 12.0;
    }
    let hole_volume = std::f64::consts::PI * 0.8;
    let own = [hole_volume * (3.0 + 0.64) / 12.0, hole_volume * (3.0 + 0.64) / 12.0, hole_volume / 2.0];
    for hole in [[2.0, 2.0, 0.4], [12.0, 2.0, 0.4]] {
        let d = [0, 1, 2].map(|i| hole[i] - old_center[i]);
        let d2: f64 = d.iter().map(|v| v * v).sum();
        for i in 0..3 {
            for j in 0..3 {
                expected[i][j] -= if i == j { own[i] + hole_volume * d2 } else { 0.0 } - hole_volume * d[i] * d[j];
            }
        }
    }
    let d = [0, 1, 2].map(|i| center[i] - old_center[i]);
    let d2: f64 = d.iter().map(|v| v * v).sum();
    for i in 0..3 {
        for j in 0..3 {
            expected[i][j] = (expected[i][j] - volume * (if i == j { d2 } else { 0.0 } - d[i] * d[j])) * s.doc.density("Panel") / 1000.0;
        }
    }
    let first = run(&mut s, "component.properties", json!({}));
    tensor_close(&first["total"]["inertia_g_mm2"], expected, 1e-9);
    let verify_assembly = |s: &mut Session, tensor: [[f64; 3]; 3], center: [f64; 3]| {
        let assembly = run(s, "assembly.mass_properties", json!({}));
        let occurrence = assembly["occurrences"].as_array().unwrap().iter().find(|o| o["occurrence"] == c["occurrence"]).unwrap();
        let mass = &occurrence["mass"];
        assert!((mass["mass_kg"].as_f64().unwrap() - volume * s.doc.density("Panel") * 1e-6).abs() < 1e-12);
        for (axis, coordinate) in center.iter().enumerate() {
            close(&mass["center_of_mass_mm"][axis], *coordinate);
        }
        tensor_close(&mass["inertia_world_kg_mm2"], tensor.map(|row| row.map(|value| value / 1000.0)), 1e-9);
    };
    verify_assembly(&mut s, expected, center);
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": c["occurrence"], "translate": [100, 40, 10], "axis": [0, 0, 1], "angle": "90 deg", "capture": false}),
    );
    let turned = run(&mut s, "component.properties", json!({}));
    let rotation = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let rotated = solidcraft_geom::inertia::transformed(&expected, &rotation);
    tensor_close(&turned["total"]["inertia_g_mm2"], rotated, 1e-9);
    verify_assembly(&mut s, rotated, [100.0 - center[1], 40.0 + center[0], 10.0 + center[2]]);
}

#[test]
fn properties_reject_hostile_identifiers_and_options() {
    let mut s = Session::default();
    let (_, occurrence, _) = box_in(&mut s, "Block");
    for p in [json!({"component": []}), json!({"component": "missing"}), json!({"descendants": 1})] {
        assert!(s.execute("component.properties", &p).is_err());
    }
    for path in [json!([]), json!(["bad"]), json!([0]), json!(vec![occurrence; 65])] {
        assert!(s.execute("occurrence.properties", &json!({"occurrence": occurrence, "path": path})).is_err());
    }
    for about in [json!("origin"), json!([1, 2]), json!([1, 2, "z"]), json!([f64::MAX, 0, 0]), json!({"x": 1})] {
        assert!(s.execute("component.properties", &json!({"about": about})).is_err(), "{about}");
    }
}

fn tensor(v: &Value) -> [[f64; 3]; 3] {
    [0, 1, 2].map(|r| [0, 1, 2].map(|c| v[r][c].as_f64().unwrap_or_else(|| panic!("no [{r}][{c}] in {v}"))))
}

fn tensor_close(actual: &Value, want: [[f64; 3]; 3], rel: f64) {
    let got = tensor(actual);
    let scale = want.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs()));
    for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
        assert!((g - w).abs() <= rel * scale, "{got:?} != {want:?}");
    }
}

/// #8095: a 10 × 20 × 30 mm steel box's inertia tensor about its centre of mass is
/// m (b² + c²) / 12 … on the diagonal, its principal axes are its edges, and turning its
/// placement turns the tensor with it.
#[test]
fn box_inertia_matches_the_closed_form_and_turns_with_its_placement() {
    let mut s = Session::default();
    let c = run(&mut s, "component.create", json!({"name": "Block", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
    let r = run(&mut s, "component.properties", json!({"component": c["component"]}));
    let total = &r["total"];
    close(&total["bbox"]["max"][1], 20.0);
    let m = total["mass_g"].as_f64().unwrap();
    close(&total["mass_g"], 6000.0 * s.doc.density("Block") / 1000.0);
    let (a, b, h) = (10.0, 20.0, 30.0);
    let (ixx, iyy, izz) = (m * (b * b + h * h) / 12.0, m * (a * a + h * h) / 12.0, m * (a * a + b * b) / 12.0);
    tensor_close(&total["inertia_g_mm2"], [[ixx, 0.0, 0.0], [0.0, iyy, 0.0], [0.0, 0.0, izz]], 1e-9);
    tensor_close(&r["bodies"][0]["inertia_g_mm2"], [[ixx, 0.0, 0.0], [0.0, iyy, 0.0], [0.0, 0.0, izz]], 1e-9);
    // Smallest first: about the longest edge (z), largest about the shortest (x).
    for (k, want) in [izz, iyy, ixx].into_iter().enumerate() {
        assert!((total["principal_moments_g_mm2"][k].as_f64().unwrap() - want).abs() < 1e-9 * ixx, "{total}");
    }
    // Right-handed: z × y is −x.
    assert_eq!(total["principal_axes"], json!([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]));
    for (k, want) in [5.0, 10.0, 15.0].iter().enumerate() {
        close(&total["first_moment_g_mm"][k], m * want);
    }
    // A quarter turn about z swaps the x and y moments; the principal moments stay.
    run(&mut s, "occurrence.move", json!({"occurrence": c["occurrence"], "axis": [0, 0, 1], "angle": "90 deg", "capture": false}));
    let turned = run(&mut s, "component.properties", json!({"component": c["component"]}));
    tensor_close(&turned["total"]["inertia_g_mm2"], [[iyy, 0.0, 0.0], [0.0, ixx, 0.0], [0.0, 0.0, izz]], 1e-9);
    assert_eq!(turned["total"]["principal_moments_g_mm2"], total["principal_moments_g_mm2"]);
    let x_axis = &turned["total"]["principal_axes"][2];
    assert!(x_axis[0].as_f64().unwrap().abs() < 1e-9 && (x_axis[1].as_f64().unwrap().abs() - 1.0).abs() < 1e-9, "{turned}");
}

/// #8095: an assembly's tensor adds each placement's own about the shared centre of mass by
/// parallel axes, and `about` takes it about any point; a cylinder's comes from its
/// tessellation, close to m r² / 2 about its axis.
#[test]
fn assembly_inertia_adds_placements_by_parallel_axes_and_about_any_point() {
    let mut s = Session::default();
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    let (component, _, body) = box_in(&mut s, "Block");
    run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}));
    let root = run(&mut s, "component.properties", json!({"component": "root", "about": [0, 0, 0]}));
    let total = &root["total"];
    let m = s.doc.density(&body);
    close(&total["mass_g"], 2.0 * m);
    // Each 10 mm cube: m (10² + 10²) / 12 on its diagonal; each sits 10 mm along x from (15, 5, 5).
    let own = m * 200.0 / 12.0;
    let at_centre = [[2.0 * own, 0.0, 0.0], [0.0, 2.0 * own + 2.0 * m * 100.0, 0.0], [0.0, 0.0, 2.0 * own + 2.0 * m * 100.0]];
    tensor_close(&total["inertia_g_mm2"], at_centre, 1e-9);
    // About the origin: the parallel-axis term of the whole mass at (15, 5, 5).
    let (mm, cv) = (2.0 * m, [15.0, 5.0, 5.0]);
    let c2: f64 = cv.iter().map(|x| x * x).sum();
    let at_origin = [0, 1, 2].map(|r| [0, 1, 2].map(|k| at_centre[r][k] + mm * (if r == k { c2 } else { 0.0 } - cv[r] * cv[k])));
    assert_eq!(total["inertia_about"]["point"], json!([0.0, 0.0, 0.0]));
    tensor_close(&total["inertia_about"]["inertia_g_mm2"], at_origin, 1e-9);
    assert!(total.get("inertia_about").is_some() && run(&mut s, "component.properties", json!({}))["total"].get("inertia_about").is_none());

    let mut s = Session::default();
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 10, "body_name": "Pin"}));
    let r = run(&mut s, "component.properties", json!({}));
    let (m, r2) = (r["total"]["mass_g"].as_f64().unwrap(), 64.0);
    let i = tensor(&r["total"]["inertia_g_mm2"]);
    assert!((i[2][2] - m * r2 / 2.0).abs() < 1e-3 * m * r2 / 2.0, "{i:?}");
    assert!((i[0][0] - m * (3.0 * r2 + 100.0) / 12.0).abs() < 1e-3 * i[0][0], "{i:?}");
}

/// #8095: an open surface has no volume, so no tensor; the closed bodies beside it keep theirs.
#[test]
fn open_bodies_have_no_inertia_and_leave_the_closed_ones_alone() {
    let mut s = Session::default();
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Profile"})),
        ("sketch.line", json!({"points": [[30, 0], [30, 40]], "ids": ["side"]})),
        ("sketch.finish", json!({})),
        ("surface.revolve", json!({"sketch": "Profile", "curves": ["side"], "axis": "y", "angle": "270 deg", "body_name": "Tube"})),
    ] {
        run(&mut s, command, params);
    }
    let open = run(&mut s, "component.properties", json!({"about": [1, 2, 3]}));
    assert_eq!(open["bodies"][0]["inertia_g_mm2"], Value::Null);
    for key in ["inertia_g_mm2", "principal_moments_g_mm2", "principal_axes"] {
        assert_eq!(open["total"][key], Value::Null, "{key}");
    }
    assert_eq!(open["total"]["inertia_about"]["inertia_g_mm2"], Value::Null);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Box"}));
    let both = run(&mut s, "component.properties", json!({}));
    let m = both["total"]["mass_g"].as_f64().unwrap();
    tensor_close(&both["total"]["inertia_g_mm2"], [[m * 200.0 / 12.0, 0.0, 0.0], [0.0, m * 200.0 / 12.0, 0.0], [0.0, 0.0, m * 200.0 / 12.0]], 1e-9);
}

#[test]
fn compact_exponentially_instanced_assembly_refuses_partial_totals() {
    let mut s = Session::default();
    let mut last_occurrence = 0;
    // Only 17 component definitions and 34 occurrences, but over 100000 placements.
    for _ in 0..17 {
        let parent = s.active_component;
        let component = s.doc_mut().add_component(None, parent).unwrap();
        last_occurrence = s.doc_mut().add_occurrence(component, parent, solidcraft_doc::IDENTITY).unwrap();
        s.active_component = component;
    }
    for command in ["component.properties", "occurrence.properties"] {
        let error = s.execute(command, &json!({"component": 0, "occurrence": last_occurrence})).unwrap_err();
        assert!(error.to_string().contains("traversal limits"), "{error}");
    }
}

#[test]
fn excessively_nested_assembly_refuses_partial_totals() {
    let mut s = Session::default();
    for _ in 0..65 {
        let parent = s.active_component;
        s.active_component = s.doc_mut().add_component(None, parent).unwrap();
    }
    let error = s.execute("component.properties", &json!({"component": 0})).unwrap_err();
    assert!(error.to_string().contains("traversal limits"), "{error}");
}

/// #532: a product BOM needs materials outside the built-in library (walnut, polypropylene,
/// rubber, leather). A user-defined material with its density is assigned like a built-in one
/// and sets the body's mass: a 10 mm walnut cube at 0.65 g/cm³ weighs 0.65 g.
#[test]
fn user_defined_material_sets_the_body_mass() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Slat"}));
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    run(&mut s, "material.assign", json!({"bodies": ["Slat"], "material": "Walnut"}));
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["bodies"][0]["material"], "Walnut", "{props}");
    close(&props["bodies"][0]["density_g_cm3"], 0.65);
    close(&props["total"]["mass_g"], 0.65);
}

/// A design file path in a fresh temporary folder (removed by the caller).
fn temp_design(tag: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-user-material-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("design.solidcraft").to_string_lossy().to_string();
    (dir, path)
}

fn mass(s: &mut Session) -> Value {
    run(s, "component.properties", json!({"component": "root"}))["total"]["mass_g"].clone()
}

/// #532: a design's own material is listed after the library, gives its bodies its look, and
/// can be edited (density and name: the bodies follow) and deleted; each step is undoable.
#[test]
fn user_defined_material_is_edited_renamed_and_deleted() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Pad"}));
    assert!(s.execute("material.edit", &json!({"material": "Rubber", "density_g_cm3": 1.2})).is_err(), "nothing to edit yet");
    let created = run(&mut s, "material.create", json!({"name": "Rubber", "density_g_cm3": 1.5, "color": "#1c1c1c"}));
    assert_eq!(created["appearance"]["color"], "#1c1c1c", "{created}");
    let list = run(&mut s, "material.list", json!({}));
    // The grade library's stock grades follow; they are not the design's.
    let materials: Vec<&Value> = list["materials"].as_array().unwrap().iter().filter(|m| m["kind"] != "library_grade").collect();
    assert_eq!(materials.len(), solidcraft_doc::MATERIALS.len() + 1);
    let rubber = materials.last().unwrap();
    assert_eq!((rubber["name"].as_str(), rubber["user"].as_bool()), (Some("Rubber"), Some(true)));

    // Assigned (in any case), it sets the mass and the body's colour.
    run(&mut s, "material.assign", json!({"bodies": ["Pad"], "material": "rubber"}));
    close(&mass(&mut s), 1.5);
    let pad = s.model.state().body("Pad").unwrap().clone();
    let grey = 28.0 / 255.0;
    assert_eq!(s.doc.body_color(&pad), Some([grey, grey, grey]));

    // A new density changes the mass; a new name carries the body with it.
    run(&mut s, "material.edit", json!({"material": "Rubber", "density_g_cm3": 1.2, "name": "Foot Rubber"}));
    close(&mass(&mut s), 1.2);
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["bodies"][0]["material"], "Foot Rubber");
    run(&mut s, "edit.undo", json!({}));
    close(&mass(&mut s), 1.5);
    assert_eq!(s.doc.materials.get("Pad").map(String::as_str), Some("Rubber"));
    run(&mut s, "edit.redo", json!({}));

    // A material in use is not deleted unless its bodies get another one.
    let refused = s.execute("material.delete", &json!({"material": "Foot Rubber"})).unwrap_err().to_string();
    assert!(refused.contains("body `Pad`"), "{refused}");
    run(&mut s, "material.delete", json!({"material": "Foot Rubber", "replace": "Oak"}));
    close(&mass(&mut s), 0.75);
    assert!(s.doc.user_materials.is_empty());
    assert!(s.execute("material.assign", &json!({"bodies": ["Pad"], "material": "Foot Rubber"})).is_err());
    run(&mut s, "edit.undo", json!({}));
    close(&mass(&mut s), 1.2);
}

/// #532: names and densities are checked before anything changes.
#[test]
fn user_defined_material_refuses_bad_names_and_densities() {
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    let doc = s.doc.clone();
    for p in [
        json!({"name": "Steel", "density_g_cm3": 1.0}),
        json!({"name": "walnut", "density_g_cm3": 1.0}),
        json!({"name": "  ", "density_g_cm3": 1.0}),
        json!({"name": "x".repeat(129), "density_g_cm3": 1.0}),
        json!({"name": "Leather", "density_g_cm3": 0}),
        json!({"name": "Leather", "density_g_cm3": -1}),
        json!({"name": "Leather", "density_g_cm3": 1e9}),
        json!({"name": "Leather", "density_g_cm3": "heavy"}),
        json!({"name": "Leather"}),
        json!({"name": "Leather", "density_g_cm3": 0.9, "color": "#zzzzzz"}),
        json!({"name": "Leather", "density_g_cm3": 0.9, "appearance": "No Such Look"}),
        json!({"name": "Leather", "density_g_cm3": 0.9, "opacity": 0.5}),
    ] {
        assert!(s.execute("material.create", &p).is_err(), "{p}");
    }
    for p in [
        json!({"material": "Steel", "density_g_cm3": 1.0}),
        json!({"material": "Walnut", "name": "Oak"}),
        json!({"material": "Walnut", "density_g_cm3": 0}),
    ] {
        assert!(s.execute("material.edit", &p).is_err(), "{p}");
    }
    assert_eq!(*s.doc, *doc);
}

/// #532: a design's materials are saved with it: after reopening, the bodies keep their
/// material, its density and its look.
#[test]
fn user_defined_material_survives_save_and_reopen() {
    let (dir, path) = temp_design("saved");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Tab"}));
    run(&mut s, "material.create", json!({"name": "Leather", "density_g_cm3": 0.86, "appearance": "Rubber - Black"}));
    run(&mut s, "material.assign", json!({"bodies": ["Tab"], "material": "Leather"}));
    run(&mut s, "file.save", json!({"path": path}));
    assert!(s.doc.to_json().contains(&format!("\"{}\"", solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT))));

    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["bodies"][0]["material"], "Leather", "{props}");
    close(&props["total"]["mass_g"], 0.86);
    assert_eq!(s.doc.material_look("Leather").map(|l| l.name), Some("Rubber - Black".to_string()));
    run(&mut s, "material.edit", json!({"material": "Leather", "density_g_cm3": 0.9}));
    close(&mass(&mut s), 0.9);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #532: designs from before user materials open unchanged: built-in assignments keep their
/// densities and a design without its own materials saves no `user_materials`. A damaged
/// file's unusable density falls back to the default instead of producing nonsense masses, and
/// the body reads as the default material.
#[test]
fn designs_without_user_materials_open_unchanged() {
    let (dir, path) = temp_design("legacy");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    let mut legacy: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(legacy.get("user_materials").is_none());
    legacy["format"] = json!("solidcraft/16");
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    close(&mass(&mut s), 7.85);
    assert!(s.doc.user_materials.is_empty());
    assert!(s.execute("material.delete", &json!({"material": "Steel"})).is_err(), "no design materials: nothing to delete");

    // Weighed as before, at the default density: a body without a usable material has no
    // mass otherwise.
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    legacy["user_materials"] = json!([{"name": "Broken", "density": -3.0, "appearance": {"name": "Broken", "color": [1, 2, 3], "opacity": 9.0}}]);
    legacy["materials"] = json!({"Plate": "Broken"});
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    run(&mut s, "doc.open", json!({"path": path}));
    close(&mass(&mut s), solidcraft_doc::DEFAULT_DENSITY);
    // #4783: it reads as the material it weighs; the file's assignment is kept as it is.
    let props = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(props["bodies"][0]["material"], "Default", "{props}");
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["bodies"][0]["material"], "Default", "{measured}");
    close(&measured["bodies"][0]["density_g_cm3"], solidcraft_doc::DEFAULT_DENSITY);
    assert_eq!(s.doc.materials.get("Plate").map(String::as_str), Some("Broken"));
    assert_eq!(s.doc.material_look("Broken").map(|l| l.opacity), Some(1.0));
    // Assigning the default material, in any case, clears the damaged assignment.
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "default"}));
    assert!(!s.doc.materials.contains_key("Plate"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #532: configuration material cells take a design's own material and follow its rename.
#[test]
fn configurations_switch_to_a_user_defined_material() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Slat"}));
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    run(&mut s, "config.configure", json!({"materials": ["Slat"]}));
    run(&mut s, "config.row", json!({"name": "Walnut", "values": {"material:Slat": "walnut"}}));
    run(&mut s, "config.activate", json!({"row": "Walnut"}));
    close(&mass(&mut s), 0.65);
    // A row of the default material, in any case, clears the assignment.
    run(&mut s, "config.row", json!({"name": "Plain", "values": {"material:Slat": "default"}}));
    run(&mut s, "config.activate", json!({"row": "Plain"}));
    assert!(!s.doc.materials.contains_key("Slat"));
    run(&mut s, "material.edit", json!({"material": "Walnut", "name": "Black Walnut"}));
    run(&mut s, "config.activate", json!({"row": "Default"}));
    run(&mut s, "config.activate", json!({"row": "Walnut"}));
    assert_eq!(s.doc.materials.get("Slat").map(String::as_str), Some("Black Walnut"));
    run(&mut s, "material.delete", json!({"material": "Black Walnut", "replace": "Default"}));
    assert!(!s.doc.materials.contains_key("Slat"));
}

/// The grade library's stock grades, by short grade, with each one's density in g/cm³: the
/// metals and plastics shops commonly stock, from reviewed reference cards, then seven common
/// stock grades read from supplier datasheets.
const LIBRARY_GRADES: [(&str, f64); 26] = [
    ("304", 7.9),
    ("6061-T6", 2.7),
    ("Ti-6Al-4V", 4.43),
    ("C11000", 8.91292931669),
    ("C36000", 8.49773074603),
    ("C93200", 8.91292931669),
    ("Nickel 200", 8.9),
    ("C45", 7.8),
    ("ABS", 1.04),
    ("POM-C", 1.41),
    ("PEEK", 1.31),
    ("PC", 1.19),
    ("PA6", 1.14),
    ("PTFE", 2.15),
    ("PP", 0.91),
    ("PE-HD", 0.96),
    ("PMMA", 1.19),
    ("PVC", 1.4),
    ("PA12", 0.93),
    ("5052-H32", 2.68),
    ("316/316L", 8.03),
    ("S235JR", 7.85),
    ("ASTM A36", 7.85),
    ("DC01", 7.85),
    ("PA66", 1.15),
    ("PA66-GF30", 1.36),
];

/// The entries of `material.list` named `name` (in any case).
fn listed(s: &mut Session, name: &str) -> Vec<Value> {
    let list = run(s, "material.list", json!({}));
    list["materials"].as_array().unwrap().iter().filter(|m| m["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))).cloned().collect()
}

/// `material.list` offers the grade library's stock grades after the built-in materials and the
/// design's own, as `library_grade` entries named by their short grade, each with its density,
/// designation and sources; a laser-sintering powder says it is for that process only. Reference
/// cards that are not stock (lunar soil simulants, fibres) and cards without a density are not
/// offered. The built-in entries are unchanged.
#[test]
fn material_list_offers_the_grade_librarys_stock_grades_after_the_built_in_and_design_materials() {
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    let list = run(&mut s, "material.list", json!({}));
    let materials = list["materials"].as_array().unwrap();
    let built_in = solidcraft_doc::MATERIALS.len();
    assert_eq!(materials.len(), built_in + 1 + LIBRARY_GRADES.len(), "{list}");
    for (row, (name, density)) in materials.iter().zip(solidcraft_doc::MATERIALS) {
        assert_eq!(*row, json!({"name": name, "density_g_cm3": density}));
    }
    let walnut = &materials[built_in];
    assert_eq!((walnut["name"].as_str(), walnut["user"].as_bool(), walnut.get("kind")), (Some("Walnut"), Some(true), None), "{walnut}");
    let grades = &materials[built_in + 1..];
    let named: Vec<(&str, f64)> = grades.iter().map(|g| (g["name"].as_str().unwrap(), g["density_g_cm3"].as_f64().unwrap())).collect();
    assert_eq!(named, LIBRARY_GRADES, "{list}");
    for g in grades {
        assert_eq!(g["kind"], "library_grade", "{g}");
        assert!(g["designation"].as_str().is_some_and(|d| !d.trim().is_empty()), "{g}");
        assert!(matches!(g["family"].as_str(), Some("metal" | "polymer")), "{g}");
        let sources = g["sources"].as_array().unwrap_or_else(|| panic!("sources: {g}"));
        assert!(!sources.is_empty(), "{g}");
        for source in sources {
            assert!(source["id"].as_str().is_some_and(|t| !t.is_empty()) && source["title"].as_str().is_some_and(|t| !t.is_empty()), "{g}");
            assert!(source["reference"].as_str().is_some_and(|r| r.starts_with("https://")), "{g}");
        }
        let processes: Vec<&str> = g["processes"].as_array().unwrap_or_else(|| panic!("processes: {g}")).iter().filter_map(Value::as_str).collect();
        if g["name"] == "PA12" {
            assert_eq!(processes, ["SLS", "selective laser sintering", "激光烧结"], "a laser-sintering powder: {g}");
        } else {
            assert!(processes.is_empty(), "{g}");
        }
    }
    // Cards that are not stock, and the cards without a density, are not offered.
    let designations: Vec<String> = grades.iter().map(|g| g["designation"].as_str().unwrap_or_default().to_lowercase()).collect();
    for absent in [
        "simulant",
        "fibre constituent",
        "kevlar",
        "polylite abs",
        "tpu95",
        "fr-4",
        "as4/8552",
        "p45 cork",
        "polyester powder",
        "az-93",
        "mdf",
        "sikafloor",
        "uv22",
        "enamel",
        "clearcoat",
    ] {
        assert!(!designations.iter().any(|d| d.contains(absent)), "`{absent}` is not a stock grade: {designations:?}");
    }
    // Read-only: listing changes nothing.
    assert_eq!(s.doc.user_materials.len(), 1);
}

/// A stock grade from the grade library is used in one step: the first time a design uses it,
/// `material.assign` with `acknowledge_reference: true` adds a design material named by the
/// short grade (its grade, density, card and sources) and assigns it, in one undo step. Without
/// the acknowledgement it is refused and nothing changes; once the design has it, it is assigned
/// like any other design material.
#[test]
fn a_library_grade_is_added_and_assigned_in_one_step_once_its_reference_data_is_acknowledged() {
    let mut s = Session::default();
    for (body, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
    }
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let refused = s.execute("material.assign", &json!({"bodies": ["A"], "material": "6061-T6"})).unwrap_err().to_string();
    assert!(refused.contains("acknowledge_reference"), "says how to go on: {refused}");
    for ack in [json!(false), json!("yes"), json!(1)] {
        let p = json!({"bodies": ["A"], "material": "6061-T6", "acknowledge_reference": ack});
        assert!(s.execute("material.assign", &p).is_err(), "{p}");
    }
    assert_eq!((&*s.doc, s.undo.len()), (&*doc, undo), "a refusal changes nothing");

    let assigned = run(&mut s, "material.assign", json!({"bodies": ["A", "B"], "material": "6061-t6", "acknowledge_reference": true}));
    assert_eq!(assigned["material"], "6061-T6", "named by its short grade: {assigned}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    let made = run(&mut s, "material.inspect", json!({"material": "6061-T6"}));
    assert_eq!(
        (made["user"].as_bool(), made["grade"].as_str(), made["grade_source"].as_str(), made["library"].as_str()),
        (Some(true), Some("6061-T6"), Some("library"), Some("6061-T6")),
        "{made}"
    );
    close(&made["density_g_cm3"], 2.70);
    assert!(made["physical_card"]["sources"][0]["reference"].as_str().is_some_and(|r| r.starts_with("https://")), "the card's source: {made}");
    assert!(made["library_entry"]["sources"][0]["reference"].as_str().is_some_and(|r| r.starts_with("https://")), "{made}");
    close(&mass(&mut s), 2.0 * 2.70);

    // In the design now: no acknowledgement, and no second material.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "C"}));
    run(&mut s, "material.assign", json!({"bodies": ["C"], "material": "6061-T6"}));
    close(&mass(&mut s), 3.0 * 2.70);
    assert_eq!(listed(&mut s, "6061-T6").iter().filter(|m| m["user"] == true).count(), 1);

    // 304 weighs 7.9 g/cm³; a grade without a card still has its sources.
    run(&mut s, "material.assign", json!({"bodies": ["C"], "material": "304", "acknowledge_reference": true}));
    close(&mass(&mut s), 2.0 * 2.70 + 7.9);
    run(&mut s, "material.assign", json!({"bodies": ["B"], "material": "5052-H32", "acknowledge_reference": true}));
    close(&mass(&mut s), 2.70 + 2.68 + 7.9);
    let sheet = run(&mut s, "material.inspect", json!({"material": "5052-H32"}));
    assert!(sheet["physical_card"].is_null(), "{sheet}");
    assert_eq!(sheet["library_entry"]["sources"].as_array().map(Vec::len), Some(2), "{sheet}");

    // Undone, the material goes with its assignment.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.materials.get("B").map(String::as_str), Some("6061-T6"));
    assert!(listed(&mut s, "5052-H32").iter().all(|m| m["kind"] == "library_grade"), "no longer the design's");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.materials.get("C").map(String::as_str), Some("6061-T6"));
}

/// A design material with a library grade's name is the design's: without acknowledging the
/// reference data the name means it. Asked for the library grade, a design material of that name
/// with another density is refused with a request to rename it (nothing is guessed), and one with
/// the same density and no grade of its own takes the library grade the person confirmed (its
/// grade, from the library, and its processes), so a part made of it has a reviewed grade.
#[test]
fn a_design_material_named_like_a_library_grade_is_used_only_when_their_densities_agree() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "material.create", json!({"name": "6061-T6", "density_g_cm3": 2.71}));
    let doc = s.doc.clone();
    let refused =
        s.execute("material.assign", &json!({"bodies": ["A"], "material": "6061-T6", "acknowledge_reference": true})).unwrap_err().to_string();
    assert!(refused.contains("rename"), "{refused}");
    assert_eq!(*s.doc, *doc);
    run(&mut s, "material.assign", json!({"bodies": ["A"], "material": "6061-T6"}));
    close(&mass(&mut s), 2.71);

    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "B"}));
    run(&mut s, "material.create", json!({"name": "304", "density_g_cm3": 7.9}));
    run(&mut s, "material.assign", json!({"bodies": ["B"], "material": "304"}));
    let own = run(&mut s, "material.inspect", json!({"material": "304"}));
    assert!(own.get("grade").is_none_or(Value::is_null), "not acknowledged, it stays the design's: {own}");
    let undo = s.undo.len();
    run(&mut s, "material.assign", json!({"bodies": ["B"], "material": "304", "acknowledge_reference": true}));
    close(&mass(&mut s), 2.71 + 7.9);
    assert_eq!(s.doc.user_materials.len(), 2, "nothing new is made");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    let own = run(&mut s, "material.inspect", json!({"material": "304"}));
    assert_eq!(
        (own["grade"].as_str(), own["grade_source"].as_str(), own["library"].as_str()),
        (Some("304"), Some("library"), Some("304")),
        "the confirmed library grade is the design material's: {own}"
    );

    let mut t = Session::default();
    run(&mut t, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
    run(&mut t, "material.create", json!({"name": "304", "density_g_cm3": 7.9}));
    run(&mut t, "component.material.set", json!({"component": 0, "material": "304", "acknowledge_reference": true}));
    let r = run(&mut t, "assembly.bom", json!({}));
    let row = &r["rows"][0];
    assert_eq!(
        (row["material"].as_str(), row["grade_source"].as_str(), row["material_status"].as_str()),
        (Some("304"), Some("library"), Some("grade")),
        "{r}"
    );
}

/// `material.create` and `material.edit` take a grade typed by a person or an agent: it is the
/// user's (`grade_source: user`), not the reviewed library's. Editing the density or the grade of a
/// material made from the library makes its grade the user's; a new name or the same density does
/// not. `grade: null` removes a grade, and an unusable grade is refused before anything changes.
#[test]
fn a_typed_grade_is_the_users_and_editing_a_library_materials_density_or_grade_makes_it_so() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "B"}));
    let created = run(&mut s, "material.create", json!({"name": "Plate alloy", "density_g_cm3": 2.70, "grade": " 6082-T6 "}));
    assert_eq!((created["grade"].as_str(), created["grade_source"].as_str()), (Some("6082-T6"), Some("user")), "{created}");
    let entry = &listed(&mut s, "Plate alloy")[0];
    assert_eq!((entry["grade"].as_str(), entry["grade_source"].as_str()), (Some("6082-T6"), Some("user")), "{entry}");

    run(&mut s, "material.assign", json!({"bodies": ["A"], "material": "6061-T6", "acknowledge_reference": true}));
    let source = |s: &mut Session, name: &str| {
        let m = run(s, "material.inspect", json!({"material": name}));
        (m["grade"].as_str().map(str::to_string), m["grade_source"].as_str().map(str::to_string), m["library"].as_str().map(str::to_string))
    };
    let library = (Some("6061-T6".to_string()), Some("library".to_string()), Some("6061-T6".to_string()));
    run(&mut s, "material.edit", json!({"material": "6061-T6", "name": "Frame alloy"}));
    assert_eq!(source(&mut s, "Frame alloy"), library, "a new name keeps the reviewed grade");
    run(&mut s, "material.edit", json!({"material": "Frame alloy", "density_g_cm3": 2.7}));
    assert_eq!(source(&mut s, "Frame alloy"), library, "so does the same density");
    let edited = run(&mut s, "material.edit", json!({"material": "Frame alloy", "density_g_cm3": 2.71}));
    assert_eq!(edited["grade_source"], "user", "{edited}");
    assert_eq!(source(&mut s, "Frame alloy"), (Some("6061-T6".into()), Some("user".into()), Some("6061-T6".into())), "made from the library still");

    run(&mut s, "material.assign", json!({"bodies": ["B"], "material": "304", "acknowledge_reference": true}));
    run(&mut s, "material.edit", json!({"material": "304", "grade": "304L"}));
    assert_eq!(source(&mut s, "304"), (Some("304L".into()), Some("user".into()), Some("304".into())));
    run(&mut s, "material.edit", json!({"material": "Plate alloy", "grade": null}));
    assert_eq!(source(&mut s, "Plate alloy"), (None, None, None));

    let doc = s.doc.clone();
    let bad = [json!(""), json!("  "), json!(5), json!("x".repeat(129)), json!("6082\nT6")];
    for grade in &bad {
        let p = json!({"name": "Other alloy", "density_g_cm3": 2.7, "grade": grade});
        assert!(s.execute("material.create", &p).is_err(), "{p}");
        let p = json!({"material": "Plate alloy", "grade": grade});
        assert!(s.execute("material.edit", &p).is_err(), "{p}");
    }
    assert_eq!(*s.doc, *doc);
}

/// A design's grades are saved with it: after reopening, a library grade keeps its grade, source
/// and processes, a typed grade stays the user's, and the masses are the same. A design without
/// grades saves none of their keys.
#[test]
fn grades_survive_save_and_reopen_and_a_design_without_them_saves_none() {
    let (dir, path) = temp_design("graded");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "B"}));
    run(&mut s, "material.assign", json!({"bodies": ["A"], "material": "PA12", "acknowledge_reference": true}));
    run(&mut s, "material.create", json!({"name": "Plate alloy", "density_g_cm3": 2.70, "grade": "6082-T6"}));
    run(&mut s, "material.assign", json!({"bodies": ["B"], "material": "Plate alloy"}));
    let (before, pa12, plate) = (
        mass(&mut s),
        run(&mut s, "material.inspect", json!({"material": "PA12"})),
        run(&mut s, "material.inspect", json!({"material": "Plate alloy"})),
    );
    run(&mut s, "file.save", json!({"path": path}));

    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(mass(&mut s), before);
    let reopened = run(&mut s, "material.inspect", json!({"material": "PA12"}));
    assert_eq!(reopened, pa12);
    assert_eq!(
        (reopened["grade"].as_str(), reopened["grade_source"].as_str(), reopened["processes"].as_array().map(Vec::len)),
        (Some("PA12"), Some("library"), Some(3)),
        "{reopened}"
    );
    assert_eq!(run(&mut s, "material.inspect", json!({"material": "Plate alloy"})), plate);
    assert_eq!(plate["grade_source"], "user", "{plate}");

    run(&mut s, "file.new", json!({}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Slat"}));
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    run(&mut s, "material.assign", json!({"bodies": ["Slat"], "material": "Walnut"}));
    let saved = s.doc.to_json();
    for key in ["\"grade\"", "\"grade_source\"", "\"library\"", "\"processes\""] {
        assert!(!saved.contains(key), "{key} in {saved}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design material saved as the grade library's grade that this build's grade library does not
/// confirm (its density was edited in the file, or the library has corrected the grade since)
/// opens as the user's grade, without an error: the bill of materials warns that the grade is not
/// reviewed, its saved density still weighs, and opening is no change. A design that links the
/// file takes the material as the user's too.
#[test]
fn a_library_grade_the_grade_library_does_not_confirm_opens_as_the_users() {
    let (dir, path) = temp_design("unconfirmed-grade");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "material.assign", json!({"bodies": ["A"], "material": "6061-T6", "acknowledge_reference": true}));
    if let Some(m) = s.doc_mut().user_materials.iter_mut().find(|m| m.name == "6061-T6") {
        m.density = 1.0;
    }
    run(&mut s, "file.save", json!({"path": path}));

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    let m = run(&mut opened, "material.inspect", json!({"material": "6061-T6"}));
    assert_eq!((m["grade"].as_str(), m["grade_source"].as_str()), (Some("6061-T6"), Some("user")), "{m}");
    close(&mass(&mut opened), 1.0);
    let r = run(&mut opened, "assembly.bom", json!({}));
    let unreviewed = r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w["code"] == "material_grade_unreviewed"));
    assert!(unreviewed, "{r}");
    assert!(!opened.is_dirty(), "opening is no change");

    let mut assembly = Session::default();
    run(&mut assembly, "component.insert_design", json!({"path": path}));
    let linked = assembly.doc.user_materials.iter().find(|m| m.grade.as_deref() == Some("6061-T6")).cloned();
    assert_eq!(linked.map(|m| m.grade_source), Some(Some(solidcraft_doc::GradeSource::User)), "{:?}", assembly.doc.user_materials);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #8706: Properties of a large assembly took minutes because every placed copy of a body was
/// transformed and measured again (three fine tessellations each). Every placement of a body now
/// reuses one measurement of it: 41 placements measure no placed copy afresh and tessellate
/// each distinct body's inertia spread (#8095) once, exactly as one placement does, and the
/// answer is the same when measured again.
#[test]
fn repeated_placements_reuse_one_measurement_of_their_body() {
    let mut s = Session::default();
    let (component, _, _) = box_in(&mut s, "Block");
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 30}));
    for i in 1..40 {
        run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20 * i, 0, 0]}));
    }
    let turned = run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 50, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": turned["occurrence"], "translate": [0, 0, 0], "axis": [1, 1, 1], "angle": "30 deg"}));
    let first = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(first["body_count"], 82, "{first}");
    let (again, all) = super::work::capture(|| run(&mut s, "component.properties", json!({"component": "root"})));
    assert_eq!(first, again);
    let (block, one) = super::work::capture(|| run(&mut s, "occurrence.properties", json!({"occurrence": turned["occurrence"]})));
    // Before, every placed copy was transformed and tessellated afresh (82 here); now no copy
    // is, and the work is the same for 41 placements as for one: one spread per distinct body.
    let per_body = super::work::Work { placed_measures: 0, spreads: 2 };
    assert_eq!(all, per_body, "41 placements");
    assert_eq!(one, per_body, "one placement");
    close(&first["total"]["volume_mm3"], 41.0 * block["total"]["volume_mm3"].as_f64().unwrap());
}

/// #8706: a body measured where a rigid placement puts it, from its own measurement, matches its
/// placed copy measured afresh: volume, area, centre and counts, and the box (to the chord of
/// the meshes it is taken from) also when the placement turns it off the axes.
#[test]
fn a_placed_body_measures_as_its_placed_copy() {
    use solidcore_record::Vec3;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 30}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5}));
    let state = s.model.state();
    let placements = [
        solidcraft_doc::IDENTITY,
        solidcraft_doc::rigid(Vec3::new(5.0, -3.0, 7.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2),
        solidcraft_doc::rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 1.0, 1.0), 0.5),
    ];
    for body in &state.bodies {
        for m in placements {
            let fast = super::measure_placed(body, m).unwrap();
            let placed = solidcraft_kernel::transform_matrix(&body.body, m).unwrap();
            let slow = solidcraft_kernel::measure(&placed).unwrap();
            let near = |a: f64, b: f64, tol: f64| assert!((a - b).abs() <= tol * b.abs().max(1.0), "{} {a} != {b}", body.name);
            near(fast.volume, slow.volume, 1e-4);
            near(fast.area, slow.area, 1e-4);
            assert!((fast.centroid - slow.centroid).len() < 1e-3, "{} centre {:?} != {:?}", body.name, fast.centroid, slow.centroid);
            let box_near = (fast.bbox.min - slow.bbox.min).len() < 0.05 && (fast.bbox.max - slow.bbox.max).len() < 0.05;
            assert!(box_near, "{} box {:?} != {:?}", body.name, fast.bbox, slow.bbox);
            assert_eq!((fast.faces, fast.edges, fast.vertices), (slow.merged.faces, slow.merged.edges, slow.merged.vertices));
            assert_eq!(fast.closed, crate::cmd::inspect::encloses_volume(&placed));
        }
    }
}

/// #8706: a window waiting for the properties sees how many bodies are measured and can stop the
/// measuring part way.
#[test]
fn a_watcher_sees_the_bodies_measured_and_can_stop_them() {
    use std::sync::Arc;
    let mut s = Session::default();
    let (component, _, _) = box_in(&mut s, "Block");
    for i in 1..4 {
        run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20 * i, 0, 0]}));
    }
    let progress = Arc::new(solidcraft_doc::progress::Progress::default());
    let r = solidcraft_doc::progress::watch(progress.clone(), || s.execute("component.properties", &json!({"component": "root"})));
    assert_eq!(r.unwrap()["body_count"], 4);
    assert_eq!(progress.work(), Some(("measuring", 4, 4)));
    progress.cancel();
    let stopped = solidcraft_doc::progress::watch(progress, || s.execute("component.properties", &json!({"component": "root"})));
    assert!(stopped.unwrap_err().to_string().contains("cancelled"));
}

/// The warnings of a result, as text.
fn warnings(r: &Value) -> Vec<String> {
    r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// A body without a material has unknown mass. Its mass, density and inertia are
/// `null` and its `mass_status` says unknown, a warning names it, and so are the totals that
/// include it: mass, centre of mass, first moment, inertia and principal axes. Its volume,
/// area, box and centre are still measured, and a part whose bodies all have a material is
/// measured as before, with no warning.
#[test]
fn a_body_without_a_material_has_unknown_mass_and_so_do_the_totals_that_include_it() {
    let mut s = Session::default();
    let bolt = run(&mut s, "component.create", json!({"name": "Bolt", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"diameter": 5, "height": 20, "body_name": "BoltBody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 3, "corner": [50, 0, 0], "body_name": "PlateBody"}));
    run(&mut s, "material.assign", json!({"bodies": ["PlateBody"], "material": "Aluminum"}));
    assert_eq!(s.bodies_without_material(), ["BoltBody"]);
    let by_component = run(&mut s, "component.properties", json!({"component": bolt["component"], "about": [0, 0, 0]}));
    let by_occurrence = run(&mut s, "occurrence.properties", json!({"occurrence": bolt["occurrence"], "about": [0, 0, 0]}));
    for r in [&by_component, &by_occurrence] {
        let body = &r["bodies"][0];
        assert_eq!((&body["name"], &body["mass_status"]), (&json!("BoltBody"), &json!("unknown")), "{r}");
        for key in ["material", "density_g_cm3", "mass_g", "inertia_g_mm2"] {
            assert!(body[key].is_null(), "{key}: {r}");
        }
        close(&body["volume_mm3"], std::f64::consts::PI * 6.25 * 20.0);
        close(&body["center_of_mass"][2], 10.0);
        let total = &r["total"];
        assert_eq!(total["mass_status"], "unknown", "{r}");
        for key in ["mass_g", "center_of_mass", "first_moment_g_mm", "inertia_g_mm2", "principal_moments_g_mm2", "principal_axes"] {
            assert!(total[key].is_null(), "{key}: {r}");
        }
        assert!(total["inertia_about"]["inertia_g_mm2"].is_null(), "{r}");
        close(&total["volume_mm3"], std::f64::consts::PI * 6.25 * 20.0);
        assert!(total["area_mm2"].as_f64().is_some_and(|a| a > 0.0) && total["bbox"]["max"].is_array(), "{r}");
        assert!(warnings(r).iter().any(|w| w.contains("BoltBody") && w.contains("unknown")), "{r}");
    }
    // The whole design holds the bolt: its total is unknown; the plate's own body still weighs.
    let root = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(root["total"]["mass_status"], "unknown", "{root}");
    assert!(root["total"]["mass_g"].is_null() && root["total"]["center_of_mass"].is_null(), "{root}");
    let plate_body = root["bodies"].as_array().and_then(|b| b.iter().find(|b| b["name"] == "PlateBody")).cloned().unwrap_or_default();
    assert_eq!(plate_body["mass_status"], "measured", "{root}");
    close(&plate_body["mass_g"], 2400.0 * 2.7 / 1000.0);
    // The plate alone is measured in full, with no warning.
    let alone = run(&mut s, "component.properties", json!({"component": plate["component"]}));
    assert_eq!(alone["total"]["mass_status"], "measured", "{alone}");
    assert_eq!(alone["bodies"][0]["material"], "Aluminum");
    close(&alone["total"]["mass_g"], 2400.0 * 2.7 / 1000.0);
    close(&alone["total"]["center_of_mass"][0], 70.0);
    assert!(alone.get("warnings").is_none(), "{alone}");
    // A material makes the bolt measured, and the design's total known again.
    run(&mut s, "material.assign", json!({"bodies": ["BoltBody"], "material": "Steel"}));
    let root = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(root["total"]["mass_status"], "measured", "{root}");
    assert!(root["total"]["mass_g"].as_f64().is_some_and(|m| m > 6.48), "{root}");
    assert!(s.bodies_without_material().is_empty());
}

/// With the session's `unassigned_material_mass` at `default_density` (the old
/// behaviour), a body without a material weighs what it always did, at the default material's
/// density: an M5 × 20 bolt 0.507 g. The result says the mass is assumed, and a warning names
/// the body. The setting is the session's: starting another design and a scratch copy keep it.
#[test]
fn the_old_behaviour_weighs_a_body_without_a_material_at_the_default_density_and_says_assumed() {
    use crate::schema::mass_properties::UnassignedMaterialMass;
    use solidcraft_doc::DEFAULT_DENSITY;
    let mut s = Session { unassigned_material_mass: UnassignedMaterialMass::DefaultDensity, ..Session::default() };
    let bolt = run(&mut s, "component.create", json!({"name": "Bolt", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"diameter": 5, "height": 20, "body_name": "BoltBody"}));
    for r in [
        run(&mut s, "component.properties", json!({"component": bolt["component"]})),
        run(&mut s, "occurrence.properties", json!({"occurrence": bolt["occurrence"]})),
    ] {
        let body = &r["bodies"][0];
        let volume = body["volume_mm3"].as_f64().unwrap();
        assert_eq!((&body["material"], &body["mass_status"]), (&json!("Default"), &json!("assumed")), "{r}");
        close(&body["density_g_cm3"], DEFAULT_DENSITY);
        close(&body["mass_g"], volume * DEFAULT_DENSITY / 1000.0);
        assert!((body["mass_g"].as_f64().unwrap() - 0.507).abs() < 5e-4, "{r}");
        assert!(body["inertia_g_mm2"].is_array(), "{r}");
        assert_eq!(r["total"]["mass_status"], "assumed", "{r}");
        close(&r["total"]["mass_g"], volume * DEFAULT_DENSITY / 1000.0);
        assert!(r["total"]["center_of_mass"].is_array() && r["total"]["inertia_g_mm2"].is_array(), "{r}");
        assert!(warnings(&r).iter().any(|w| w.contains("BoltBody") && w.contains("assumed")), "{r}");
    }
    run(&mut s, "material.assign", json!({"bodies": ["BoltBody"], "material": "Steel"}));
    let steel = run(&mut s, "component.properties", json!({"component": bolt["component"]}));
    assert_eq!(steel["total"]["mass_status"], "measured", "{steel}");
    assert!(steel.get("warnings").is_none(), "{steel}");
    // The session's, not the design's.
    run(&mut s, "file.new", json!({}));
    assert_eq!(s.unassigned_material_mass, UnassignedMaterialMass::DefaultDensity);
    assert_eq!(s.scratch().unassigned_material_mass, UnassignedMaterialMass::DefaultDensity);
    assert_eq!(Session::default().unassigned_material_mass, UnassignedMaterialMass::Unknown);
    for setting in UnassignedMaterialMass::ALL {
        assert_eq!(UnassignedMaterialMass::parse(setting.name()), Some(setting));
    }
    assert_eq!(UnassignedMaterialMass::parse("Default_Density"), None);
}

/// The part material of a component whose two bodies have no material of their own, taken from
/// the grade library: 6061-T6 (2.70 g/cm³), then 304 (7.9 g/cm³). Both bodies follow it at once,
/// so the mass changes by 7.9 / 2.70; `component.metadata` reads it back with its grade and where
/// that came from, and `material.inspect` names the grade's sources. A library grade's first use
/// needs `acknowledge_reference`; each change is one undo step, which takes the material made for
/// it along.
#[test]
fn a_parts_material_is_followed_by_its_bodies_and_changing_it_changes_their_mass() {
    let mut s = Session::default();
    let id = run(&mut s, "component.create", json!({"name": "Bracket"}))["component"].as_u64().unwrap();
    for (body, x) in [("BracketA", 0), ("BracketB", 20)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let refused = s.execute("component.material.set", &json!({"component": "Bracket", "material": "6061-T6"})).unwrap_err().to_string();
    assert!(refused.contains("acknowledge_reference"), "says how to go on: {refused}");
    assert_eq!((&*s.doc, s.undo.len()), (&*doc, undo), "a refusal changes nothing");

    let set = run(&mut s, "component.material.set", json!({"component": "Bracket", "material": "6061-t6", "acknowledge_reference": true}));
    assert_eq!(
        (set["component"].as_u64(), set["name"].as_str(), set["material"].as_str(), set["grade"].as_str(), set["grade_source"].as_str()),
        (Some(id), Some("Bracket"), Some("6061-T6"), Some("6061-T6"), Some("library")),
        "{set}"
    );
    close(&set["density_g_cm3"], 2.70);
    assert_eq!((&set["following"], &set["own_material"]), (&json!(["BracketA", "BracketB"]), &json!([])), "{set}");
    assert_eq!(set["created"]["name"], "6061-T6", "the material added to the design: {set}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert!(s.doc.materials.is_empty(), "no body gets a material of its own");

    let part = |s: &mut Session| run(s, "component.properties", json!({"component": id}));
    let weighed = |r: &Value, material: &str, density: f64| {
        for body in r["bodies"].as_array().unwrap() {
            assert_eq!((body["material"].as_str(), body["mass_status"].as_str()), (Some(material), Some("measured")), "{r}");
            close(&body["density_g_cm3"], density);
        }
        r["total"]["mass_g"].as_f64().unwrap()
    };
    let aluminium = weighed(&part(&mut s), "6061-T6", 2.70);
    close(&json!(aluminium), 2.0 * 2.70);
    let read = run(&mut s, "component.metadata", json!({"component": "Bracket"}));
    let record = &read["part_material"];
    assert_eq!(
        (record["material"].as_str(), record["grade"].as_str(), record["grade_source"].as_str()),
        (Some("6061-T6"), Some("6061-T6"), Some("library")),
        "{read}"
    );
    close(&record["density_g_cm3"], 2.70);

    run(&mut s, "component.material.set", json!({"component": id, "material": "304", "acknowledge_reference": true}));
    let stainless = weighed(&part(&mut s), "304", 7.9);
    assert!((stainless / aluminium - 7.9 / 2.70).abs() < 1e-12, "{stainless} / {aluminium}");
    let inspected = run(&mut s, "material.inspect", json!({"material": "304"}));
    assert_eq!(inspected["grade_source"], "library", "{inspected}");
    assert!(inspected["library_entry"]["sources"][0]["reference"].as_str().is_some_and(|r| r.starts_with("https://")), "{inspected}");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "component.metadata", json!({"component": id}))["part_material"]["material"], "6061-T6");
    assert!(listed(&mut s, "304").iter().all(|m| m["kind"] == "library_grade"), "304 is no longer the design's");
    weighed(&part(&mut s), "6061-T6", 2.70);
    run(&mut s, "edit.undo", json!({}));
    let read = run(&mut s, "component.metadata", json!({"component": id}));
    assert!(read.as_object().is_some_and(|r| r.contains_key("part_material")) && read["part_material"].is_null(), "{read}");
    assert_eq!(part(&mut s)["total"]["mass_status"], "unknown");
}

/// A body's own material (`material.assign`) overrides its part's: it keeps it when the part's
/// material changes, and assigning it `Default` makes it follow the part again. The design's own
/// bodies take the design root's part material (`component` 0 or "root"); `material: null`
/// clears a part material, and its bodies have none again.
#[test]
fn a_bodys_own_material_overrides_its_parts_and_the_design_root_has_one_too() {
    let mut s = Session::default();
    for (body, x) in [("Base", 0), ("Cover", 20)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
    }
    run(&mut s, "material.assign", json!({"bodies": ["Cover"], "material": "Aluminum"}));
    let set = run(&mut s, "component.material.set", json!({"component": 0, "material": "steel"}));
    assert_eq!((set["component"].as_u64(), set["material"].as_str()), (Some(0), Some("Steel")), "{set}");
    assert!(set["grade"].is_null() && set["grade_source"].is_null() && set["created"].is_null(), "a built-in material: {set}");
    close(&set["density_g_cm3"], 7.85);
    assert_eq!(set["following"], json!(["Base"]), "{set}");
    assert_eq!(set["own_material"], json!([{"body": "Cover", "material": "Aluminum"}]), "{set}");
    close(&mass(&mut s), 7.85 + 2.70);

    run(&mut s, "component.material.set", json!({"component": "root", "material": "Brass"}));
    close(&mass(&mut s), 8.50 + 2.70);
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "root"}))["part_material"]["material"], "Brass");
    run(&mut s, "material.assign", json!({"bodies": ["Cover"], "material": "Default"}));
    close(&mass(&mut s), 2.0 * 8.50);
    let measured = run(&mut s, "inspect.measure", json!({}));
    for body in measured["bodies"].as_array().unwrap() {
        assert_eq!((body["material"].as_str(), body["mass_status"].as_str()), (Some("Brass"), Some("measured")), "{measured}");
    }

    let cleared = run(&mut s, "component.material.set", json!({"component": 0, "material": null}));
    assert!(cleared["material"].is_null() && cleared["density_g_cm3"].is_null(), "{cleared}");
    assert_eq!(cleared["following"], json!(["Base", "Cover"]), "{cleared}");
    assert!(mass(&mut s).is_null());
    assert!(run(&mut s, "component.metadata", json!({"component": 0}))["part_material"].is_null());
}

/// `component.material.set` refuses a material it does not know, without guessing one, and
/// parameters it cannot read; nothing changes. Setting the part material it already has is no
/// change and no undo step.
#[test]
fn a_part_material_naming_no_material_or_bad_parameters_are_refused_without_a_change() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bolt"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 5, "height": 20, "body_name": "BoltBody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.material.set", json!({"component": "Bolt", "material": "Steel"}));
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    for (p, says) in [
        (json!({"component": "Bolt", "material": "A2-70"}), "unknown material `A2-70`"),
        (json!({"component": "Bolt", "material": "Unobtainium", "acknowledge_reference": true}), "unknown material"),
        (json!({"component": "Bolt"}), "`material`"),
        (json!({"component": "Bolt", "material": 5}), "`material`"),
        (json!({"component": "Nope", "material": "Steel"}), "no component"),
        (json!({"material": "Steel"}), "`component`"),
        (json!({"component": "Bolt", "material": "304", "acknowledge_reference": "yes"}), "acknowledge_reference"),
    ] {
        let e = s.execute("component.material.set", &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
    }
    assert_eq!((&*s.doc, s.undo.len()), (&*doc, undo), "nothing changed");
    run(&mut s, "component.material.set", json!({"component": "Bolt", "material": "steel"}));
    assert_eq!(s.undo.len(), undo, "the same part material is no change");
}

/// A part material is saved with its definition, the design root's with the design, and both come
/// back when the design is opened again, with the same masses; a design without one saves no
/// `part_material`. A component pasted as a new copy keeps its part material, and a deleted
/// component's goes with it.
#[test]
fn part_materials_survive_save_and_reopen_copies_and_deletion() {
    let (dir, path) = temp_design("part-material");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [20, 0, 0], "body_name": "PlateBody"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    assert!(!s.doc.to_json().contains("\"part_material\""), "none set, none saved");
    run(&mut s, "component.material.set", json!({"component": "Plate", "material": "5052-H32", "acknowledge_reference": true}));
    run(&mut s, "component.material.set", json!({"component": 0, "material": "Steel"}));
    let records = |s: &mut Session| {
        (
            run(s, "component.metadata", json!({"component": plate}))["part_material"].clone(),
            run(s, "component.metadata", json!({"component": 0}))["part_material"].clone(),
        )
    };
    let (before, recorded) = (mass(&mut s), records(&mut s));
    close(&before, 7.85 + 0.2 * 2.68);
    assert_eq!((recorded.0["material"].as_str(), recorded.1["material"].as_str()), (Some("5052-H32"), Some("Steel")), "{recorded:?}");
    for file in [path.clone(), path.replace(".solidcraft", ".json")] {
        run(&mut s, "file.save_as", json!({"path": file}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": file}));
        assert_eq!((mass(&mut opened), records(&mut opened)), (before.clone(), recorded.clone()), "{file}");
        assert!(s.doc.materials.is_empty() && opened.doc.materials.is_empty(), "no body has a material of its own");
    }

    let copy = run(&mut s, "component.paste_new", json!({"component": "Plate", "translate": [0, 30, 0]}))["component"].as_u64().unwrap();
    assert_eq!(run(&mut s, "component.metadata", json!({"component": copy}))["part_material"]["material"], "5052-H32");
    close(&mass(&mut s), 7.85 + 2.0 * 0.2 * 2.68);
    run(&mut s, "component.delete", json!({"component": copy}));
    assert_eq!(s.doc.to_json().matches("\"part_material\"").count(), 2, "the deleted copy's went with it");
    close(&mass(&mut s), 7.85 + 0.2 * 2.68);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A body that follows its part's material looks like that material, in the viewport and in the
/// appearance chain, the part's chain too; a body with its own material looks like its own.
#[test]
fn a_body_following_its_parts_material_looks_like_it() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Panel"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "body_name": "PanelA"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [20, 0, 0], "body_name": "PanelB"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.material.set", json!({"component": "Panel", "material": "Brass"}));
    let look = |s: &Session, body: &str| {
        let state = s.model.state();
        let b = state.body(body).unwrap_or_else(|| panic!("no body {body}"));
        s.doc.model_body_look(b).map(|l| l.color)
    };
    let brass = solidcraft_doc::material_color("Brass");
    assert_eq!((look(&s, "PanelA"), look(&s, "PanelB")), (brass, brass));
    let chain = run(&mut s, "appearance.chain", json!({"target": {"body": "PanelA"}}));
    assert_eq!(chain["active"], "material", "{chain}");
    let chain = run(&mut s, "appearance.chain", json!({"target": {"component": "Panel"}}));
    let material = chain["steps"].as_array().and_then(|steps| steps.iter().find(|step| step["step"] == "material")).cloned();
    assert_eq!(material.map(|m| m["look"]["name"].clone()), Some(json!("Brass")), "{chain}");
    run(&mut s, "material.assign", json!({"bodies": ["PanelB"], "material": "Copper"}));
    assert_eq!((look(&s, "PanelA"), look(&s, "PanelB")), (brass, solidcraft_doc::material_color("Copper")));
}

/// A bought part's declared mass spreads over its closed bodies by their volume, as one uniform
/// density: each body weighs its share (`declared`), the centre of mass and the inertia are those
/// of that density, and each body says what its own material would make it weigh. Every placement
/// weighs the declared mass, in `component.properties`, `occurrence.properties` and
/// `inspect.measure`, and the properties list the declaration once. Weighing bodies without a
/// material at the default density changes nothing.
#[test]
fn a_declared_mass_spreads_over_a_bought_parts_bodies_by_their_volume() {
    let mut s = Session::default();
    let motor = run(&mut s, "component.create", json!({"name": "Motor"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Can"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Flange"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": "Motor", "translate": [0, 50, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["Can", "Flange"], "material": "Steel"}));
    let steel = run(&mut s, "component.properties", json!({"component": motor}));
    run(&mut s, "component.metadata.set", json!({"component": "Motor", "bom_type": "purchased"}));
    run(&mut s, "component.mass.set", json!({"component": "Motor", "mass_g": 30, "source": "datasheet"}));
    let declared = json!([{"component": motor, "name": "Motor", "mass_g": 30.0, "source": "datasheet"}]);
    let check = |s: &mut Session| {
        let p = run(s, "component.properties", json!({"component": motor}));
        for (i, (mass, modelled)) in [(10.0, 7.85), (20.0, 15.7)].into_iter().enumerate() {
            let body = &p["bodies"][i];
            assert_eq!(body["mass_status"], "declared", "{p}");
            close(&body["mass_g"], mass);
            close(&body["density_g_cm3"], 10.0);
            close(&body["modelled_mass_g"], modelled);
        }
        close(&p["total"]["mass_g"], 30.0);
        assert_eq!(p["total"]["mass_status"], "declared", "{p}");
        close(&p["total"]["center_of_mass"][0], (5.0 * 1000.0 + 30.0 * 2000.0) / 3000.0);
        for i in 0..3 {
            for j in 0..3 {
                let want = steel["total"]["inertia_g_mm2"][i][j].as_f64().unwrap() * 10.0 / 7.85;
                let got = p["total"]["inertia_g_mm2"][i][j].as_f64().unwrap();
                assert!((got - want).abs() <= 1e-6 * want.abs().max(1.0), "inertia [{i}][{j}]: {got} != {want}");
            }
        }
        assert_eq!(p["declared"], declared, "{p}");
        let second = run(s, "occurrence.properties", json!({"occurrence": copy}));
        close(&second["total"]["mass_g"], 30.0);
        let root = run(s, "component.properties", json!({"component": "root"}));
        close(&root["total"]["mass_g"], 60.0);
        assert_eq!(root["declared"], declared, "listed once: {root}");
        let m = run(s, "inspect.measure", json!({"bodies": ["Can"]}));
        close(&m["total"]["mass_g"], 10.0);
        assert_eq!(m["bodies"][0]["mass_status"], "declared", "{m}");
        close(&m["bodies"][0]["modelled_mass_g"], 7.85);
    };
    check(&mut s);
    run(&mut s, "material.assign", json!({"bodies": ["Can", "Flange"], "material": "Default"}));
    let p = run(&mut s, "component.properties", json!({"component": motor}));
    assert!(p["bodies"][0]["modelled_mass_g"].is_null(), "no material, no modelled mass: {p}");
    close(&p["total"]["mass_g"], 30.0);
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    let p = run(&mut s, "component.properties", json!({"component": motor}));
    close(&p["total"]["mass_g"], 30.0);
    assert_eq!(p["total"]["mass_status"], "declared", "{p}");
}
