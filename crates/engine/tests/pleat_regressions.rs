//! #1669: a window cut through a battery case's wall and a lofted pleat joined into it, mirrored
//! to the case's far end, and the same features built directly there.

use serde_json::{Value, json};
use solidcraft_engine::Session;

fn replay(script: &str) -> Session {
    let mut s = Session::default();
    let script: Value = serde_json::from_str(script).unwrap();
    s.run_script(&script).unwrap();
    s
}

fn volume(s: &Session, body: &str) -> f64 {
    s.model.state().body(body).map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).unwrap_or(0.0)
}

/// #1669: an Extrude Cut whose profile stops 0.25 mm short of the far face of a 3.75 mm wall
/// leaves that skin. The profile's edge was taken for one lying on the face (the space half a
/// growth step past it was empty) and grown through the skin, until #1310 asked the faces the
/// growth sweeps instead. A pleat window built so at the far end of a case opened, where its
/// mirror rightly left the skin.
#[test]
fn cut_stopping_short_of_a_face_leaves_the_skin() {
    let wall = |width: f64| {
        let s = replay(
            &json!({"commands": [
                {"command": "solid.box", "params": {"corner": [-100, 0, 0], "length": 200, "width": width, "height": 95, "body_name": "Wall"}},
                {"command": "sketch.create", "params": {"plane": "XY", "offset": -1}},
                {"command": "sketch.rectangle.two_point", "params": {"p0": [-24, -0.5], "p1": [24, 3.5]}},
                {"command": "sketch.finish", "params": {}},
                {"command": "solid.extrude", "params": {"distance": 91, "operation": "cut", "targets": ["Wall"]}}
            ]})
            .to_string(),
        );
        volume(&s, "Wall")
    };
    // 48 wide, 3.5 deep (of the wall's 3.75), 90 high.
    let want = 200.0 * 3.75 * 95.0 - 48.0 * 3.5 * 90.0;
    let v = wall(3.75);
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    // A profile ending on the far face still cuts clean through, as before.
    let want = 200.0 * 3.5 * 95.0 - 48.0 * 3.5 * 90.0;
    let v = wall(3.5);
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
}

/// The features of `s` that failed, with their errors.
fn feature_errors(s: &Session) -> Vec<(String, String)> {
    s.model.results.iter().filter_map(|r| r.error.clone().map(|e| (r.name.clone(), e))).collect()
}

/// #1669: a window and a lofted pleat mirrored to the far end of a case shelled 3.5 mm. The
/// pleat's twisted faces were each meshed as two flat triangles (#1666), the joins were checked
/// against those meshes, and the mirror failed ("boolean Union: no result").
#[test]
fn mirrored_pleat_joins_into_a_thick_case_wall() {
    let s = replay(include_str!("../../../examples/regressions/battery_case_pleats.json"));
    let errors = feature_errors(&s);
    assert!(errors.is_empty(), "{errors:?}");
}

/// #1669: at 3 mm, the same window and pleat built directly at the far end of the finished case
/// (a cut and a loft of their own, the mirror suppressed) failed to join as well: the end rounds
/// they meet had folded faces (#1667).
#[test]
fn pleat_built_at_the_far_end_joins_the_finished_case() {
    let mut s = replay(include_str!("../../../examples/regressions/battery_case_pleats.json"));
    s.execute("parameters.change", &json!({"name": "wall", "expression": "3 mm"})).unwrap();
    let errors = feature_errors(&s);
    assert!(errors.is_empty(), "{errors:?}");
    // The case with the mirrored pleat, which the direct build must match.
    let mirrored = volume(&s, "Case");
    s.execute("timeline.suppress", &json!({"feature": "PleatFar", "suppressed": true})).unwrap();
    let before = volume(&s, "Case");
    // Mirrored about y = -99: y' = -198 - y.
    let far = |points: &[[f64; 2]]| points.iter().map(|[x, y]| json!([x, -198.0 - y])).collect::<Vec<_>>();
    let bottom = [
        [-26.0, 3.0],
        [-24.76384, 3.0],
        [-16.0568, 14.97217],
        [-8.0, 4.90117],
        [0.0, 14.90117],
        [8.0, 4.90117],
        [16.0568, 14.97217],
        [24.76384, 3.0],
        [26.0, 3.0],
        [26.0, 0.0],
        [23.23616, 0.0],
        [15.9432, 10.02783],
        [8.0, 0.09883],
        [0.0, 10.09883],
        [-8.0, 0.09883],
        [-15.9432, 10.02783],
        [-23.23616, 0.0],
        [-26.0, 0.0],
    ];
    let top = [
        [-26.0, 3.0],
        [-24.0, 3.0],
        [-16.0, 3.0],
        [-8.0, 3.0],
        [0.0, 3.0],
        [8.0, 3.0],
        [16.0, 3.0],
        [24.0, 3.0],
        [26.0, 3.0],
        [26.0, 0.0],
        [24.0, 0.0],
        [16.0, 0.0],
        [8.0, 0.0],
        [0.0, 0.0],
        [-8.0, 0.0],
        [-16.0, 0.0],
        [-24.0, 0.0],
        [-26.0, 0.0],
    ];
    let steps = json!([
        {"command": "sketch.create", "params": {"plane": "XY", "offset": "-clear", "name": "FarCutSketch"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [-24, -197.5], "p1": [24, -201.5]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"sketch": "FarCutSketch", "distance": "pleat_top + clear", "operation": "cut", "targets": ["Case"]}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "FarBottom"}},
        {"command": "sketch.line", "params": {"closed": true, "infer": false, "connect": false, "points": far(&bottom)}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": "XY", "offset": "pleat_top + 0.5 mm", "name": "FarTop"}},
        {"command": "sketch.line", "params": {"closed": true, "infer": false, "connect": false, "points": far(&top)}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.loft", "params": {"sections": [{"sketch": "FarBottom"}, {"sketch": "FarTop"}], "operation": "join", "targets": ["Case"]}}
    ]);
    for c in steps.as_array().into_iter().flatten() {
        let (id, p) = (c["command"].as_str().unwrap_or_default(), &c["params"]);
        if let Err(e) = s.execute(id, p) {
            panic!("{id}: {e}");
        }
    }
    let errors = feature_errors(&s);
    assert!(errors.is_empty(), "{errors:?}");
    // The far pleat is the mirror's exact image, so the case comes out as with the mirror (and
    // larger than without it: the loft outweighs its window).
    let after = volume(&s, "Case");
    assert!(after > before, "{after} after the far pleat, {before} before");
    assert!((after - mirrored).abs() < 1e-6 * mirrored, "{after} built directly, {mirrored} mirrored");
}

/// The corrugated section of a pleat: a 1 mm ribbon folded along y, kept inside the
/// `wall`-thick rim by an inset of 0.35 mm at either side. Every x is an expression
/// over the named `wall` parameter, so the pleat follows the sweep.
fn pleat_section(center: &str) -> Value {
    let peak = format!("({center}) + 0.25");
    let valley = format!("({center}) - 0.25");
    let mut points = Vec::new();
    let mut ys = (-20..=20).step_by(4).collect::<Vec<_>>();
    for (i, y) in ys.iter().enumerate() {
        let x = if i % 2 == 0 { format!("({peak}) + 0.5") } else { format!("({valley}) + 0.5") };
        points.push(json!([x, y]));
    }
    ys.reverse();
    for (i, y) in ys.iter().enumerate() {
        let x = if i % 2 == 0 { format!("({peak}) - 0.5") } else { format!("({valley}) - 0.5") };
        points.push(json!([x, y]));
    }
    json!(points)
}

/// The box and open-top shell shared by the authored design and its controls.
fn box_and_shell() -> Vec<Value> {
    vec![
        json!({"command": "parameters.add", "params": {"name": "wall", "expression": "2.5 mm"}}),
        json!({"command": "solid.box", "params": {"corner": [-60, -40, 0], "length": 120, "width": 80, "height": 50, "body_name": "Case"}}),
        json!({"command": "solid.shell", "params": {"faces": [[0, 0, 50]], "thickness": "wall", "body": "Case"}}),
    ]
}

/// Independently authored: a 120 x 80 x 50 box shelled open at the top at the named
/// `wall` parameter, with a corrugated loft joined to each end wall's open rim.
fn shelled_pleats() -> Session {
    shelled_pleats_with("join")
}

/// The same design, with the right pleat built by `right_operation` (`new_body` leaves
/// it as a detached extra body for the negative control).
fn shelled_pleats_with(right_operation: &str) -> Session {
    let left = "-60 + 0.35 + (wall - 0.7) / 2";
    let right = "60 - 0.35 - (wall - 0.7) / 2";
    let mut commands = box_and_shell();
    for (side, center) in [("Left", left), ("Right", right)] {
        for (level, offset) in [("Base", 50), ("Top", 62)] {
            let sketch = format!("Pleat{side}{level}");
            commands.push(json!({"command": "sketch.create", "params": {"plane": "XY", "offset": offset, "name": sketch}}));
            commands.push(
                json!({"command": "sketch.line", "params": {"closed": true, "infer": false, "connect": false, "points": pleat_section(center)}}),
            );
            commands.push(json!({"command": "sketch.finish", "params": {}}));
        }
        let operation = if side == "Right" { right_operation } else { "join" };
        let mut loft = json!({
            "sections": [{"sketch": format!("Pleat{side}Base")}, {"sketch": format!("Pleat{side}Top")}],
            "operation": operation,
            "name": format!("Pleat{side}")
        });
        if operation == "join" {
            loft["targets"] = json!(["Case"]);
        }
        commands.push(json!({"command": "solid.loft", "params": loft}));
    }
    let mut s = Session::default();
    s.run_script(&json!({"commands": commands})).unwrap();
    s
}

/// The same open shell with neither pleat, for the absent-added-volume control.
fn open_shell() -> Session {
    let mut s = Session::default();
    s.run_script(&json!({"commands": box_and_shell()})).unwrap();
    s
}

/// Analytic volume of the authored design. The 120 x 80 x 50 outer box loses an open-top
/// void `(120 - 2w)(80 - 2w)(50 - w)` for an inside shell `w` thick. Each pleat section is
/// a 1 mm wide ribbon spanning y = -20..20: both section boundaries have the same y values
/// and differ by 1 mm in x, so folding leaves its area at 40 mm^2; at 12 mm tall each adds
/// 480 mm^3 and the two add 960 mm^3.
fn expected_volume(wall: f64) -> f64 {
    120.0 * 80.0 * 50.0 - (120.0 - 2.0 * wall) * (80.0 - 2.0 * wall) * (50.0 - wall) + 960.0
}

/// Compare the measured native volume with the analytic one, at the tolerance the existing
/// exact-volume tests in this file use: 1e-6 of the expected value.
fn check_expected_volume(wall: f64, measured: f64) -> Result<(), String> {
    let want = expected_volume(wall);
    let tolerance = 1e-6 * want;
    if (measured - want).abs() >= tolerance {
        return Err(format!("{wall} mm: measured {measured}, analytic {want}, tolerance {tolerance}"));
    }
    Ok(())
}

/// The unfiltered native measurement: exactly one result named `Case`, closed, one kernel
/// shell, measured exact geometry (`smlib`). Returns its native volume.
fn checked_volume(s: &mut Session, wall: &str) -> Result<f64, String> {
    let m = s.execute("inspect.measure", &json!({})).map_err(|e| format!("{wall}: measure: {e}"))?;
    if m["body_count"].as_u64() != Some(1) {
        return Err(format!("{wall}: expected exactly one result named Case, got body_count {}: {m}", m["body_count"]));
    }
    let body = &m["bodies"][0];
    if body["name"].as_str() != Some("Case") {
        return Err(format!("{wall}: expected exactly one result named Case, got {}", body["name"]));
    }
    if body["closed"].as_bool() != Some(true) {
        return Err(format!("{wall}: the body is not closed: {body}"));
    }
    if body["kernel"]["shells"].as_u64() != Some(1) {
        return Err(format!("{wall}: expected one connected kernel shell, got {body}"));
    }
    if body["measured_by"].as_str() != Some("smlib") {
        return Err(format!("{wall}: expected exact native measurement by smlib, got {}", body["measured_by"]));
    }
    m["total"]["volume_mm3"].as_f64().ok_or_else(|| format!("{wall}: no native volume in {m}"))
}

/// Rebuild at each wall, asserting the two pleats joined with no errors before measuring,
/// then return the exact native volumes.
fn sweep_volumes(s: &mut Session) -> Result<[f64; 3], String> {
    let mut volumes = [0.0; 3];
    for (i, wall) in ["2.4 mm", "2.5 mm", "2.6 mm"].iter().enumerate() {
        s.execute("parameters.change", &json!({"name": "wall", "expression": wall})).map_err(|e| format!("{wall}: change the wall: {e}"))?;
        let errors = feature_errors(s);
        if !errors.is_empty() {
            return Err(format!("{wall}: feature errors {errors:?}"));
        }
        for name in ["PleatLeft", "PleatRight"] {
            let r = s.model.results.iter().find(|r| r.name == name).ok_or_else(|| format!("{wall}: {name} did not evaluate"))?;
            if r.skipped {
                return Err(format!("{wall}: {name} is suppressed"));
            }
            if let Some(w) = &r.warning {
                return Err(format!("{wall}: {name} warned: {w}"));
            }
        }
        volumes[i] = checked_volume(s, wall)?;
    }
    Ok(volumes)
}

/// INT-1501 evidence: whether an independently authored open shell with two joined pleats
/// keeps its wall-sweep behaviour on the current backend. Numerical acceptance here is not
/// a claim of CAD failure-mode equivalence with the held owner design, and the historical
/// end-wall window/inner-face route and screw-axis fallback correspondence are NOT PROVEN.
#[test]
fn synthetic_shelled_pleats_join_across_wall_sweep() {
    let mut s = shelled_pleats();
    let [thin, mid, thick] = sweep_volumes(&mut s).expect("a clean, connected join at every wall");
    for (wall, measured) in [(2.4, thin), (2.5, mid), (2.6, thick)] {
        check_expected_volume(wall, measured).unwrap_or_else(|e| panic!("{e}"));
        eprintln!("{wall} mm: measured native {measured}, analytic {}", expected_volume(wall));
    }
    assert!(thin < mid && mid < thick, "volumes must strictly increase with the wall: {thin} {mid} {thick}");
    let step = thick - mid;
    assert!(step > 0.0, "the 2.5->2.6 increment must be positive: {thin} {mid} {thick}");
    assert!(((mid - thin) - step).abs() < 0.01 * step, "increments differ by more than 1% of the 2.5->2.6 increment: {thin} {mid} {thick}");

    // Control 1: suppressing the right pleat makes the same acceptance path fail at its
    // presence check, before it measures anything. It proves the path is not vacuous about
    // "two joined pleats"; it does not show the numeric sweep is sensitive to the historic
    // backend failure.
    let mut suppressed = shelled_pleats();
    suppressed.execute("timeline.suppress", &json!({"feature": "PleatRight", "suppressed": true})).unwrap();
    let suppressed_result = sweep_volumes(&mut suppressed);
    eprintln!("suppressed-pleat control: {suppressed_result:?}");
    assert!(
        matches!(suppressed_result, Err(ref e) if e.contains("PleatRight is suppressed")),
        "the control must fail at the presence check, got {suppressed_result:?}"
    );

    // Control 2: building the right pleat as a body of its own leaves a detached extra body,
    // which the unfiltered "exactly one result named Case" check rejects.
    let mut detached = shelled_pleats_with("new_body");
    let detached_result = sweep_volumes(&mut detached);
    eprintln!("detached-body control: {detached_result:?}");
    assert!(
        matches!(detached_result, Err(ref e) if e.contains("expected exactly one result named Case")),
        "the control must reject the detached extra body, got {detached_result:?}"
    );

    // Control 3: the same open shell with no pleats measures as one Case but lacks the
    // pleats' 960 mm^3, so the analytic volume check rejects it. This proves the +960 term
    // is required, rather than the volume assertion passing for a shell alone.
    let mut plain = open_shell();
    let plain_volume = checked_volume(&mut plain, "2.5 mm").expect("the plain open shell measures as one Case");
    let absent = check_expected_volume(2.5, plain_volume);
    eprintln!("absent-volume control: plain {plain_volume} -> {absent:?}");
    assert!(absent.is_err(), "the +960 mm^3 pleat volume must be required, got {absent:?}");
}
