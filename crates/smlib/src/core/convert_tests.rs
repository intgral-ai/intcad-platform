//! solidcore's primitives through the flat arrays: each exports to a valid record of the right
//! volume, and the record comes back to an equal body. A body with a sealed void crosses with each region's enclosing shell first,
//! whatever order its arrays list the shells in (the capi's `PutEnclosingShellsFirst`).

use std::f64::consts::PI;

use solidcore_record::brep as b;

use super::boolean::boolean;
use super::{Body, from_arrays, make_box, make_cone, make_cylinder, make_sphere, make_torus, to_arrays, volume};
use crate::BooleanOp;
use crate::export::native;
use crate::import::{self, Arrays};

/// A primitive: solidcore's body and its analytic volume.
struct Case {
    body: Body,
    volume: f64,
}

fn case(name: &str) -> Case {
    let (body, volume) = match name {
        "box" => (make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]), 6000.0),
        "cylinder" => (make_cylinder([1.0, 2.0, -3.0], 5.0, 12.0), PI * 25.0 * 12.0),
        "sphere" => (make_sphere([1.0, 2.0, 3.0], 7.0), 4.0 / 3.0 * PI * 343.0),
        "cone" => (make_cone([0.0, 1.0, 2.0], 6.0, 0.0, 9.0), PI * 36.0 * 9.0 / 3.0),
        "frustum" => (make_cone([0.0, 1.0, 2.0], 6.0, 2.0, 9.0), PI * 9.0 / 3.0 * (36.0 + 12.0 + 4.0)),
        "torus" => (make_torus([1.0, -1.0, 0.5], 10.0, 3.0), 2.0 * PI * PI * 10.0 * 9.0),
        _ => panic!("{name}"),
    };
    Case { body: body.unwrap(), volume }
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

/// The record of solidcore's arrays, validated and its geometry checked.
fn record(a: &Arrays) -> b::Brep {
    let (rec, _) = native(a).unwrap();
    solidcraft_geom::brep::check::validate(&rec).unwrap();
    solidcraft_geom::brep::geometry::check(&rec).unwrap();
    rec
}

/// Every number in `a` within `tol` (relative past 1) of `b`'s, everything else equal.
fn close(a: &serde_json::Value, b: &serde_json::Value, tol: f64, at: &str) {
    use serde_json::Value as V;
    match (a, b) {
        (V::Number(x), V::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            assert!((x - y).abs() <= tol * x.abs().max(1.0), "{at}: {x} vs {y}");
        }
        (V::Array(x), V::Array(y)) => {
            assert_eq!(x.len(), y.len(), "{at}: length");
            for (i, (x, y)) in x.iter().zip(y).enumerate() {
                close(x, y, tol, &format!("{at}[{i}]"));
            }
        }
        (V::Object(x), V::Object(y)) => {
            assert_eq!(x.keys().collect::<Vec<_>>(), y.keys().collect::<Vec<_>>(), "{at}: keys");
            for (k, x) in x {
                close(x, &y[k], tol, &format!("{at}.{k}"));
            }
        }
        _ => assert_eq!(a, b, "{at}"),
    }
}

/// to_arrays gives a record that validates and whose geometry checks.
fn exports(name: &str) {
    record(&to_arrays(&case(name).body).unwrap());
}

/// solidcore's body measures its analytic volume.
fn measures(name: &str) {
    let c = case(name);
    let v = volume(&c.body, 1e-8).unwrap();
    assert!(rel(v, c.volume) < 1e-9, "{name}: solidcore volume {v} vs {}", c.volume);
}

/// record -> arrays -> from_arrays -> to_arrays -> record is the record, the volume exact.
fn round_trips(name: &str) {
    let c = case(name);
    let rec = record(&to_arrays(&c.body).unwrap());
    let back = from_arrays(&import::arrays(&rec, true).unwrap()).unwrap();
    let again = record(&to_arrays(&back).unwrap());
    close(&serde_json::to_value(&rec).unwrap(), &serde_json::to_value(&again).unwrap(), 1e-12, name);
    let v = volume(&back, 1e-8).unwrap();
    assert!(rel(v, c.volume) < 1e-9, "{name}: {v} vs {}", c.volume);
}

macro_rules! primitive {
    ($m:ident, $name:literal $(, volume: $vol:meta)? $(, round_trip: $rt:meta)?) => {
        mod $m {
            #[test]
            fn exports_a_valid_record() {
                super::exports($name);
            }
            #[test]
            $(#[$vol])?
            fn measures_its_volume() {
                super::measures($name);
            }
            #[test]
            $(#[$rt])?
            fn round_trips_through_the_record() {
                super::round_trips($name);
            }
        }
    };
}

primitive!(box_, "box");
primitive!(cylinder, "cylinder");
primitive!(sphere, "sphere");
primitive!(cone, "cone");
primitive!(frustum, "frustum");
primitive!(torus, "torus");

#[test]
fn hostile_arrays_are_refused() {
    let c = case("box");
    let good = to_arrays(&c.body).unwrap();
    assert!(from_arrays(&Arrays::default()).is_err());
    for id in good.ints.keys().copied().collect::<Vec<_>>() {
        let mut a = good.clone();
        if let Some(v) = a.ints.get_mut(&id) {
            v.push(7);
        }
        let _ = from_arrays(&a);
        let mut a = good.clone();
        if let Some(v) = a.ints.get_mut(&id).and_then(|v| v.first_mut()) {
            *v = i64::MAX;
        }
        let _ = from_arrays(&a);
    }
    for id in good.reals.keys().copied().collect::<Vec<_>>() {
        let mut a = good.clone();
        if let Some(v) = a.reals.get_mut(&id).and_then(|v| v.first_mut()) {
            *v = f64::NAN;
            assert!(from_arrays(&a).is_err(), "NaN in {id}");
        }
    }
}

/// `GetOrCreateGwNurbPointer` on a parabola: the one with its NURB gives it; one built over an
/// interval too small for two end tangents to cross has none and makes none, an error naming
/// `MakeNurb`.
#[test]
fn a_parabola_gives_its_nurb_or_says_it_cannot() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::parabola::Parabola;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::geom::vector3d::{Point3, Vec3};
    let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    let part = |lo: f64, hi: f64| -> crate::Result<bool> {
        let c = Curve::from(Parabola::new(Point3::new(0.0, 0.0, 0.0), x, y, Extent1d::from_min_max(lo, hi), 1.0, 3));
        let k = solidcore::kernel::Kernel::default();
        Ok(super::convert::bspline_curve_part(&k, &c)?.is_some_and(|b| b.gw_nurb().is_some()))
    };
    assert_eq!(part(-1.0, 1.0), Ok(true));
    let none = part(0.5, 0.5);
    assert!(matches!(&none, Err(e) if e.to_string().contains("MakeNurb")), "{none:?}");
}

/// Each edge's and vertex's tolerance crosses the kernels as it is. One box edge given eight times
/// the box's tolerance, in arrays whose TOLERANCE is the largest (as SMLib's export wrote them),
/// keeps it round after round, and the B-rep and every other edge and vertex keep the box's. Every
/// crossing used to give every entity the largest, so a chain of blends on a mixed route grew the
/// whole body's tolerance fourfold per blend (fillets/2341).
#[test]
fn tolerances_cross_the_arrays_per_entity() {
    use crate::flat::{EDGE_TOLERANCE, TOLERANCE, VERTEX_TOLERANCE};
    let mut a = to_arrays(&case("box").body).unwrap();
    let base = a.reals[&TOLERANCE][0];
    assert!(a.reals[&EDGE_TOLERANCE].iter().chain(&a.reals[&VERTEX_TOLERANCE]).all(|&t| t == base), "{a:?}");
    a.reals.get_mut(&EDGE_TOLERANCE).unwrap()[0] = 8.0 * base;
    a.reals.get_mut(&TOLERANCE).unwrap()[0] = 8.0 * base;
    for round in 0..3 {
        let body = from_arrays(&a).unwrap();
        assert_eq!(body.0.lock().unwrap().tolerance(), base / 2.0, "round {round}");
        a = to_arrays(&body).unwrap();
        assert_eq!(a.reals[&TOLERANCE], [base], "round {round}");
        let edges = &a.reals[&EDGE_TOLERANCE];
        assert_eq!(edges[0], 8.0 * base, "round {round}");
        assert!(edges[1..].iter().chain(&a.reals[&VERTEX_TOLERANCE]).all(|&t| t == base), "round {round}: {a:?}");
    }
}

/// A 20 mm box minus a centred 10 mm box: a sealed void, so its solid region has two shells.
fn sealed_void() -> Body {
    boolean(&make_box([-10.0; 3], [20.0; 3]).unwrap(), &make_box([-5.0; 3], [10.0; 3]).unwrap(), BooleanOp::Subtract).unwrap().unwrap()
}

/// 20³ − 10³.
const SEALED_VOID_VOLUME: f64 = 8000.0 - 1000.0;

/// Each bounded region's shells, as each shell's reach: the largest |coordinate| of its vertices
/// (10 for the 20 mm box, 5 for the 10 mm one).
fn reaches(rec: &b::Brep) -> Vec<Vec<f64>> {
    let reach = |s: u32| {
        let Some(b::Shell::Faces { faces, .. }) = rec.shells.get(s as usize) else { panic!("shell {s}") };
        let mut r = 0.0f64;
        for f in faces {
            for l in &rec.faces[f.face as usize].loops {
                let b::Loop::Edges { edges } = l else { continue };
                for e in edges {
                    for &v in &rec.edges[e.edge as usize].vertices {
                        r = rec.vertices[v as usize].point.iter().fold(r, |r, c| r.max(c.abs()));
                    }
                }
            }
        }
        r
    };
    rec.regions.iter().skip(1).map(|r| r.shells.iter().map(|&s| reach(s)).collect()).collect()
}

/// The sealed void's record: the solid region lists the outer box first, then the void's box;
/// the void region its box alone.
fn outer_first(a: &Arrays, at: &str) {
    let mut got = reaches(&record(a));
    got.sort_by_key(|x| std::cmp::Reverse(x.len()));
    assert_eq!(got, [vec![10.0, 5.0], vec![5.0]], "{at}");
}

/// The arrays with every region's shells listed in reverse: each shell's block (its counts and
/// its face uses) moved, nothing else touched.
fn shells_reversed(a: &Arrays) -> Arrays {
    use crate::flat::{FACEUSE_FACE, FACEUSE_ORIENTATION, REGION_SHELL_COUNT, SHELL_FACEUSE_COUNT, SHELL_POINT_TYPE, SHELL_WIRE_EDGE_COUNT};
    let mut p = a.clone();
    let blocks = [SHELL_FACEUSE_COUNT, SHELL_WIRE_EDGE_COUNT, SHELL_POINT_TYPE, FACEUSE_FACE, FACEUSE_ORIENTATION];
    for id in blocks {
        p.ints.get_mut(&id).unwrap().clear();
    }
    let (mut shell, mut fu) = (0usize, 0usize);
    for &n in &a.ints[&REGION_SHELL_COUNT] {
        let mut region = Vec::new();
        for _ in 0..n {
            let uses = usize::try_from(a.ints[&SHELL_FACEUSE_COUNT][shell]).unwrap();
            region.push((shell, fu..fu + uses));
            shell += 1;
            fu += uses;
        }
        for (s, uses) in region.into_iter().rev() {
            for id in [SHELL_FACEUSE_COUNT, SHELL_WIRE_EDGE_COUNT, SHELL_POINT_TYPE] {
                let v = a.ints[&id][s];
                p.ints.get_mut(&id).unwrap().push(v);
            }
            for id in [FACEUSE_FACE, FACEUSE_ORIENTATION] {
                p.ints.get_mut(&id).unwrap().extend_from_slice(&a.ints[&id][uses.clone()]);
            }
        }
    }
    assert_ne!(p.ints, a.ints, "nothing to reverse");
    p
}

/// solidcore's sealed void exports with its outer shell first, comes back through the arrays
/// with it first, and keeps its volume.
#[test]
fn a_sealed_void_crosses_the_arrays_outer_shell_first() {
    let body = sealed_void();
    let v = volume(&body, 1e-9).unwrap();
    assert!(rel(v, SEALED_VOID_VOLUME) < 1e-9, "{v}");
    let a = to_arrays(&body).unwrap();
    outer_first(&a, "export");
    let back = from_arrays(&import::arrays(&record(&a), true).unwrap()).unwrap();
    outer_first(&to_arrays(&back).unwrap(), "round trip");
    let v = volume(&back, 1e-9).unwrap();
    assert!(rel(v, SEALED_VOID_VOLUME) < 1e-9, "round trip: {v}");
}

/// Arrays listing the solid region's void shell before the box around it import with the box
/// first (SMLib takes a region's first shell as its enclosing one), the volume unchanged.
#[test]
fn shells_listed_inner_first_import_outer_first() {
    let a = shells_reversed(&to_arrays(&sealed_void()).unwrap());
    let back = from_arrays(&a).unwrap();
    outer_first(&to_arrays(&back).unwrap(), "inner first");
    let v = volume(&back, 1e-9).unwrap();
    assert!(rel(v, SEALED_VOID_VOLUME) < 1e-9, "inner first: {v}");
}

/// A half torus of minor radius 0.1 at coordinates of about 200 (a fillet round a hole): its weights,
/// found from the points, differ from the rebuilt ones by rounding of the coordinates' size, not of 1.
#[test]
fn nurbs_weights_far_from_the_origin_compare_within_their_rounding() {
    use solidcore::Vec3 as P;
    let cv = [
        197.06,
        33.35,
        62.217999999999996,
        197.06,
        33.25,
        62.218,
        197.06,
        33.25,
        62.117999999999995,
        191.16000000000003,
        33.35,
        62.218,
        191.16000000000005,
        33.25,
        62.217999999999996,
        191.26,
        33.25,
        62.118,
        191.16000000000003,
        33.35,
        56.318,
        191.16000000000003,
        33.25,
        56.318000000000005,
        191.26000000000002,
        33.25,
        56.318,
        191.16000000000003,
        33.35,
        50.418,
        191.16000000000003,
        33.25,
        50.418,
        191.26,
        33.25,
        50.518,
        197.06,
        33.35,
        50.418,
        197.06,
        33.25,
        50.418,
        197.06,
        33.25,
        50.518,
    ];
    let pts: Vec<_> = cv.chunks(3).map(|c| P::new(c[0], c[1], c[2])).collect();
    let mut w = [
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        0.5000000000000001,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        0.5000000000000001,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
    ];
    let (uk, vk) = ([2.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0], [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    let make = |w: &[f64]| super::convert::bspline_surface_from_arrays(&pts, w, &uk, &vk, 2, 2).unwrap();
    let s = make(&w);

    // weights 4e-12 apart at coordinates of 200 are the same NURBS; 1e-9 apart are not
    w[1] += 4e-12;
    assert!(super::convert::same_nurbs(s.gw_nurb().unwrap(), make(&w).gw_nurb().unwrap(), 0.01));
    w[1] += 1e-9;
    assert!(!super::convert::same_nurbs(s.gw_nurb().unwrap(), make(&w).gw_nurb().unwrap(), 0.01));
}

/// A full canonical torus net (R 10, r 3) as the record some importer may store, and the
/// `BSplineSurface` the reader's own fit sees for it.
fn canonical_torus_record_on(domain: (f64, f64)) -> (b::Surface, solidcore::nurbs::b_spline_surface::BSplineSurface) {
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::vector3d::Point3;
    use solidcore::geom::vector3d::Vec3;
    use solidcore::surface::surface::Surface;
    use solidcore::surface::torus::{Torus, TorusOptions};
    let mut net = None;
    super::run("canonical torus fixture", |k| {
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let domain = Extent2d::from_bounds(0.0, 0.0, domain.0, domain.1);
        let torus =
            Torus::create_canonical(k, &frame, 10.0, 3.0, TorusOptions { swap_uv: false, inside_out: false, circle_nurb: None }, Some(&domain))?;
        let surface = Surface::from(torus);
        net = match super::convert::bspline_surface_part(k, &surface) {
            Ok(Some(s)) => s.gw_nurb().cloned(),
            _ => None,
        };
        Ok(())
    })
    .unwrap();
    let net = net.expect("a canonical torus net");
    let surface = b::Surface::RationalSpline {
        u_knots: net.u_knots().to_vec(),
        v_knots: net.v_knots().to_vec(),
        homogeneous: net.cpts().iter().map(|row| row.iter().map(|p| [p.x, p.y, p.z, p.w]).collect()).collect(),
    };
    let nurbs = read_nurbs(&surface);
    (surface, nurbs)
}

/// The `BSplineSurface` the reader builds from a stored rational spline: the same conversion
/// `record_torus` uses before fitting.
fn read_nurbs(surface: &b::Surface) -> solidcore::nurbs::b_spline_surface::BSplineSurface {
    let b::Surface::RationalSpline { u_knots, v_knots, homogeneous } = surface else { panic!("a rational spline") };
    let (nu, nv) = (homogeneous.len(), homogeneous[0].len());
    let (ud, vd) = (u_knots.len() - nu - 1, v_knots.len() - nv - 1);
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for row in homogeneous {
        for h in row {
            points.push(solidcore::geom::vector3d::Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
            weights.push(h[3]);
        }
    }
    super::convert::bspline_surface_from_arrays(&points, &weights, u_knots, v_knots, ud, vd).unwrap()
}

/// Whether SMLib's initial sampled-isocurve fit still calls the net a torus.
fn fits(nurbs: &solidcore::nurbs::b_spline_surface::BSplineSurface) -> bool {
    use solidcore::surface::torus::Torus;
    let mut found = false;
    super::run("torus fit diagnostic", |k| {
        found = Torus::is_nurb_surface_torus(k, nurbs, 1.0)?.is_some();
        Ok(())
    })
    .unwrap();
    found
}

#[test]
fn a_stored_canonical_torus_net_is_accepted() {
    let (surface, nurbs) = canonical_torus_record_on((360.0, 360.0));
    assert!(fits(&nurbs), "the fixture is a torus to the initial fit");
    let found = crate::record_torus(&surface, 2e-5).unwrap().expect("canonical net matches");
    assert!((found.major_radius - 10.0).abs() < 1e-9 && (found.minor_radius - 3.0).abs() < 1e-9);
}

#[test]
fn a_control_point_pair_at_one_body_tolerance() {
    // One fixture and one body tolerance. The sampled fit is far tighter than the body
    // tolerance at these coordinates, so a perturbation that still fits (1e-9) is accepted,
    // and one just past the body tolerance (2.1e-5) is refused by the fit. The test that a
    // control point the fit accepts is still refused by the comparison covers the verifier
    // alone; the outer-knot test covers the check made before construction.
    let tolerance = 2e-5;
    let (mut inside, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { homogeneous, .. } = &mut inside else { panic!("the fixture is a rational spline") };
    homogeneous[2][2][0] += 1e-9;
    assert!(fits(&read_nurbs(&inside)), "inside perturbation keeps the fit");
    assert!(crate::record_torus(&inside, tolerance).unwrap().is_some(), "inside the body's tolerance");
    let (mut outside, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { homogeneous, .. } = &mut outside else { panic!("the fixture is a rational spline") };
    homogeneous[2][2][0] += 2.1e-5;
    assert!(!fits(&read_nurbs(&outside)), "outside is refused at the sampled-fit stage");
    assert_eq!(crate::record_torus(&outside, tolerance).unwrap(), None, "outside the body's tolerance");
}

#[test]
fn a_control_point_between_fit_and_verifier_tolerances_is_refused_by_the_verifier() {
    // v2's direct CV-comparison case: 2e-9 mm is above the fixture body tolerance 1e-9 but still
    // inside the sampled fit's position tolerance, so the fit accepts and the verifier refuses.
    let (mut surface, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { homogeneous, .. } = &mut surface else { panic!("the fixture is a rational spline") };
    homogeneous[2][2][0] += 2e-9;
    let fitted = read_nurbs(&surface);
    assert!(fits(&fitted), "the perturbed net still passes the initial torus fit");
    assert_eq!(crate::record_torus(&surface, 1e-9).unwrap(), None, "the verifier refuses it");
}

#[test]
fn a_one_ulp_homogeneous_difference_is_inside_the_reader_rule() {
    // A one-ULP change in a homogeneous coordinate is not constructible as a refusal: after
    // SameNurbs' existing divide-by-weight it is about 1e-15 in Cartesian coordinates, and the
    // weight is unchanged, both far inside the body tolerance (2e-5) and the relative weight/
    // knot thresholds. The raw comparand preserves the stored value exactly; the rule accepts it.
    let (mut surface, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { homogeneous, .. } = &mut surface else { panic!("the fixture is a rational spline") };
    let h = &mut homogeneous[2][2];
    h[0] = f64::from_bits(h[0].to_bits() + 1);
    assert!(fits(&read_nurbs(&surface)));
    assert!(crate::record_torus(&surface, 2e-5).unwrap().is_some(), "one ULP is inside the rule");
}

#[test]
fn an_altered_interior_knot_is_refused_by_the_raw_comparand() {
    // One copy of the 1/4 interior knot is moved by 1.5e-12: below fixup's 2e-12 scaled zero,
    // so the fit's spline merges it back (the sampled fit accepts), while the raw stored knot
    // differs from the regenerated canonical net by more than SameNurbs' relative 1e-12.
    let (mut surface, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { u_knots, .. } = &mut surface else { panic!("the fixture is a rational spline") };
    u_knots[4] += 1.5e-12;
    let stored = u_knots.clone();
    let fitted = read_nurbs(&surface);
    let fitted_nurbs = fitted.gw_nurb().expect("the fit spline has a NURB");
    assert_ne!(fitted_nurbs.u_knots(), stored.as_slice(), "fixup changed the interior knots");
    assert!(fits(&fitted), "the sampled fit accepts the tiny change");
    assert_eq!(crate::record_torus(&surface, 2e-5).unwrap(), None, "raw stored knots do not match");
}

#[test]
fn an_unclamped_outer_knot_is_refused_before_construction() {
    // `[-1, 0, 0, ...]` is not a clamped quadratic start. The array conversion would clamp it
    // (same control points) and the sampled fit would still accept; `record_torus` must refuse
    // it without reaching construction.
    let (mut surface, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { u_knots, .. } = &mut surface else { panic!("the fixture is a rational spline") };
    u_knots[0] = -1.0;
    assert!(fits(&read_nurbs(&surface)), "the clamped-away net still passes the sampled fit");
    super::convert::CONSTRUCTIONS.with(|n| n.set(0));
    assert_eq!(crate::record_torus(&surface, 2e-5).unwrap(), None);
    assert_eq!(super::convert::CONSTRUCTIONS.with(std::cell::Cell::get), 0, "refused before construction");
}

#[test]
fn wrong_weights_are_refused() {
    let (mut surface, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { homogeneous, .. } = &mut surface else { panic!("the fixture is a rational spline") };
    homogeneous[2][2][3] += 1e-10;
    let nurbs = read_nurbs(&surface);
    assert!(fits(&nurbs), "a tiny weight change keeps the sampled fit");
    assert_eq!(crate::record_torus(&surface, 2e-5).unwrap(), None);
}

#[test]
fn a_wrong_knot_is_refused() {
    let (mut surface, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { u_knots, .. } = &mut surface else { panic!("the fixture is a rational spline") };
    u_knots[3] += 1e-11;
    let nurbs = read_nurbs(&surface);
    assert!(fits(&nurbs), "a tiny knot change keeps the sampled fit");
    assert_eq!(crate::record_torus(&surface, 2e-5).unwrap(), None);
}

#[test]
fn oversized_or_non_quadratic_nets_are_refused_before_recognition() {
    let (surface, _) = canonical_torus_record_on((360.0, 360.0));
    let b::Surface::RationalSpline { u_knots, v_knots, homogeneous } = surface else { panic!("the fixture is a rational spline") };
    let n = homogeneous.len();
    let row = homogeneous[0].clone();
    let clamped = |count: usize| {
        let mut k = vec![0.0, 0.0, 0.0];
        k.extend((1..=count - 3).map(|i| i as f64 / (count - 2) as f64));
        k.extend([1.0, 1.0, 1.0]);
        k
    };
    let grid =
        |nu: usize, nv: usize| b::Surface::RationalSpline { u_knots: clamped(nu), v_knots: clamped(nv), homogeneous: vec![vec![row[0]; nv]; nu] };
    // 17 x 241 = 4097: one past the cap, with valid clamped degree-2 knots in both axes.
    let big = grid(17, 241);
    super::convert::CONSTRUCTIONS.with(|n| n.set(0));
    assert_eq!(crate::record_torus(&big, 2e-5).unwrap(), None);
    assert_eq!(super::convert::CONSTRUCTIONS.with(std::cell::Cell::get), 0, "oversized net refused before construction");
    // 16 x 256 = 4096: allowed past the cap, then refused later as not a torus (it reaches
    // construction, pinning the boundary on the other side).
    let edge = grid(16, 256);
    super::convert::CONSTRUCTIONS.with(|n| n.set(0));
    assert_eq!(crate::record_torus(&edge, 2e-5).unwrap(), None, "not a torus");
    assert_eq!(super::convert::CONSTRUCTIONS.with(std::cell::Cell::get), 1, "4096 CVs pass the cap");
    // Degree 3 in u: the same counts with one more knot in each span make a cubic net.
    let mut cubic_knots: Vec<f64> = u_knots.iter().copied().collect();
    cubic_knots.insert(1, 0.0);
    let cubic = b::Surface::RationalSpline { u_knots: cubic_knots, v_knots, homogeneous: vec![homogeneous[0].clone(); n] };
    assert_eq!(crate::record_torus(&cubic, 2e-5).unwrap(), None);
}

#[test]
fn a_geometrically_equal_but_incompatible_parameterisation_is_refused() {
    // A 90° minor arc has one v span (3 control points). Splitting it at its midpoint with
    // rational de Casteljau gives the same geometry with two spans (5 control points): the
    // sampled fit still sees the same torus, but the canonical net cannot be parameter-compatible.
    let (surface, _) = canonical_torus_record_on((360.0, 90.0));
    let b::Surface::RationalSpline { u_knots, v_knots, homogeneous } = surface else { panic!("the fixture is a rational spline") };
    assert_eq!(v_knots.len(), 6);
    let mut split = Vec::with_capacity(homogeneous.len());
    for row in &homogeneous {
        let (p0, p1, p2) = (row[0], row[1], row[2]);
        let add = |a: [f64; 4], b: [f64; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
        let half = |a: [f64; 4], b: [f64; 4]| {
            let s = add(a, b);
            [s[0] / 2.0, s[1] / 2.0, s[2] / 2.0, s[3] / 2.0]
        };
        let mid = half(half(p0, p1), half(p1, p2));
        split.push(vec![p0, half(p0, p1), mid, half(p1, p2), p2]);
    }
    let split = b::Surface::RationalSpline { u_knots, v_knots: vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0], homogeneous: split };
    let nurbs = read_nurbs(&split);
    assert!(fits(&nurbs), "the split net is the same torus geometry");
    assert_eq!(crate::record_torus(&split, 2e-5).unwrap(), None);
}
