//! STEP files written by other CAD systems: Y up (`up`) and the names of the bodies (`names`)
//! on `file.insert_step` and `doc.open`, and what the reply says of the parts that did not come
//! in whole (`warnings`, `issues`, `counts`).

use serde_json::{Value, json};
use solidcore_record::Vec3;
use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

use super::run;
use crate::*;

/// A frame as a Y-up file has it, in a STEP file in a fresh temp directory: a plate 40 wide,
/// 4 high (Y) and 20 deep, with two posts 4 wide and 30 high standing on it. The solids are
/// named after the last feature that made them (`Cut-Extrude3`), and the posts are two
/// occurrences of one part. As written the frame spans x 0..40, y 0..34, z 0..20.
fn frame_file(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-options-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 4.0, 20.0)).unwrap();
    let post = box_solid(Vec3::ZERO, Vec3::new(4.0, 30.0, 4.0)).unwrap();
    let at = |x: f64, y: f64, z: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]];
    let part = |name: &str, label: &str, body| ExportProduct {
        name: name.into(),
        bodies: vec![ExportBody { name: label.into(), body, color: None }],
        children: Vec::new(),
    };
    let products = vec![
        ExportProduct {
            name: "Frame".into(),
            bodies: Vec::new(),
            children: vec![
                (1, at(0.0, 0.0, 0.0), "Plate-1".into()),
                (2, at(10.0, 4.0, 8.0), "Post-1".into()),
                (2, at(26.0, 4.0, 8.0), "Post-2".into()),
            ],
        },
        part("Plate", "Cut-Extrude3", &plate),
        part("Post", "Boss-Extrude1", &post),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("frame.step");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().to_string()
}

/// The lowest and highest corner of everything the design shows.
fn extent(s: &Session) -> ([f64; 3], [f64; 3]) {
    let b = crate::view::bounds(s).unwrap();
    ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z])
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6)
}

fn body_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

fn kinds(s: &Session) -> Vec<&'static str> {
    s.doc.features.iter().map(|f| f.kind.type_name()).collect()
}

fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

#[test]
fn imported_joints_do_not_reuse_deleted_ids() {
    let path = frame_file("joint-ids");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let first: Vec<_> = s.doc.assembly.joints.iter().map(|j| j.id).collect();
    assert!(!first.is_empty());
    for id in &first {
        run(&mut s, "joint.delete", json!({"joint": id}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "file.insert_step", json!({"path": path}));
    assert!(!s.doc.assembly.joints.is_empty());
    for joint in &s.doc.assembly.joints {
        assert!(!first.contains(&joint.id), "import reused deleted joint {}", joint.id);
        assert!(joint.id < s.doc.next_id, "import did not reserve joint {}", joint.id);
    }
}

/// `up: "y"` turns the file's bodies a quarter turn about X, Y becoming Z: the frame's height
/// lies along Z, and what was its depth now runs towards -Y.
#[test]
fn a_y_up_step_file_comes_in_standing_up() {
    let path = frame_file("up");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let (lo, hi) = extent(&s);
    assert!(near(lo, [0.0, 0.0, 0.0]) && near(hi, [40.0, 34.0, 20.0]), "as written: {lo:?} {hi:?}");
    assert_eq!(kinds(&s), ["BaseFeature"]);

    // An explicit z keeps the file's axes, in any case.
    for up in ["z", "Z"] {
        let mut d = Session::default();
        let r = run(&mut d, "file.insert_step", json!({"path": path, "up": up}));
        assert_eq!(kinds(&d), ["BaseFeature"], "{r}");
        assert!(r.get("stand_up").is_none(), "{r}");
        assert!(near(extent(&d).1, [40.0, 34.0, 20.0]));
    }

    // y: (x, y, z) goes to (x, -z, y), so the frame, 34 high in Y, stands 34 high in Z.
    let mut d = Session::default();
    let undo = d.undo.len();
    let r = run(&mut d, "file.insert_step", json!({"path": path, "up": "y"}));
    let (lo, hi) = extent(&d);
    assert!(near(lo, [0.0, -20.0, 0.0]) && near(hi, [40.0, 0.0, 34.0]), "stood up: {lo:?} {hi:?}");
    // The import's component is turned (#1386), so an assembly's instances turn with it.
    assert_eq!(kinds(&d), ["BaseFeature"]);
    assert_eq!(r["stand_up"], r["occurrence"], "{r}");
    assert_eq!(r["created_bodies"].as_array().unwrap().len(), 2, "the plate, and the post placed twice: {r}");
    assert!((total_volume(&mut d) - (40.0 * 4.0 * 20.0 + 2.0 * 4.0 * 30.0 * 4.0)).abs() < 1e-6);
    // The Import and the turn are one undo step.
    assert_eq!(d.undo.len(), undo + 1);
    run(&mut d, "edit.undo", json!({}));
    assert!(d.doc.features.is_empty());

    // Only the file's bodies turn, not the ones already in the design.
    let mut d = Session::default();
    run(&mut d, "solid.box", json!({"length": 5, "width": 6, "height": 7, "corner": [100, 100, 100]}));
    run(&mut d, "file.insert_step", json!({"path": path, "up": "Y"}));
    let (lo, hi) = extent(&d);
    assert!(near(lo, [0.0, -20.0, 0.0]) && near(hi, [105.0, 106.0, 107.0]), "{lo:?} {hi:?}");

    // The turn is the component's placement: the saved design has it.
    let design = std::path::Path::new(&path).with_file_name("frame.solidcraft");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "file.insert_step", json!({"path": path, "up": "y"}));
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design.to_string_lossy()}));
    assert!(near(extent(&again).1, [40.0, 0.0, 34.0]));
}

/// `doc.open` takes the same options and starts a new design that has the turn in it.
#[test]
fn opening_a_y_up_step_file_can_stand_it_up() {
    let path = frame_file("open");
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path, "up": "y"}));
    assert_eq!(r["features"], 1, "{r}");
    assert!(near(extent(&s).1, [40.0, 0.0, 34.0]));
    assert!(s.undo.is_empty(), "a freshly opened design has no history");
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(kinds(&s), ["BaseFeature"]);

    // The options belong to STEP files: a design file does not take them.
    let design = std::path::Path::new(&path).with_file_name("kept.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let before = s.doc.clone();
    for p in [json!({"up": "y"}), json!({"names": "product"})] {
        let mut params = p.clone();
        params["path"] = json!(design.to_string_lossy());
        assert!(s.execute("doc.open", &params).is_err(), "{params}");
    }
    assert!(std::sync::Arc::ptr_eq(&s.doc, &before));
}

/// A value that is not one of the choices is refused, and the design stays as it was.
#[test]
fn wrong_up_and_names_are_refused() {
    let path = frame_file("refused");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    let before = s.doc.clone();
    for p in [
        json!({"up": "x"}),
        json!({"up": "-y"}),
        json!({"up": 5}),
        json!({"up": ["y"]}),
        json!({"names": "label"}),
        json!({"names": 7}),
        json!({"up": "y", "names": "nope"}),
    ] {
        let mut params = p.clone();
        params["path"] = json!(path);
        for command in ["file.insert_step", "doc.open"] {
            let e = s.execute(command, &params).unwrap_err().to_string();
            assert!(e.contains("`up`") || e.contains("`names`"), "{command} {params}: {e}");
            assert!(std::sync::Arc::ptr_eq(&s.doc, &before), "{command} {params} changed the design");
        }
    }
    // Null means not given.
    run(&mut s, "file.insert_step", json!({"path": path, "up": null, "names": null}));
    assert_eq!(kinds(&s), ["BoxFeature", "BaseFeature"]);
}

/// Explicit naming choices select the solid, part or occurrence; automatic naming keeps
/// meaningful solid names.
#[test]
fn the_bodies_are_named_after_the_solid_the_product_or_the_instance() {
    let path = frame_file("names");
    let named = |params: Value| {
        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", params);
        assert_eq!(r["bodies"], json!(body_names(&s)), "{r}");
        assert_eq!(r["name"], "Frame", "the timeline entry is the root product's");
        body_names(&s)
    };
    // The post is placed twice: one component, two occurrences, its body built once (#1386).
    let solids = ["Cut-Extrude3", "Boss-Extrude1"];
    assert_eq!(named(json!({"path": path})), solids);
    assert_eq!(named(json!({"path": path, "names": "auto"})), solids);
    assert_eq!(named(json!({"path": path, "names": "solid"})), solids);
    assert_eq!(named(json!({"path": path, "names": "product"})), ["Plate", "Post"]);
    assert_eq!(named(json!({"path": path, "names": "Instance"})), ["Plate-1", "Post-1"]);

    // The names are stored with the import: a saved design keeps them, and `up` does not change them.
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path, "names": "instance", "up": "y"}));
    assert_eq!(body_names(&s), ["Plate-1", "Post-1"]);
    let design = std::path::Path::new(&path).with_file_name("frame-named.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design.to_string_lossy()}));
    assert_eq!(body_names(&again), ["Plate-1", "Post-1"]);
    // A feature finds them by those names.
    run(&mut again, "solid.move", json!({"bodies": ["Post-1"], "translate": [0, 0, 5]}));
    assert_eq!(body_names(&again), ["Plate-1", "Post-1"]);
}

/// `matrix` places the inserted file's component, after `up`, in the same command (one undo
/// step); a matrix that is not rigid is refused before anything is added.
#[test]
fn a_step_file_can_be_inserted_at_a_matrix() {
    let path = frame_file("matrix");
    let quarter = json!([0, -1, 0, 100, 1, 0, 0, 0, 0, 0, 1, 0]);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "matrix": quarter}));
    // (x, y, z) goes to (100 - y, x, z): the frame (0..40, 0..34, 0..20) spans x 66..100, y 0..40.
    let (lo, hi) = extent(&s);
    assert!(near(lo, [66.0, 0.0, 0.0]) && near(hi, [100.0, 40.0, 20.0]), "{lo:?} {hi:?} {r}");
    assert_eq!(r["transform"][3][0], json!(100.0), "{r}");
    assert_eq!(s.undo.len(), 1);

    // Stood up first ((0..40, -20..0, 0..34)), then turned and moved.
    let mut d = Session::default();
    run(&mut d, "file.insert_step", json!({"path": path, "up": "y", "matrix": quarter}));
    let (lo, hi) = extent(&d);
    assert!(near(lo, [100.0, 0.0, 0.0]) && near(hi, [120.0, 40.0, 34.0]), "{lo:?} {hi:?}");

    let mut d = Session::default();
    let e = d.execute("file.insert_step", &json!({"path": path, "matrix": [2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0]})).unwrap_err().to_string();
    assert!(e.contains("not rigid"), "{e}");
    assert!(d.doc.features.is_empty() && d.doc.occurrences.is_empty());
}

/// Generated body labels become part names, and the saved assembly retains its components
/// and repeated placements without needing the source file.
#[test]
fn automatic_part_names_and_assembly_survive_reopening() {
    let path = frame_file("automatic");
    let text = std::fs::read_to_string(&path).unwrap().replace("'Cut-Extrude3'", "'Body1'").replace("'Boss-Extrude1'", "'Body 2 (3)'");
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(body_names(&s), ["Plate", "Post"]);
    let top = r["component"].as_u64().unwrap();
    let parts: Vec<_> = s.doc.components.iter().filter(|c| c.parent == top).collect();
    assert_eq!(parts.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Plate", "Post"]);
    assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == parts[1].id && o.parent == top).count(), 2);
    let design = std::path::Path::new(&path).with_file_name("automatic.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    std::fs::remove_file(&path).unwrap();
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design.to_string_lossy()}));
    assert_eq!(body_names(&again), ["Plate", "Post"]);
    assert_eq!(again.doc.components, s.doc.components);
    assert_eq!(again.doc.occurrences, s.doc.occurrences);
    assert!(near(extent(&again).0, [0.0, 0.0, 0.0]) && near(extent(&again).1, [40.0, 34.0, 20.0]));
    assert!((total_volume(&mut again) - (40.0 * 4.0 * 20.0 + 2.0 * 4.0 * 30.0 * 4.0)).abs() < 1e-6);
}

#[test]
fn step_replies_include_originating_system() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-system-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("box.step");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5}))?;
    source.execute("file.export", &json!({"path": path.to_string_lossy()}))?;
    let text = std::fs::read_to_string(&path)?;
    assert!(text.contains("'SolidCraft','SolidCraft'"));
    for system in ["SolidCraft", "Example CAD"] {
        std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", &format!("'SolidCraft','{system}'")))?;
        for command in ["file.insert_step", "doc.open"] {
            let reply = Session::default().execute(command, &json!({"path": path.to_string_lossy()}))?;
            assert_eq!(reply.get("system").and_then(Value::as_str), Some(system), "{command}: {reply}");
        }
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// A header naming SolidWorks says the file has Y up; SolidCraft's own says Z; anything else
/// says nothing (synthetic headers only).
#[test]
fn step_replies_name_a_y_up_exporter() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-exporter-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("box.step");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5}))?;
    source.execute("file.export", &json!({"path": path.to_string_lossy()}))?;
    let text = std::fs::read_to_string(&path)?;
    let header = "'SolidCraft','SolidCraft'";
    assert!(text.contains(header));
    for (preprocessor, system, want) in [
        ("SolidCraft", "SolidCraft", Some(("z", "SolidCraft"))),
        ("SolidWorks 2021", "SolidWorks 2021", Some(("y", "SolidWorks"))),
        ("Example CAD", "SOLIDWORKS 2019", Some(("y", "SolidWorks"))),
        ("Example CAD", "Example CAD", None),
    ] {
        std::fs::write(&path, text.replace(header, &format!("'{preprocessor}','{system}'")))?;
        for command in ["file.insert_step", "doc.open"] {
            let reply = Session::default().execute(command, &json!({"path": path.to_string_lossy()}))?;
            let got = reply.get("exporter_up").and_then(Value::as_str).zip(reply.get("exporter").and_then(Value::as_str));
            assert_eq!(got, want, "{command} {system}: {reply}");
        }
    }
    // The program may be named only in FILE_DESCRIPTION.
    std::fs::write(
        &path,
        text.replace("FILE_DESCRIPTION((", "FILE_DESCRIPTION(('SolidWorks export',").replace(header, "'Example CAD','Example CAD'"),
    )?;
    let reply = Session::default().execute("file.insert_step", &json!({"path": path.to_string_lossy()}))?;
    assert_eq!(reply.get("exporter_up").and_then(Value::as_str), Some("y"), "{reply}");
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// A TEST-ONLY STEP file written entity by entity, in millimetres, every number exact: products
/// with their solids, and the placements of products in one another.
#[derive(Default)]
pub(super) struct StepWriter {
    entities: Vec<String>,
}

/// How a product is placed in its parent.
#[derive(Clone, Copy)]
pub(super) enum Place {
    /// An AXIS2_PLACEMENT_3D: its origin, z axis and x axis.
    Frame([f64; 3], [f64; 3], [f64; 3]),
    /// A CARTESIAN_TRANSFORMATION_OPERATOR_3D: the images of x, y and z, the origin and the scale.
    Operator([f64; 3], [f64; 3], [f64; 3], [f64; 3], f64),
}

impl Place {
    /// Moved to `origin`, its axes kept.
    pub(super) fn at(origin: [f64; 3]) -> Place {
        Place::Frame(origin, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
    }
}

impl StepWriter {
    /// Add an entity; returns its id.
    fn add(&mut self, entity: impl AsRef<str>) -> u64 {
        self.entities.push(entity.as_ref().to_string());
        self.entities.len() as u64
    }

    fn point(&mut self, p: [f64; 3]) -> u64 {
        self.add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2]))
    }

    fn direction(&mut self, d: [f64; 3]) -> u64 {
        self.add(format!("DIRECTION('',({:?},{:?},{:?}))", d[0], d[1], d[2]))
    }

    /// A box from the origin to `size`, its edges on lines of unit speed: its CLOSED_SHELL.
    /// `odd_top`: its top face lies on a CURVE_BOUNDED_SURFACE, which the reader does not read,
    /// so the box comes in as surfaces with that face left out.
    pub(super) fn box_shell(&mut self, size: [f64; 3], odd_top: bool) -> u64 {
        let [a, b, c] = size;
        let corners = [[0.0, 0.0, 0.0], [a, 0.0, 0.0], [a, b, 0.0], [0.0, b, 0.0], [0.0, 0.0, c], [a, 0.0, c], [a, b, c], [0.0, b, c]];
        let points: Vec<u64> = corners.iter().map(|p| self.point(*p)).collect();
        let vertices: Vec<u64> = points.iter().map(|p| self.add(format!("VERTEX_POINT('',#{p})"))).collect();
        let ends = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)];
        let mut edges = Vec::new();
        for (p, q) in ends {
            let d: [f64; 3] = std::array::from_fn(|i| corners[q][i] - corners[p][i]);
            let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let dir = self.direction(d.map(|x| x / length));
            let vector = self.add(format!("VECTOR('',#{dir},1.0)"));
            let line = self.add(format!("LINE('',#{},#{vector})", points[p]));
            edges.push(self.add(format!("EDGE_CURVE('',#{},#{},#{line},.T.)", vertices[p], vertices[q])));
        }
        // Each face's loop, counter-clockwise seen from outside: (edge, along it?), and its plane.
        let faces: [(&[(usize, bool)], [f64; 3], [f64; 3]); 6] = [
            (&[(3, false), (2, false), (1, false), (0, false)], [0.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            (&[(4, true), (5, true), (6, true), (7, true)], [0.0, 0.0, c], [0.0, 0.0, 1.0]),
            (&[(0, true), (9, true), (4, false), (8, false)], [0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
            (&[(1, true), (10, true), (5, false), (9, false)], [a, 0.0, 0.0], [1.0, 0.0, 0.0]),
            (&[(2, true), (11, true), (6, false), (10, false)], [a, b, 0.0], [0.0, 1.0, 0.0]),
            (&[(3, true), (8, true), (7, false), (11, false)], [0.0, b, 0.0], [-1.0, 0.0, 0.0]),
        ];
        let mut ids = Vec::new();
        for (f, (uses, origin, normal)) in faces.iter().enumerate() {
            let uses: Vec<String> = uses
                .iter()
                .map(|(e, along)| format!("#{}", self.add(format!("ORIENTED_EDGE('',*,*,#{},{})", edges[*e], if *along { ".T." } else { ".F." }))))
                .collect();
            let lp = self.add(format!("EDGE_LOOP('',({}))", uses.join(",")));
            let bound = self.add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
            let (o, n) = (self.point(*origin), self.direction(*normal));
            let frame = self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{n},$)"));
            let mut surface = self.add(format!("PLANE('',#{frame})"));
            if odd_top && f == 1 {
                surface = self.add(format!("CURVE_BOUNDED_SURFACE('',#{surface},(),.F.)"));
            }
            ids.push(format!("#{}", self.add(format!("ADVANCED_FACE('',(#{bound}),#{surface},.T.)"))));
        }
        self.add(format!("CLOSED_SHELL('',({}))", ids.join(",")))
    }

    /// A ball of radius 5 about the origin bounded by one meridian edge used both ways, its
    /// north pole vertex `lift` mm above the pole: lifted 2 mm, that vertex lies 2 mm off its
    /// edge's curve and the reader refuses the solid. Its CLOSED_SHELL.
    pub(super) fn ball_shell(&mut self, lift: f64) -> u64 {
        let centre = self.point([0.0; 3]);
        let (z, x, y) = (self.direction([0.0, 0.0, 1.0]), self.direction([1.0, 0.0, 0.0]), self.direction([0.0, 1.0, 0.0]));
        let frame = self.add(format!("AXIS2_PLACEMENT_3D('',#{centre},#{z},#{x})"));
        let sphere = self.add(format!("SPHERICAL_SURFACE('',#{frame},5.0)"));
        let north = self.point([0.0, 0.0, 5.0 + lift]);
        let north = self.add(format!("VERTEX_POINT('',#{north})"));
        let south = self.point([0.0, 0.0, -5.0]);
        let south = self.add(format!("VERTEX_POINT('',#{south})"));
        let meridian = self.add(format!("AXIS2_PLACEMENT_3D('',#{centre},#{y},#{x})"));
        let circle = self.add(format!("CIRCLE('',#{meridian},5.0)"));
        let edge = self.add(format!("EDGE_CURVE('',#{north},#{south},#{circle},.T.)"));
        let down = self.add(format!("ORIENTED_EDGE('',*,*,#{edge},.T.)"));
        let up = self.add(format!("ORIENTED_EDGE('',*,*,#{edge},.F.)"));
        let lp = self.add(format!("EDGE_LOOP('',(#{down},#{up}))"));
        let bound = self.add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
        let face = self.add(format!("ADVANCED_FACE('',(#{bound}),#{sphere},.T.)"));
        self.add(format!("CLOSED_SHELL('',(#{face}))"))
    }

    /// The STEP text of an assembly of `products`, each `(name, the shell of its solid 'Body1')`
    /// (product 0 the root), placed by `places`, each `(parent, child, how)`: an occurrence named
    /// `<child>:<n>`. Returns the text and each product's solid.
    pub(super) fn assembly(mut self, products: &[(&str, Option<u64>)], places: &[(usize, usize, Place)]) -> (String, Vec<Option<u64>>) {
        let mm = self.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        let rad = self.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
        let tolerance = self.add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#{mm},'','')"));
        let context = self.add(format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{tolerance}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{rad}))REPRESENTATION_CONTEXT('',''))"
        ));
        let app = self.add("APPLICATION_CONTEXT('')");
        let pdc = self.add(format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));
        let pc = self.add(format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
        // Each product's definition, its representation (written once its items are known), the
        // frame its children's placements map from, and its items.
        let mut defs: Vec<(u64, u64, u64, Vec<u64>)> = Vec::new();
        let mut solids = Vec::new();
        for (name, shell) in products {
            let product = self.add(format!("PRODUCT('{name}','{name}','',(#{pc}))"));
            let pdf = self.add(format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
            let pd = self.add(format!("PRODUCT_DEFINITION('design','',#{pdf},#{pdc})"));
            let pds = self.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
            let rep = self.add("");
            self.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{rep})"));
            let origin = self.point([0.0; 3]);
            let frame = self.add(format!("AXIS2_PLACEMENT_3D('',#{origin},$,$)"));
            let solid = shell.map(|s| self.add(format!("MANIFOLD_SOLID_BREP('Body1',#{s})")));
            solids.push(solid);
            defs.push((pd, rep, frame, std::iter::once(frame).chain(solid).collect()));
        }
        let mut count = vec![0usize; products.len()];
        for (n, &(parent, child, place)) in places.iter().enumerate() {
            count[child] += 1;
            let op = match place {
                Place::Frame(o, z, x) => {
                    let (o, z, x) = (self.point(o), self.direction(z), self.direction(x));
                    let item = self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"));
                    defs[parent].3.push(item);
                    self.add(format!("ITEM_DEFINED_TRANSFORMATION('','',#{},#{item})", defs[child].2))
                }
                Place::Operator(x, y, z, o, scale) => {
                    let (x, y, z, o) = (self.direction(x), self.direction(y), self.direction(z), self.point(o));
                    self.add(format!("CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',#{x},#{y},#{o},{scale:?},#{z})"))
                }
            };
            let instance = format!("{}:{}", products[child].0, count[child]);
            let nauo = self.add(format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{n}','{instance}','',#{},#{},$)", defs[parent].0, defs[child].0));
            let pds = self.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{nauo})"));
            let relation = self.add(format!(
                "(REPRESENTATION_RELATIONSHIP('','',#{},#{})REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{op})SHAPE_REPRESENTATION_RELATIONSHIP())",
                defs[child].1,
                defs[parent].1
            ));
            self.add(format!("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{relation},#{pds})"));
        }
        for (_, rep, _, items) in &defs {
            let items: Vec<String> = items.iter().map(|i| format!("#{i}")).collect();
            self.entities[*rep as usize - 1] = format!("SHAPE_REPRESENTATION('',({}),#{context})", items.join(","));
        }
        let data: String = self.entities.iter().enumerate().map(|(i, e)| format!("#{}={e};\n", i + 1)).collect();
        let text = format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n"
        );
        (text, solids)
    }
}

/// `text` written as `<name>.step` in a fresh temp directory for `tag`: its path.
pub(super) fn write_step(tag: &str, name: &str, text: &str) -> String {
    let dir = std::env::temp_dir().join(format!("intcad-step-reply-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.step"));
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().to_string()
}

/// 'Asm' holding GoodPart (a 10 × 20 × 30 box) and the parts `bad`, each `(name, instances)`,
/// placed 20 mm apart along X: a bad part's solid is the ball of [`StepWriter::ball_shell`] with
/// its pole vertex lifted 2 mm, which the reader refuses (the bad parts share that ball, so they
/// are refused for the same reason). Every solid is named 'Body1'. The file's path, and each
/// product's solid (Asm's none, then GoodPart's and the bad parts').
fn body1_parts(tag: &str, bad: &[(&str, usize)]) -> (String, Vec<Option<u64>>) {
    let mut w = StepWriter::default();
    let (good, ball) = (w.box_shell([10.0, 20.0, 30.0], false), w.ball_shell(2.0));
    let mut products = vec![("Asm", None), ("GoodPart", Some(good))];
    let mut places = vec![(0, 1, Place::at([0.0; 3]))];
    for &(name, instances) in bad {
        products.push((name, Some(ball)));
        for _ in 0..instances {
            places.push((0, products.len() - 1, Place::at([20.0 * places.len() as f64, 0.0, 0.0])));
        }
    }
    let (text, solids) = w.assembly(&products, &places);
    (write_step(tag, "parts", &text), solids)
}

/// The reply's warnings.
fn warnings(r: &Value) -> Vec<String> {
    r["warnings"].as_array().unwrap_or_else(|| panic!("no warnings: {r}")).iter().filter_map(|w| w.as_str().map(str::to_string)).collect()
}

/// The reply's warnings that say a part did not come in.
fn not_imported(r: &Value) -> Vec<String> {
    warnings(r).into_iter().filter(|w| w.contains("not imported")).collect()
}

/// `file.insert_step` names a solid it could not bring in by its part, with the solid's own name
/// and its STEP id: every part's solid here is 'Body1', which alone does not say which part is
/// missing.
#[test]
fn insert_step_names_a_refused_solid_by_its_part() {
    let (path, solids) = body1_parts("named", &[("BadPart", 1)]);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(body_names(&s), ["GoodPart"], "{r}");
    let refused = not_imported(&r);
    assert_eq!(refused.len(), 1, "{r}");
    let named = format!("part 'BadPart' (solid 'Body1', #{})", solids[2].unwrap());
    assert!(refused[0].contains(&named), "{named} in {r}");
}

/// Two parts refused for the same reason, both solids 'Body1', are two warnings, one per part,
/// not one line "(×2)" naming the first; one part placed twice is still one warning, "(×2)".
#[test]
fn insert_step_keeps_the_warnings_of_different_parts_apart() {
    let (path, solids) = body1_parts("apart", &[("BadPart", 1), ("BadPart2", 1)]);
    let r = run(&mut Session::default(), "file.insert_step", json!({"path": path}));
    let refused = not_imported(&r);
    assert_eq!(refused.len(), 2, "{r}");
    for (part, solid) in [("BadPart", solids[2]), ("BadPart2", solids[3])] {
        let named = format!("part '{part}' (solid 'Body1', #{})", solid.unwrap());
        assert!(refused.iter().any(|w| w.contains(&named)), "{named} in {r}");
    }
    assert!(!warnings(&r).iter().any(|w| w.contains("(×")), "{r}");

    let (path, _) = body1_parts("twice", &[("BadPart", 2)]);
    let r = run(&mut Session::default(), "file.insert_step", json!({"path": path}));
    let refused = not_imported(&r);
    assert_eq!(refused.len(), 1, "{r}");
    assert!(refused[0].contains("part 'BadPart' (solid 'Body1', #") && refused[0].ends_with(" (×2)"), "{r}");
}

/// The reply carries its warnings as issues: what each is about (`kind`), the part, its path
/// from the root and its instance, the solid's STEP item, and the warning's text; the command's
/// documented reply lists them.
#[test]
fn insert_step_replies_with_its_issues() {
    let (path, solids) = body1_parts("issues", &[("BadPart", 1)]);
    let r = run(&mut Session::default(), "file.insert_step", json!({"path": path}));
    let issues = r["issues"].as_array().unwrap_or_else(|| panic!("no issues: {r}"));
    let text = not_imported(&r).pop().unwrap_or_else(|| panic!("no refusal: {r}"));
    let issue = issues.iter().find(|i| i["part"] == "BadPart").unwrap_or_else(|| panic!("no issue for BadPart: {r}"));
    assert_eq!(
        (&issue["kind"], &issue["path"], &issue["instance"], &issue["item"], &issue["text"]),
        (&json!("not_imported"), &json!("Asm/BadPart"), &json!("BadPart:1"), &json!(solids[2]), &json!(text)),
        "{issue}"
    );
    for i in issues {
        for key in ["kind", "part", "path", "instance", "item", "text"] {
            assert!(i.get(key).is_some(), "{key} in {i}");
        }
    }
    let spec = crate::cmd::command_specs().into_iter().find(|c| c.id == "file.insert_step").unwrap();
    assert!(spec.params.contains("issues: [{kind, part, path, instance, item, text"), "{}", spec.params);
}

/// A solid with a placeholder name ('Body1') gives its body and its warnings one name, its
/// part's. The part's top face lies on a surface the reader does not read, so it comes in as
/// surfaces, with warnings.
#[test]
fn a_placeholder_solid_names_its_body_and_its_warnings_after_the_same_part() {
    let mut w = StepWriter::default();
    let shell = w.box_shell([10.0, 20.0, 30.0], true);
    let (text, solids) = w.assembly(&[("Asm", None), ("OpenPart", Some(shell))], &[(0, 1, Place::at([0.0; 3]))]);
    let path = write_step("placeholder", "open", &text);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(body_names(&s), ["OpenPart"], "{r}");
    let surfaces: Vec<String> = warnings(&r).into_iter().filter(|w| w.contains("imported as surfaces")).collect();
    assert_eq!(surfaces.len(), 1, "{r}");
    assert!(surfaces[0].starts_with("part 'OpenPart' (solid 'Body1', #"), "{r}");
    let about: Vec<&Value> =
        r["issues"].as_array().unwrap_or_else(|| panic!("no issues: {r}")).iter().filter(|i| i["item"] == json!(solids[1])).collect();
    assert!(!about.is_empty(), "{r}");
    for i in about {
        assert_eq!(i["part"], json!(body_names(&s)[0]), "{i}");
    }
}

/// The reply counts what came in of the file's parts: three parts, one imported whole, the two
/// bad parts refused.
#[test]
fn insert_step_counts_what_came_in_of_the_files_parts() {
    let (path, _) = body1_parts("counts", &[("BadPart", 1), ("BadPart2", 1)]);
    let r = run(&mut Session::default(), "file.insert_step", json!({"path": path}));
    assert_eq!(r["counts"], json!({"parts": 3, "imported": 1, "surfaces_only": 0, "missing_faces": 0, "refused": 2}), "{r}");
}
