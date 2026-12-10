//! To Object extents on curved targets, and shells outside/both on curved bodies.

use std::f64::consts::PI;

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn body(s: &mut Session, b: &str) -> Value {
    run(s, "inspect.measure", json!({ "bodies": [b] }))["bodies"][0].clone()
}

fn stepped_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "step_height", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "step_height", "operation": "join"}));
    s
}

/// A column beside a step ends at the step's top, including when the To point lies on an
/// edge or corner shared with a vertical wall (#3729).
#[test]
fn extrude_to_a_planar_face_boundary_ends_at_its_plane() {
    for to in [[5, 0, 20], [5, 5, 20], [0, 0, 20], [1000, 1000, 20]] {
        let mut s = stepped_block();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [8, 0], "radius": 1.5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"to": to, "operation": "join"}));
        let b = body(&mut s, "Block");
        let top = b["bbox"]["max"][2].as_f64().unwrap();
        let volume = b["volume_mm3"].as_f64().unwrap();
        assert!((top - 20.0).abs() < 1e-6, "To {to:?}: z max {top}");
        assert!((volume - (5000.0 + 10.0 * PI * 1.5 * 1.5)).abs() < 0.1, "To {to:?}: volume {volume}");
    }
}

/// The face chosen at an edge must also be the stored reference: raising the step must raise
/// the end of the extrusion, including after a save/reload.
#[test]
fn extrude_to_a_planar_face_boundary_follows_it_after_reload() {
    for to in [[5, 0, 20], [5, 5, 20]] {
        let mut s = stepped_block();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [8, 0], "radius": 1.5}));
        run(&mut s, "sketch.finish", json!({}));
        // A negative reach with an offset past the target, away from the start.
        run(&mut s, "solid.extrude", json!({"to": to, "to_offset": 2, "operation": "new", "body_name": "Post"}));
        let b = body(&mut s, "Post");
        assert!((b["bbox"]["min"][2].as_f64().unwrap() - 18.0).abs() < 1e-6, "{b}");
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut cold = Session::new(doc);
        for current in [&mut s, &mut cold] {
            run(current, "parameters.change", json!({"name": "step_height", "expression": "15 mm"}));
            let b = body(current, "Post");
            let volume = b["volume_mm3"].as_f64().unwrap();
            assert!((b["bbox"]["min"][2].as_f64().unwrap() - 23.0).abs() < 1e-6, "{b}");
            assert!((b["bbox"]["max"][2].as_f64().unwrap() - 30.0).abs() < 1e-6, "{b}");
            assert!((volume - 7.0 * PI * 1.5 * 1.5).abs() < 0.1, "{b}");
            assert!(current.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", current.model.results);
        }
    }
}

/// A square post extruded up to a horizontal cylinder (axis along x, r 10, centre z 30): its
/// top takes the cylinder's shape, so the post is shortest in the middle.
#[test]
fn extrude_to_a_cylinder_follows_it() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -4], "p1": [4, 4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 20], "body_name": "Post"}));
    let b = body(&mut s, "Post");
    // Highest at the post's sides (y = ±4): z = 30 − √(100 − 16); the volume follows the arc.
    let top = b["bbox"]["max"][2].as_f64().unwrap_or(0.0);
    assert!((top - (30.0 - (100.0f64 - 16.0).sqrt())).abs() < 1e-3, "{b}");
    // ∫ over y of (30 − √(100 − y²)) × 8 (x width), y from −4 to 4.
    let n = 2000;
    let want: f64 = (0..n).map(|i| -4.0 + 8.0 * (i as f64 + 0.5) / n as f64).map(|y| (30.0 - (100.0 - y * y).sqrt()) * 8.0 * 8.0 / n as f64).sum();
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() < want * 2e-3, "{} vs {want}", b["volume_mm3"]);
}

/// A round post extruded up to a sphere (r 15 at z 40): it stops on the sphere's underside.
#[test]
fn extrude_to_a_sphere_follows_it() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 40], "radius": 15, "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 25], "body_name": "Post"}));
    let b = body(&mut s, "Post");
    let top = b["bbox"]["max"][2].as_f64().unwrap_or(0.0);
    assert!((top - (40.0 - (225.0f64 - 25.0).sqrt())).abs() < 1e-2, "{b}");
    // Volume: cylinder to z 25 plus the ring between the sphere cap and the plane z = 25.
    let cap = |r: f64| 40.0 - (225.0 - r * r).sqrt();
    let n = 2000;
    let want: f64 = (0..n).map(|i| 5.0 * (i as f64 + 0.5) / n as f64).map(|r| cap(r) * 2.0 * PI * r * 5.0 / n as f64).sum();
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() < want * 2e-3, "{} vs {want}", b["volume_mm3"]);
}

/// Shell Outside and Both on a cylinder (open top): exact offsets of the curved wall.
#[test]
fn shell_outside_and_both_on_a_cylinder() {
    let shell = |dir: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "C"}));
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, 20]], "thickness": 2, "direction": dir}));
        body(&mut s, "C")["volume_mm3"].as_f64().unwrap_or(0.0)
    };
    let out = PI * (144.0 * 22.0 - 100.0 * 20.0);
    assert!((shell("outside") - out).abs() < out * 1e-3, "{} vs {out}", shell("outside"));
    let both = PI * (121.0 * 21.0 - 81.0 * 19.0);
    assert!((shell("both") - both).abs() < both * 1e-3, "{} vs {both}", shell("both"));
}

/// A ring section revolved To Object up to a post standing in its path: it ends on the post's
/// round side (touching, not overlapping), between first contact and the post's centre.
#[test]
fn revolve_to_a_cylinder_follows_it() {
    for side in [1.0, -1.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 14.0 * side, -5], "radius": 4, "height": 15, "body_name": "Post"}));
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [15, 0], [15, 5], [10, 5]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let r = s.execute("solid.revolve", &json!({"sketch": "S", "axis": "y", "to": [4, 14.0 * side, 2], "body_name": "Arc"}));
        if r.is_err() {
            continue; // the post on the side the revolve turns away from is past the turn
        }
        let st = s.model.state();
        let (arc, post) = (st.body("Arc").unwrap(), st.body("Post").unwrap());
        let overlap = solidcraft_kernel::boolean(&arc.body, &post.body, solidcraft_kernel::BoolOp::Intersect)
            .ok()
            .flatten()
            .map(|b| solidcraft_kernel::measure(&b).map(|m| m.volume).unwrap_or(0.0))
            .unwrap_or(0.0);
        assert!(overlap < 1e-3, "no overlap: {overlap}");
        let v = solidcraft_kernel::measure(&arc.body).unwrap().volume;
        let full = PI * (225.0 - 100.0) * 5.0;
        // The post is at a quarter turn one way (three quarters the other): the ring stops
        // short of the post's centre line, within its half-width of it.
        let turned = v / full * 360.0;
        let to_centre = if turned < 180.0 { 90.0 } else { 270.0 };
        assert!(turned < to_centre && turned > to_centre - 30.0, "{turned}°");
        return;
    }
    panic!("neither post was reached");
}

/// To Object picks the face that is at the picked point, not the first body with any face
/// near it. Here the pick is on a post (r 2.75) only 2 mm above a plate: the ridge must end
/// on the post. Before, the plate (within 5 % of its size of the pick) was taken as the
/// target, nothing trimmed the tool, and the ridge ran past the post.
#[test]
fn extrude_to_a_cylinder_beside_another_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-98, -5, 0], "length": 101, "width": 10, "height": 3, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 2.75, "height": 10, "body_name": "Post"}));
    // A ridge above the plate, y -1.5..0, z 4..7, from the plate's far end towards the post.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-98, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "End"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1.5, 4], "p1": [0, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "End", "to": [-2.75, 0, 5], "operation": "new", "body_name": "Ridge"}));
    let b = body(&mut s, "Ridge");
    // Its end follows the post: farthest at the ridge's edge y = -1.5, x = -√(2.75² − 1.5²).
    let end = b["bbox"]["max"][0].as_f64().unwrap_or(f64::MAX);
    assert!((end + (2.75f64 * 2.75 - 1.5 * 1.5).sqrt()).abs() < 1e-3, "{b}");
    assert!((b["bbox"]["min"][0].as_f64().unwrap_or(0.0) + 98.0).abs() < 1e-6, "{b}");
}

/// A window cut To Object through the side of a tube (r 20 outside, 18 inside), up to the inside
/// face: it takes the wall under the profile and nothing else. Before, the tool ended in the
/// curved inner face: the tool less the tube kept only the air before the wall and cut nothing,
/// or the boolean failed on the coincident curved faces. Picking the outside face from inside
/// the wall cuts back to it.
#[test]
fn cut_to_the_far_side_of_a_curved_wall() {
    let tube = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 20, "body_name": "Tube"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bore"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 18}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Bore", "distance": 20, "operation": "cut"}));
        s
    };
    let volume = |s: &mut Session| body(s, "Tube")["volume_mm3"].as_f64().unwrap_or(0.0);
    let wall = |x: f64, r: f64| (r * r - x * x).sqrt();
    let n = 2000;
    let between = |r0: f64, r1: f64| -> f64 {
        (0..n).map(|i| -3.0 + 6.0 * (i as f64 + 0.5) / n as f64).map(|x| (wall(x, r1) - wall(x, r0)) * 4.0 * 6.0 / n as f64).sum()
    };
    // From outside the tube, through the wall, to its inside face.
    let mut s = tube();
    let whole = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Window"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Window", "to": [0, -18, 10], "operation": "cut"}));
    let removed = whole - volume(&mut s);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // The same window cut 20 mm, ending in the bore: the tube's own facets set its volume.
    let mut plain = tube();
    run(&mut plain, "sketch.create", json!({"plane": {"origin": [0, -30, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Window"}));
    run(&mut plain, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(&mut plain, "sketch.finish", json!({}));
    run(&mut plain, "solid.extrude", json!({"sketch": "Window", "distance": -20, "operation": "cut"}));
    let reference = whole - volume(&mut plain);
    assert!((removed - reference).abs() < reference * 1e-6, "removed {removed}, a 20 mm cut {reference}");
    let want = between(18.0, 20.0);
    assert!((removed - want).abs() < want * 2e-2, "removed {removed}, want {want}");
    // From inside the wall (y = -19) back out to the outside face.
    let mut s = tube();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -19, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Window"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Window", "to": [0, -20, 10], "operation": "cut"}));
    let removed = whole - volume(&mut s);
    let want: f64 = (0..n).map(|i| -3.0 + 6.0 * (i as f64 + 0.5) / n as f64).map(|x| (wall(x, 20.0) - 19.0) * 4.0 * 6.0 / n as f64).sum();
    assert!((removed - want).abs() < want * 2e-2, "removed {removed}, want {want}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
/// #16713: a Cut To Object from a face of the body (the profile starts inside its material) up to
/// a curved face the body also has, a bore here, was refused with "nothing lies between the
/// profile and the To object": the tool less the body kept only the air beyond. It takes the
/// material between the profile and the bore's surface, as the preview shows.
#[test]
fn cut_to_a_curved_face_from_inside_the_material_takes_the_material_between() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"}));
    // A bore along y, radius 2, its axis at z 6: its underside is 4 mm above the bottom.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Bore"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 6], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bore", "distance": -20, "operation": "cut"}));
    let before = body(&mut s, "Block")["volume_mm3"].as_f64().unwrap_or(0.0);
    // A slot on the bottom face, 2 wide and 10 long, up to the bore's underside.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1, -5], "p1": [1, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "to": [0, 0, 4], "operation": "cut"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let removed = before - body(&mut s, "Block")["volume_mm3"].as_f64().unwrap_or(0.0);
    // The slot's material under the bore: over x in [-1, 1] the area between z = 0 and the
    // bore's underside z = 6 - sqrt(4 - x^2) is 12 - (sqrt(3) + 2 pi / 3) = 8.173554, times
    // the slot's 10 mm length.
    let want = 81.73554;
    assert!((removed - want).abs() < want * 1e-2, "removed {removed}, want {want}");
}

/// #16713: a Join To Object from the air up to a curved face, the underside of a bar, adds the
/// post between the profile and that surface: the bar and the post make one body.
#[test]
fn join_up_to_a_curved_face_adds_the_material_between() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 20], "operation": "join"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let joined = body(&mut s, "Bar")["volume_mm3"].as_f64().unwrap_or(0.0);
    // The bar is 100 pi * 40 = 4000 pi. The post over x in [-4, 4], y in [-5, 5] runs from z = 0 up
    // to the bar's underside z = 30 - sqrt(100 - y^2): its section is
    // 300 - (25 sqrt(3) + 50 pi / 3) over y, so 8 * that = 2400 - 200 sqrt(3) - 400 pi / 3 =
    // 1634.7108 in volume. It lies wholly outside the bar, so the volumes add.
    let want = 4000.0 * PI + 1634.7108;
    assert!((joined - want).abs() < want * 1e-3, "joined {joined}, want {want}");
}

/// #16713: a profile that only partly lies over the To face is refused, not run on past it.
#[test]
fn cut_to_a_curved_face_the_profile_partly_misses_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    // 24 across the bar's 20: the profile reaches past its side.
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -12], "p1": [4, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "to": [0, 0, 20], "body_name": "Post"})).expect_err("refused");
    assert!(err.to_string().contains("reaches past the To face"), "{err}");
}

/// A nonzero To offset on the certified non-square route is refused before any fallback, with
/// the document unchanged; offset 0 succeeds; the square-planar ±2 behavior is unchanged.
#[test]
fn a_curved_to_offset_is_refused_and_planar_offsets_still_move() {
    for off in [2.0, -2.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let err = s
            .execute("solid.extrude", &json!({"sketch": "P", "to": [0, 0, 20], "to_offset": off, "operation": "new", "body_name": "Post"}))
            .expect_err("refused");
        assert!(err.to_string().contains("a To offset on a curved or slanted face is not supported yet"), "{err}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    let mut zero = Session::default();
    run(&mut zero, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut zero, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut zero, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
    run(&mut zero, "sketch.finish", json!({}));
    run(&mut zero, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 20], "to_offset": 0, "operation": "new", "body_name": "Post"}));
    assert!(body(&mut zero, "Post")["volume_mm3"].as_f64().unwrap_or(0.0) > 0.0);
    for (off, want) in [(2.0, 1200.0), (-2.0, 800.0)] {
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Box"}));
        run(&mut p, "sketch.create", json!({"plane": "XY", "name": "Q"}));
        run(&mut p, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
        run(&mut p, "sketch.finish", json!({}));
        run(&mut p, "solid.extrude", json!({"sketch": "Q", "to": [0, 0, 10], "to_offset": off, "operation": "new", "body_name": "Post"}));
        assert!((body(&mut p, "Post")["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() < 1e-6);
    }
}

/// A freeform face proved planar by construction takes the certified split route with a known
/// stop; a wider profile that cannot be certified is refused, not accepted by whole-body trim.
#[test]
fn a_freeform_face_that_cannot_be_certified_refuses() {
    // A square-to-circle loft's side is freeform; a profile wider than its trim cannot be
    // certified, so the route refuses specifically instead of falling back to whole-body trim.
    let mut w = Session::default();
    run(&mut w, "sketch.create", json!({"plane": "XY", "name": "L0"}));
    run(&mut w, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
    run(&mut w, "sketch.finish", json!({}));
    run(&mut w, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "L1"}));
    run(&mut w, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut w, "sketch.finish", json!({}));
    run(&mut w, "solid.loft", json!({"sections": [{"sketch": "L0"}, {"sketch": "L1"}], "body_name": "Loft"}));
    let faces = run(&mut w, "model.faces", json!({"body": "Loft"}))["faces"].as_array().cloned().unwrap_or_default();
    let free = faces.iter().find(|f| f["plane_normal"].is_null() && f["point"].is_array()).expect("freeform face");
    let at = free["point"].clone();
    let a = at.as_array().cloned().unwrap_or_default();
    let (ax, ay, az) = (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), a[2].as_f64().unwrap_or(0.0));
    run(&mut w, "sketch.create", json!({"plane": {"origin": [ax - 10.0, ay, az], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Wide"}));
    run(&mut w, "sketch.rectangle.two_point", json!({"p0": [-10, -5], "p1": [10, 5]}));
    run(&mut w, "sketch.finish", json!({}));
    let err = w.execute("solid.extrude", &json!({"sketch": "Wide", "to": at, "operation": "cut"})).expect_err("freeform refusal");
    assert!(err.to_string().contains("Cannot split the extrusion at the selected freeform face"), "{err}");
}

/// A trimmed sphere cap reaches the splitter and refuses with the contextual construction
/// message, keeping the kernel diagnostic as detail; the document is unchanged.
#[test]
fn a_trimmed_sphere_cap_refuses_with_context_and_leaves_the_design_unchanged() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 40], "radius": 15, "body_name": "Ball"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 45], "length": 40, "width": 40, "height": 20, "body_name": "Cutter"}));
    run(&mut s, "solid.combine", json!({"target": "Ball", "tools": ["Cutter"], "operation": "cut"}));
    let faces = run(&mut s, "model.faces", json!({"body": "Ball"}))["faces"].as_array().cloned().unwrap_or_default();
    let spherical = faces.iter().find(|f| f["plane_normal"].is_null()).expect("cap face");
    let at = spherical["point"].clone();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "to": at, "operation": "cut"})).expect_err("cap refusal");
    assert!(err.to_string().contains("Cannot split the extrusion at the selected face"), "{err}");
    assert!(err.to_string().contains("status 1001"), "the kernel detail stays: {err}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
}

/// A slanted cut leaves two disconnected pieces: assert both, their total, and the removal.
#[test]
fn a_slanted_plane_to_cut_leaves_two_measured_pieces() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "RampSec"}));
    run(&mut s, "sketch.line", json!({"points": [[-10, -10], [10, -10], [10, 10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "RampSec", "distance": 10, "body_name": "Ramp"}));
    let whole = body(&mut s, "Ramp")["volume_mm3"].as_f64().unwrap_or(0.0);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 0], "x_dir": [0, -1, 0], "y_dir": [0, 0, 1]}, "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, 0], "p1": [5, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "to": [5, 5, 5], "operation": "cut"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().cloned().unwrap_or_default();
    let vols: Vec<f64> = bodies.iter().map(|b| b["volume_mm3"].as_f64().unwrap_or(0.0)).collect();
    assert_eq!(bodies.len(), 2, "the cut leaves two pieces: {vols:?}");
    let total: f64 = vols.iter().sum();
    assert!((total - 1000.0).abs() < 1.0, "the pieces total {total}: {vols:?}");
    let mut sorted = vols.clone();
    sorted.sort_by(f64::total_cmp);
    assert!((sorted[0] - 125.0).abs() < 1.0 && (sorted[1] - 875.0).abs() < 1.0, "pieces {vols:?}");
    assert!((whole - total - 1000.0).abs() < 1.0, "removed {}, pieces {vols:?}", whole - total);
}

/// Restored coverage: curved NewBody volume and face count.
#[test]
fn a_curved_new_body_is_the_post_with_six_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "to": [0, 0, 20], "operation": "new", "body_name": "Post"}));
    let post = body(&mut s, "Post");
    let want = 2400.0 - 200.0 * 3.0_f64.sqrt() - 400.0 * PI / 3.0;
    assert!((post["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() / want < 1e-3, "{post}");
    assert_eq!(post["faces"].as_u64(), Some(6), "{post}");
}

/// Restored coverage: planar Intersect volume and face count.
#[test]
fn a_planar_to_intersect_is_one_thousand_with_six_faces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Q", "to": [0, 0, 10], "operation": "intersect"}));
    let b = body(&mut s, "Box");
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - 1000.0).abs() < 1e-6, "{b}");
    assert_eq!(b["faces"].as_u64(), Some(6), "{b}");
}

/// Planar ±2 offsets move the stop and keep six faces.
#[test]
fn planar_to_offsets_move_and_keep_six_faces() {
    for (off, want) in [(2.0, 1200.0), (-2.0, 800.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Box"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Q", "to": [0, 0, 10], "to_offset": off, "operation": "new", "body_name": "Post"}));
        let b = body(&mut s, "Post");
        assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() < 1e-6, "offset {off}: {b}");
        assert_eq!(b["faces"].as_u64(), Some(6), "offset {off}: {b}");
    }
}

/// The overhang refusal is atomic, with NewBody requested explicitly.
#[test]
fn a_curved_overhang_refusal_is_atomic() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -12], "p1": [4, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "to": [0, 0, 20], "operation": "new", "body_name": "Post"})).expect_err("refused");
    assert!(err.to_string().contains("reaches past the To face"), "{err}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
}

/// A negative To with a nonzero second distance is refused on the certified route.
#[test]
fn a_negative_to_with_distance2_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s
        .execute(
            "solid.extrude",
            &json!({"sketch": "P", "to": [0, 0, 20], "distance2": 3, "direction": "negative", "operation": "new", "body_name": "Post"}),
        )
        .expect_err("refused");
    assert!(err.to_string().contains("nonzero second distance"), "{err}");
}

/// A tiny positive second distance is nonzero and refused on the certified route.
#[test]
fn a_tiny_second_distance_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s
        .execute(
            "solid.extrude",
            &json!({"sketch": "P", "to": [0, 0, 20], "distance2": 1e-13, "direction": "negative", "operation": "new", "body_name": "Post"}),
        )
        .expect_err("refused");
    assert!(err.to_string().contains("nonzero second distance"), "{err}");
}

/// A To face the profile centre's line misses is refused honestly.
#[test]
fn a_to_face_the_centre_line_misses_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    // Far beside the bar: the centre line along z misses every face of it.
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, 15], "p1": [4, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "to": [0, 0, 20], "operation": "new", "body_name": "Post"})).expect_err("refused");
    assert!(err.to_string().contains("profile centre's path does not meet the selected face"), "{err}");
}

/// A nonzero From level starts the tool there; the To crossing gives the known length.
#[test]
fn a_nonzero_from_level_starts_the_certified_tool() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, -2], "p1": [2, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Q", "from": [0, 0, -100], "to": [0, 0, 10], "operation": "new", "body_name": "Post"}));
    let b = body(&mut s, "Post");
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - 4.0 * 4.0 * 110.0).abs() < 1e-6, "{b}");
}

/// Two exact crossings of the selected cylinder, equally near the pick's level, are ambiguous
/// and refused before any direction is chosen.
#[test]
fn equal_crossings_on_both_sides_are_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 20, "body_name": "C"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-3, 8], "p1": [3, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    // The centre is inside the cylinder: the line exits at y = ±20, and the pick on the side
    // at y = 0 is exactly between their levels.
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "to": [20, 0, 10], "body_name": "Post"})).expect_err("ambiguous");
    assert!(err.to_string().contains("equally near the pick"), "{err}");
}

/// A square planar From face gives its exact plane level, not the projected pick; the post
/// starts on that plane and has the known volume.
#[test]
fn a_square_planar_from_face_gives_its_exact_level() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    // The pick is off the centre (3, 3) but on the plate's top face at z = 10.
    run(&mut s, "solid.extrude", json!({"sketch": "P", "from": [3, 3, 10], "to": [0, 0, 20], "operation": "new", "body_name": "Post"}));
    let b = body(&mut s, "Post");
    assert!((b["bbox"]["min"][2].as_f64().unwrap_or(0.0) - 10.0).abs() < 1e-6, "{b}");
    // The bar's underside is z = 30 - sqrt(100 - y^2): over y in [-5, 5] and 8 wide,
    // 8 * (200 - (5 sqrt(75) + 100 asin(0.5))).
    let want = 8.0 * (200.0 - (5.0 * 75f64.sqrt() + 100.0 * 0.5f64.asin()));
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - want).abs() < want * 2e-3, "{} vs {want}", b["volume_mm3"]);
}

/// A slanted planar From face on the certified route is refused explicitly, not accepted by a
/// projected pick.
#[test]
fn a_slanted_from_face_is_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "W", "distance": 10, "taper": 10, "operation": "new", "body_name": "Wedge"}));
    let faces = run(&mut s, "model.faces", json!({"body": "Wedge"}))["faces"].as_array().cloned().unwrap_or_default();
    let slanted =
        faces.iter().find(|f| f["plane_normal"].as_array().is_some_and(|n| n[2].as_f64().unwrap_or(1.0).abs() < 0.9)).expect("tapered side face");
    let at = slanted["point"].clone();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, -5], "p1": [4, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s
        .execute("solid.extrude", &json!({"sketch": "P", "from": at, "to": [0, 0, 20], "operation": "new", "body_name": "Post"}))
        .expect_err("slanted From");
    assert!(err.to_string().contains("a slanted or non-planar From face"), "{err}");
}

/// A nonzero From below the sketch origin with the To face just above it: the reach is
/// start-relative, so the tool is the exact 5 mm between them.
#[test]
fn a_nonzero_from_below_the_origin_reaches_a_face_just_above_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, -100], "length": 20, "width": 20, "height": 5, "body_name": "Lower"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, -2], "p1": [2, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "from": [0, 0, -100], "to": [0, 0, -95], "operation": "new", "body_name": "Post"}));
    let b = body(&mut s, "Post");
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - 4.0 * 4.0 * 5.0).abs() < 1e-6, "{b}");
}

/// The mirrored nonzero start above the origin, reaching down to a face just below it.
#[test]
fn a_nonzero_from_above_the_origin_reaches_a_face_just_below_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 95], "length": 20, "width": 20, "height": 5, "body_name": "Upper"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, -2], "p1": [2, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "from": [0, 0, 100], "to": [0, 0, 95], "operation": "new", "body_name": "Post"}));
    let b = body(&mut s, "Post");
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - 4.0 * 4.0 * 5.0).abs() < 1e-6, "{b}");
}

/// A slanted To face crossed exactly at the start plane is refused: the end must stay beyond
/// the start.
#[test]
fn a_to_face_crossed_at_the_start_is_refused() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "W", "distance": 20, "taper": 10, "operation": "new", "body_name": "Wedge"}));
    let faces = run(&mut s, "model.faces", json!({"body": "Wedge"}))["faces"].as_array().cloned().unwrap_or_default();
    let slanted =
        faces.iter().find(|f| f["plane_normal"].as_array().is_some_and(|n| n[2].as_f64().unwrap_or(1.0).abs() < 0.9)).expect("tapered side face");
    let at = slanted["point"].clone();
    let a = at.as_array().cloned().unwrap_or_default();
    let (ax, ay, az) = (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), a[2].as_f64().unwrap_or(0.0));
    // The profile plane is 5 mm below the picked face and the start offset is 5: the exact
    // crossing is beyond the profile centre but exactly at the start level.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [ax, ay, az - 5.0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, -2], "p1": [2, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s
        .execute("solid.extrude", &json!({"sketch": "P", "to": at, "start_offset": 5, "operation": "new", "body_name": "Post"}))
        .expect_err("at the start");
    assert!(err.to_string().contains("stays beyond the start"), "{err}");
}

/// A From level below the sketch with a slanted To face crossed at -95: travel is +5 from the
/// start, although the exact hit is on the sketch plane's negative side.
#[test]
fn a_displaced_start_below_the_sketch_travels_to_the_hit() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -100], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "L0"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -10], "p1": [5, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [10, 0, -90], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "L1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -10], "p1": [5, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "L0"}, {"sketch": "L1"}], "body_name": "Loft"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, -2], "p1": [2, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "from": [0, 0, -100], "to": [0, 0, -95], "operation": "new", "body_name": "WedgePiece"}));
    let b = body(&mut s, "WedgePiece");
    // The slanted side is x = z + 95 over this profile: height 5 + x over x in [-2, 2].
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - 80.0).abs() < 1e-6, "{b}");
}

/// The mirrored From level above the sketch, crossing the slanted To face at +95: travel is -5.
#[test]
fn a_displaced_start_above_the_sketch_travels_to_the_hit() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 100], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "L0"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -10], "p1": [5, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [10, 0, 90], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "L1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -10], "p1": [5, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "L0"}, {"sketch": "L1"}], "body_name": "Loft"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, -2], "p1": [2, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "from": [0, 0, 100], "to": [0, 0, 95], "operation": "new", "body_name": "WedgePiece"}));
    let b = body(&mut s, "WedgePiece");
    assert!((b["volume_mm3"].as_f64().unwrap_or(0.0) - 80.0).abs() < 1e-6, "{b}");
}

/// An unrelated sheet body in the document must not switch a solid To operation that misses the
/// selected face onto the sheet fallback: it still refuses honestly.
#[test]
fn an_unrelated_sheet_does_not_excuse_a_solid_to_miss() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, 15], "p1": [4, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s
        .execute("solid.extrude", &json!({"sketch": "P", "to": [0, 0, 20], "operation": "cut", "participants": ["Bar"], "body_name": "Post"}))
        .expect_err("refused");
    assert!(err.to_string().contains("profile centre's path does not meet the selected face"), "{err}");
}

/// An unnamed solid cut in a component without a sheet still refuses when another component
/// holds a sheet: the boolean defaults are component-scoped.
#[test]
fn an_unnamed_solid_boolean_in_a_component_without_a_panel_refuses() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "component.create", json!({"name": "Other"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, 15], "p1": [4, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "to": [0, 0, 20], "operation": "cut", "body_name": "Post"})).expect_err("refused");
    assert!(err.to_string().contains("profile centre's path does not meet the selected face"), "{err}");
}

/// An unnamed NewBody to a solid face does not take the sheet fallback merely because another
/// component holds a sheet.
#[test]
fn an_unnamed_new_body_to_a_solid_face_ignores_a_panel_elsewhere() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [-20, 0, 30], "axis": [1, 0, 0], "radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut s, "component.create", json!({"name": "Other"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-4, 15], "p1": [4, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("solid.extrude", &json!({"sketch": "P", "to": [0, 0, 20], "body_name": "Post"})).expect_err("refused");
    assert!(err.to_string().contains("profile centre's path does not meet the selected face"), "{err}");
}
