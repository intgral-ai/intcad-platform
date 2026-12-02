//! Independently authored synthetic rounded-rim regression fixture (INT-1501 D2, Task 1).
//!
//! Topology, chosen here (not from any owner design or `.sc` bytes):
//!
//! - `Case`: box `[0, 240] x [0, 80] x [0, 60]` mm, shelled open on the top face with a
//!   3 mm wall.
//! - `NearRim`: the near end face's outer loop (x = 0) rounded R10, so the case has a
//!   rounded rim at the cut end.
//! - `RemoteRound`: the far end face's outer loop (x = 240) rounded R1, 240 mm from the
//!   near end. This is the separate remote round.
//! - The window cut is a 63 x 33 x 25 mm box at the near top corner, from
//!   `[-3, -3, 40]` to `[60, 30, 65]`: it opens through the front wall (y = 0), the near
//!   end wall (x = 0) and the open top rim, leaving the case one connected shell. It is
//!   an independently chosen corner opening; a mid-wall rectangular window in this
//!   independent shell adds four native faces (two jambs, sill and a split open rim),
//!   so it cannot preserve the frozen "+3" behaviour.
//!
//! The tests preserve the historical assertions from the frozen
//! `crates/engine/src/tests/rim_cut.rs` as behaviour, not owner geometry:
//! - every native face meshes at `faces(0.05)`, with no non-positive face area;
//! - at the timeline positions before and after the remote round, the window cut
//!   resolves with no feature error or warning, adds exactly three native faces, and
//!   leaves one connected shell.
//!
//! Author/provenance: written for this local-only candidate by an OpenCode subagent
//! (DeepSeek V4.1 Flash Eco) on 2026-11-30 from generic `solid.box`, `solid.shell`,
//! `solid.fillet` and `timeline.roll_to` commands. No owner fixture was opened or
//! copied. Proposed licence for later owner review: Apache-2.0 OR MIT, matching the
//! candidate repository; no rights are claimed here. This is a candidate fixture: a
//! CAD reviewer must independently approve failure-mode correspondence.

use serde_json::{Value, json};
use solidcraft_engine::Session;

/// Chord tolerance used by the frozen mesh regression.
const FACE_TOLERANCE: f64 = 0.05;
/// Native faces after both rounds in the configured synthetic topology.
const ROUNDED_FACE_COUNT: usize = 19;
/// Curved faces contributed by the two rounded loops (four per loop).
const ROUNDED_CURVED_FACE_COUNT: usize = 8;
/// Native faces after `NearRim` but before `RemoteRound`.
const BEFORE_REMOTE_ROUND_FACE_COUNT: usize = 15;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Builds the synthetic case. `remote_round` is false only for the red sensitivity
/// control: without it the configured rounded topology and face count no longer hold.
fn synthetic_case(remote_round: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 240, "width": 80, "height": 60, "body_name": "Case"}));
    run(&mut s, "solid.shell", json!({"faces": [[120, 40, 60]], "thickness": 3}));
    run(
        &mut s,
        "solid.fillet",
        json!({
            "edges": [[0, 40, 0], [0, 0, 30], [0, 80, 30], [0, 40, 60]],
            "radius": 10,
            "name": "NearRim"
        }),
    );
    if remote_round {
        run(
            &mut s,
            "solid.fillet",
            json!({
                "edges": [[240, 40, 0], [240, 0, 30], [240, 80, 30], [240, 40, 60]],
                "radius": 1,
                "name": "RemoteRound"
            }),
        );
    }
    s
}

fn open_at(feature: &str) -> Session {
    let mut s = synthetic_case(true);
    run(&mut s, "timeline.roll_to", json!({"feature": feature}));
    s
}

fn case_faces(s: &Session) -> usize {
    s.model.state().body("Case").map(|b| b.body.face_count()).unwrap_or_else(|| panic!("no Case body"))
}

fn feature_problems(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.clone().or_else(|| r.warning.clone())).collect()
}

/// The window cut through the near end's front wall and open rim, at the near top corner.
fn cut_window(s: &mut Session) -> Value {
    run(
        s,
        "solid.box",
        json!({
            "corner": [-3, -3, 40],
            "length": 63,
            "width": 33,
            "height": 25,
            "operation": "cut",
            "targets": ["Case"]
        }),
    )
}

/// A displaced window entirely inside the open cavity: it crosses no material and is the
/// red control for the cut test's exact `+3` assertion.
fn displaced_window(s: &mut Session) -> Value {
    run(
        s,
        "solid.box",
        json!({
            "corner": [60, 40, 38],
            "length": 120,
            "width": 6,
            "height": 27,
            "operation": "cut",
            "targets": ["Case"]
        }),
    )
}

/// Every native face of the synthetic rounded rim meshes at the frozen tolerance.
#[test]
fn every_native_face_of_synthetic_rounded_rim_meshes() {
    let s = synthetic_case(true);
    assert!(feature_problems(&s).is_empty(), "{:?}", feature_problems(&s));
    let state = s.model.state();
    let case = state.body("Case").map(|b| b.body.clone()).unwrap_or_else(|| panic!("no Case body"));
    assert_eq!(case.face_count(), ROUNDED_FACE_COUNT, "configured rounded-rim topology");
    let faces = case.faces(FACE_TOLERANCE).unwrap();
    assert_eq!(faces.len(), case.face_count(), "every native face is covered by the mesh");
    let unmeshed: Vec<usize> = faces.iter().filter(|f| f.area <= 0.0).map(|f| f.index).collect();
    assert!(unmeshed.is_empty(), "faces with no mesh: {unmeshed:?}");
    let curved = faces.iter().filter(|f| f.plane_normal.is_none()).count();
    assert_eq!(curved, ROUNDED_CURVED_FACE_COUNT, "the rounded loops contribute curved faces");
    assert!(case.validity().is_empty(), "{:?}", case.validity());
}

/// The window cut adds exactly three native faces at both timeline positions around the
/// remote round, with no feature error or warning, in one connected shell.
#[test]
fn window_cut_adds_three_faces_on_either_side_of_remote_round() {
    let mut before = open_at("NearRim");
    let mut after = open_at("RemoteRound");
    let (before_faces, after_faces) = (case_faces(&before), case_faces(&after));
    assert_eq!(before_faces, BEFORE_REMOTE_ROUND_FACE_COUNT, "topology before the remote round");
    assert_eq!(after_faces, ROUNDED_FACE_COUNT, "topology after the remote round");

    let before_cut = cut_window(&mut before);
    let after_cut = cut_window(&mut after);
    let id = |out: &Value| out["feature"].as_u64().unwrap_or_else(|| panic!("no cut feature: {out}"));
    for (s, out) in [(&before, &before_cut), (&after, &after_cut)] {
        let result = s.model.result(id(out)).unwrap_or_else(|| panic!("no cut result: {out}"));
        assert!(result.error.is_none() && result.warning.is_none(), "{result:?}");
        assert!(out["warning"].is_null(), "the cut command warned: {out}");
        assert!(feature_problems(s).is_empty(), "{:?}", feature_problems(s));
    }

    // The window's three faces, at both points of the timeline.
    assert_eq!(case_faces(&before), before_faces + 3, "window cut adds three native faces before the remote round");
    assert_eq!(case_faces(&after), after_faces + 3, "window cut adds three native faces after the remote round");
    let state = after.model.state();
    let case = state.body("Case").map(|b| b.body.clone()).unwrap_or_else(|| panic!("no Case body"));
    assert_eq!(case.shell_count(), 1, "the cut case remains one connected shell");
}

/// Red sensitivity control: without the remote round the configured face count no longer
/// holds, so the mesh test would fail rather than pass on unrounded geometry.
#[test]
#[should_panic(expected = "configured rounded-rim topology")]
fn without_the_remote_round_the_mesh_test_is_red() {
    let s = synthetic_case(false);
    let state = s.model.state();
    let case = state.body("Case").map(|b| b.body.clone()).unwrap_or_else(|| panic!("no Case body"));
    assert_eq!(case.face_count(), ROUNDED_FACE_COUNT, "configured rounded-rim topology");
}

/// Red sensitivity control: a window displaced into the cavity adds no faces, so the cut
/// test's exact `+3` assertion is sensitive to the cut position.
#[test]
#[should_panic(expected = "window cut adds three native faces after the remote round")]
fn a_displaced_window_makes_the_cut_test_red() {
    let mut s = open_at("RemoteRound");
    let before = case_faces(&s);
    displaced_window(&mut s);
    assert_eq!(case_faces(&s), before + 3, "window cut adds three native faces after the remote round");
}
