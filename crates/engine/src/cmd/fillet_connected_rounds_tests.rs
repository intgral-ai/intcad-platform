use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn bottom_rounds() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"corner_radius", "expression":"2 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Rectangle"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[25,25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"edges":[[12.5,0,0],[25,12.5,0],[12.5,25,0],[0,12.5,0]], "radius":"2 mm"}));
    s
}

fn volume(s: &mut Session) -> f64 {
    let value = run(s, "inspect.measure", json!({}));
    assert_eq!(value["body_count"], 1);
    let state = s.model.state();
    let body = &state.body("Block").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    value["total"]["volume_mm3"].as_f64().unwrap()
}

#[test]
fn issue1557_fillet_recomputes_and_survives_undo_and_reload() {
    for edges in [json!([[25, 0, 6]]), json!([[25, 0, 6], [24.287266336668306, 0.7127336633316916, 0.48266373325510686]])] {
        let mut s = bottom_rounds();
        let before = volume(&mut s);
        let out = run(&mut s, "solid.fillet", json!({"edges":edges, "radius":"corner_radius"}));
        let id = out["feature"].as_u64().unwrap();
        let after = volume(&mut s);
        assert!(after < before - 1.0);
        assert_eq!(s.doc.features.len(), 4);
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - before).abs() < 1e-6);
        run(&mut s, "edit.redo", json!({}));
        assert!((volume(&mut s) - after).abs() < 1e-6);
        run(&mut s, "parameters.change", json!({"name":"corner_radius", "expression":"1 mm"}));
        let smaller = volume(&mut s);
        assert!(smaller > after && smaller < before);
        assert!(run(&mut s, "timeline.inspect", json!({"feature":id}))["error"].is_null());
        let bytes = crate::io::write_design_container(&s.doc).unwrap();
        let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
        assert!((volume(&mut reopened) - smaller).abs() < 1e-6);
        assert_eq!(reopened.doc.features.len(), 4);
    }
}

#[test]
fn issue1557_failed_radius_keeps_the_existing_rounds() {
    let mut s = bottom_rounds();
    let before = s.doc.to_json();
    let v = volume(&mut s);
    let undo = s.undo.len();
    assert!(s.execute("solid.fillet", &json!({"edges":[[25,0,6]], "radius":"1000 mm"})).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
    assert!((volume(&mut s) - v).abs() < 1e-6);
}

/// A sizing refusal inside native construction on a plain body (#199's 14 x 6 x 10 bar, its four
/// uprights at r 3.5: past r 3 the rounds on each end cross). The diagnostic must be `TooLarge`
/// with the 3 mm fit, not the un-sized `NoRoom`; that is what distinguishes a size a smaller
/// radius fixes. This is not `issue1557_failed_radius_keeps_the_existing_rounds`: that edits an
/// already rounded body with r 1000 and checks the previous round survives, while this is a plain
/// body whose first round is refused. The design is the one it was given: `Session::execute`
/// restores `before.doc` only when it detects a change on `Err` (`engine/src/lib.rs:1864-1872`),
/// then returns the original error; no undo step.
#[test]
fn a_sizing_refused_round_leaves_the_design_as_it_was() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":14, "width":6, "height":10, "corner":[14,0,0], "body_name":"Block"}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let v = volume(&mut s);
    let uprights = json!([[14, 0, 5], [28, 0, 5], [14, 6, 5], [28, 6, 5]]);
    let e = s.execute("solid.fillet", &json!({"edges":uprights, "radius":3.5})).unwrap_err().to_string();
    assert!(e.contains("larger than the faces beside its edges allow"), "{e}");
    assert!(e.contains("the largest radius that fits is 3 mm"), "the 3 mm fit, not an un-sized NoRoom: {e}");
    assert_eq!(s.doc.to_json(), before, "a refused round leaves the design unchanged");
    assert_eq!(s.undo.len(), undo, "a refused round records no undo step");
    assert!((volume(&mut s) - v).abs() < 1e-6);
}

/// PREFLIGHT cancellation: a stop token set before the command starts (the state a closed design
/// leaves) makes the kernel refuse at its first check (`run_on`), before the copy; the token can
/// also stop an upstream call such as `try_clone`. The command fails and the design is unchanged.
/// Mid-operation cancellation reaches solidcore's checks through `Kernel::cancel`, but no public
/// hook says when; only a pre-set stop is deterministic without a seam. The unstopped control
/// shows the same round builds.
#[test]
fn a_preflight_cancelled_round_leaves_the_design_as_it_was() {
    let mut control = Session::default();
    run(&mut control, "solid.box", json!({"length":40, "width":30, "height":20, "body_name":"Block"}));
    run(&mut control, "solid.fillet", json!({"edges":[[20,0,20]], "radius":2}));
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40, "width":30, "height":20, "body_name":"Block"}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let stop = s.stop_token();
    stop.stop();
    let e = stop.within(|| s.execute("solid.fillet", &json!({"edges":[[20,0,20]], "radius":2}))).unwrap_err().to_string();
    assert!(e.contains("cancelled"), "{e}");
    assert_eq!(s.doc.to_json(), before, "a cancelled round leaves the design unchanged");
    assert_eq!(s.undo.len(), undo, "a cancelled round records no undo step");
}
