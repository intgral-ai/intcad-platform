use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A folder of its own for one test's files.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-bom-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A plate placed three times, and a hinge subassembly (no bodies of its own) placed twice
/// that holds one pin: the plate has 3 occurrences, the pin 2 (one in each hinge).
fn assembly() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Hinge", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Pin", "parent": "Hinge"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 30}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for x in [50, 100] {
        run(&mut s, "occurrence.copy", json!({"component": "Plate", "translate": [x, 0, 0]}));
    }
    run(&mut s, "occurrence.copy", json!({"component": "Hinge", "translate": [0, 50, 0]}));
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "part_number": "PL-100", "description": "Plate, 3 mm", "revision": "B"}));
    run(
        &mut s,
        "component.metadata.set",
        json!({"component": "Pin", "part_number": "PN-040", "description": "Pin 4 x 30", "properties": {"finish": "zinc"}}),
    );
    s
}

fn summary(r: &Value) -> Vec<(String, String, u64)> {
    r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["part_number"].as_str().unwrap().to_string(), r["definition"].as_str().unwrap().to_string(), r["count"].as_u64().unwrap()))
        .collect()
}

#[test]
fn flat_counts_parts_through_subassemblies_and_top_counts_children() {
    let mut s = assembly();
    let undo = s.undo.len();
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(summary(&flat), [("PL-100".into(), "Plate".into(), 3), ("PN-040".into(), "Pin".into(), 2)], "{flat}");
    assert_eq!(flat["total_occurrences"], 5);
    assert_eq!(flat["rows"][0]["item"], 1);
    assert_eq!(flat["rows"][0]["description"], "Plate, 3 mm");
    assert_eq!(flat["rows"][0]["revision"], "B");
    assert_eq!(flat["rows"][1]["properties"], json!({"finish": "zinc"}));

    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    assert_eq!(summary(&top), [("PL-100".into(), "Plate".into(), 3), (String::new(), "Hinge".into(), 2)], "{top}");
    assert_eq!(top["total_occurrences"], 5);

    // One subassembly's own bill of materials.
    let hinge = run(&mut s, "assembly.bom", json!({"component": "Hinge"}));
    assert_eq!(summary(&hinge), [("PN-040".into(), "Pin".into(), 1)]);
    assert_eq!(s.undo.len(), undo, "the bill of materials only reads");
}

#[test]
fn equal_part_numbers_share_a_row_unless_grouped_by_definition() {
    let mut s = assembly();
    // An independent copy keeps the part properties, so it is the same part.
    run(&mut s, "component.paste_new", json!({"component": "Plate", "translate": [0, -60, 0]}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let plate = &r["rows"][0];
    assert_eq!((plate["part_number"].as_str(), plate["count"].as_u64()), (Some("PL-100"), Some(4)), "{r}");
    assert_eq!(plate["components"].as_array().map(Vec::len), Some(2));
    let by_def = run(&mut s, "assembly.bom", json!({"group_by": ["definition"]}));
    let counts: Vec<u64> =
        by_def["rows"].as_array().unwrap().iter().filter(|r| r["part_number"] == "PL-100").map(|r| r["count"].as_u64().unwrap()).collect();
    assert_eq!(counts, [3, 1], "{by_def}");
    // Without a part number every definition is its own row, after the numbered ones.
    run(&mut s, "component.create", json!({"name": "Spacer"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let last = r["rows"].as_array().unwrap().last().cloned().unwrap();
    assert_eq!((last["part_number"].as_str(), last["definition"].as_str()), (Some(""), Some("Spacer")));
}

#[test]
fn part_properties_survive_save_and_open_and_undo_in_one_step() {
    let dir = scratch("roundtrip");
    let mut s = assembly();
    let undo = s.undo.len();
    let r = run(&mut s, "component.metadata.set", json!({"component": "Pin", "revision": "C", "properties": {"finish": null, "material": "1.4301"}}));
    assert_eq!(r["changed"], json!(["revision", "properties.finish", "properties.material"]));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    // Setting the same values again changes nothing.
    let r = run(&mut s, "component.metadata.set", json!({"component": "Pin", "revision": "C"}));
    assert_eq!(r["changed"], json!([]));
    assert_eq!(s.undo.len(), undo + 1);
    for (file, format) in [("bom.json", "json"), ("bom.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        let pin = run(&mut back, "component.metadata", json!({"component": "Pin"}));
        assert_eq!((pin["part_number"].as_str(), pin["revision"].as_str()), (Some("PN-040"), Some("C")), "{format}: {pin}");
        assert_eq!(pin["properties"], json!({"material": "1.4301"}), "{format}");
        assert_eq!(summary(&run(&mut back, "assembly.bom", json!({}))), summary(&run(&mut s, "assembly.bom", json!({}))), "{format}");
    }
    run(&mut s, "edit.undo", json!({}));
    let pin = run(&mut s, "component.metadata", json!({"component": "Pin"}));
    assert_eq!((pin["revision"].as_str(), &pin["properties"]), (None, &json!({"finish": "zinc"})));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inserted_design_carries_its_part_properties_into_the_bom() {
    let dir = scratch("insert-design");
    let source = dir.join("plate.solidcraft");
    let metadata = json!({
        "part_number": "PL-6624", "description": "Mounting plate", "revision": "B",
        "author": "Example author", "license": "CC0-1.0", "com.example.catalog": {"stock": 12}
    });
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut part, "document.metadata.set", json!({"values": metadata}));
    run(&mut part, "file.save", json!({"path": source}));

    for reuse in [false, true] {
        let mut s = Session::default();
        run(&mut s, "document.metadata.set", json!({"values": {"part_number": "ASM-1", "description": "Assembly"}}));
        let own_metadata = s.doc.metadata.clone();
        let undo = s.undo.len();
        let inserted = run(&mut s, "component.insert_design", json!({"path": source, "name": "Plate", "reuse": reuse}));
        let component = inserted["component"].as_u64().unwrap();
        assert_eq!(run(&mut s, "component.metadata", json!({"component": component}))["metadata"], metadata);
        assert_eq!(s.doc.metadata, own_metadata, "the assembly keeps its own properties");
        let bom = run(&mut s, "assembly.bom", json!({}));
        assert_eq!(bom["rows"][0]["part_number"], "PL-6624");
        assert_eq!(bom["rows"][0]["description"], "Mounting plate");
        assert_eq!(bom["rows"][0]["revision"], "B");
        assert_eq!(bom["rows"][0]["count"], 1);
        assert_eq!(s.undo.len(), undo + 1, "insertion including properties is one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.components.is_empty());
        assert!(s.doc.links.is_empty());
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(run(&mut s, "component.metadata", json!({"component": component}))["metadata"], metadata);

        for (file, format) in [("assembly.json", "json"), ("assembly.solidcraft", "container")] {
            let path = dir.join(file);
            run(&mut s, "file.save_as", json!({"path": path, "format": format}));
            let mut back = Session::default();
            run(&mut back, "doc.open", json!({"path": path}));
            assert_eq!(run(&mut back, "component.metadata", json!({"component": component}))["metadata"], metadata, "{format}");
            assert_eq!(run(&mut back, "assembly.bom", json!({}))["rows"], bom["rows"], "{format}");
        }

        // Reusing the link shares its definition, including locally edited part properties.
        run(&mut s, "component.metadata.set", json!({"component": component, "description": "Assembly-specific description"}));
        run(&mut s, "component.insert_design", json!({"path": source, "reuse": true, "translate": [50, 0, 0]}));
        let bom = run(&mut s, "assembly.bom", json!({}));
        assert_eq!(bom["rows"].as_array().unwrap().len(), 1);
        assert_eq!(bom["rows"][0]["count"], 2);
        assert_eq!(bom["rows"][0]["part_number"], "PL-6624");
        assert_eq!(bom["rows"][0]["description"], "Assembly-specific description");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn csv_quotes_every_field_and_json_writes_the_rows() {
    let dir = scratch("export");
    let mut s = assembly();
    run(&mut s, "component.metadata.set", json!({"component": "Pin", "description": "Pin \"short\", 4 mm"}));
    let csv = dir.join("bom.csv");
    let r = run(&mut s, "assembly.bom", json!({"path": csv}));
    assert_eq!(r["format"], "csv");
    let text = std::fs::read_to_string(&csv).unwrap();
    assert_eq!(
        text,
        "\u{feff}\"item\",\"part_number\",\"description\",\"revision\",\"count\",\"definition\",\"unit\",\"make_or_buy\",\"process\",\
         \"material\",\"grade_source\",\"material_status\",\"thickness_mm\",\"finish\",\"mass_g\",\"mass_status\",\"bom_type\",\"conflict\",\
         \"files\",\"prop:finish\"\n\
         \"1\",\"PL-100\",\"Plate, 3 mm\",\"B\",\"3\",\"Plate\",\"EA\",\"make\",\"\",\"\",\"\",\"none\",\"\",\"\",\"\",\"unknown\",\"normal\",\"\",\
         \"\",\"\"\n\
         \"2\",\"PN-040\",\"Pin \"\"short\"\", 4 mm\",\"\",\"2\",\"Pin\",\"EA\",\"make\",\"\",\"\",\"\",\"none\",\"\",\"zinc\",\"\",\"unknown\",\
         \"normal\",\"\",\"\",\"zinc\"\n"
    );
    let json_path = dir.join("bom.json");
    run(&mut s, "assembly.bom", json!({"path": json_path, "levels": "top"}));
    let back: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(back["total_occurrences"], 5);
    assert_eq!(back["rows"][1]["definition"], "Hinge");
    assert!(s.execute("assembly.bom", &json!({"path": dir.join("bom.txt")})).is_err(), "unknown extension");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A CSV cell that starts like a formula (`=`, `+`, `-`, `@`, a tab or a carriage return) is
/// written after a `'`, so a spreadsheet shows it as text, not a formula; the header is unchanged,
/// and the reply and the JSON file keep the text as it is.
#[test]
fn csv_cells_that_start_like_a_formula_are_written_as_text() {
    let dir = scratch("formula");
    let mut s = assembly();
    let hostile = json!({"component": "Plate", "part_number": "=HYPERLINK(\"http://example.invalid\",\"x\")", "description": "+1 plate",
        "revision": "-A", "finish": "@SUM(A1)", "process": "deburr = yes", "properties": {"note": "\t=1+1", "step": "\r-2", "zone": "a-b"}});
    run(&mut s, "component.metadata.set", hostile);
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(row_of(&r, "Plate")["part_number"], "=HYPERLINK(\"http://example.invalid\",\"x\")", "the reply keeps the text: {r}");
    let csv = dir.join("bom.csv");
    run(&mut s, "assembly.bom", json!({"path": csv}));
    let table = csv_table(&std::fs::read_to_string(&csv).unwrap());
    let header: Vec<&str> = table[0].iter().map(String::as_str).collect();
    let mut want: Vec<&str> = super::CSV_COLUMNS.to_vec();
    want.extend(["prop:finish", "prop:note", "prop:step", "prop:zone"]);
    assert_eq!(header, want);
    let plate = table.iter().find(|l| l[column(&table, "definition")] == "Plate").unwrap();
    for (name, cell) in [
        ("part_number", "'=HYPERLINK(\"http://example.invalid\",\"x\")"),
        ("description", "'+1 plate"),
        ("revision", "'-A"),
        ("finish", "'@SUM(A1)"),
        ("process", "deburr = yes"),
        ("prop:note", "'\t=1+1"),
        ("prop:step", "'\r-2"),
        ("prop:zone", "a-b"),
        ("count", "3"),
    ] {
        assert_eq!(plate[column(&table, name)], cell, "{name}");
    }
    let json_path = dir.join("bom.json");
    run(&mut s, "assembly.bom", json!({"path": json_path}));
    let back: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(back["rows"], r["rows"], "the JSON file keeps the text");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn standard_parts_carry_a_part_number_that_follows_a_resize() {
    let mut s = Session::default();
    let a = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20}));
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "point": [30, 0, 0]}));
    run(&mut s, "parts.insert", json!({"family": "bearing", "size": "608", "point": [60, 0, 0]}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let rows: Vec<(String, String, u64)> = r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["part_number"].as_str().unwrap().into(), r["description"].as_str().unwrap().into(), r["count"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        rows,
        [("608".into(), "Deep groove ball bearing (envelope) 608".into(), 1), ("ISO 4762 M6x20".into(), "Socket head cap screw M6x20".into(), 2)]
    );
    let screws = r["rows"].as_array().unwrap().iter().find(|r| r["count"] == 2).cloned().unwrap();
    assert_eq!(screws["definition"], "SHCS M6x20", "equal names are named once");
    assert_eq!(screws["components"].as_array().map(Vec::len), Some(2));
    // A resize renumbers the part; a description someone wrote stays theirs.
    let comp = a["component"].as_u64().unwrap();
    run(&mut s, "component.metadata.set", json!({"component": comp, "description": "Cap screw, A2"}));
    run(&mut s, "parts.resize", json!({"component": comp, "size": "M8", "length": 25}));
    let m = run(&mut s, "component.metadata", json!({"component": comp}));
    assert_eq!((m["part_number"].as_str(), m["description"].as_str()), (Some("ISO 4762 M8x25"), Some("Cap screw, A2")));
}

#[test]
fn hostile_part_properties_are_refused_without_a_change() {
    let mut s = assembly();
    let undo = s.undo.len();
    for p in [
        json!({"component": "Pin"}),
        json!({"component": 0, "part_number": "X"}),
        json!({"component": "Nope", "part_number": "X"}),
        json!({"component": "Pin", "part_number": 7}),
        json!({"component": "Pin", "part_number": "ok", "description": "bell\u{7}"}),
        json!({"component": "Pin", "properties": {"": "x"}}),
        json!({"component": "Pin", "properties": {"finish": ["x"]}}),
        json!({"component": "Pin", "properties": {"finish": "x".repeat(5000)}}),
        json!({"component": "Pin", "values": {"bogus": "x"}}),
        json!({"component": "Pin", "values": "x"}),
    ] {
        assert!(s.execute("component.metadata.set", &p).is_err(), "{p}");
    }
    assert_eq!(s.undo.len(), undo);
    let pin = run(&mut s, "component.metadata", json!({"component": "Pin"}));
    assert_eq!(pin["part_number"], "PN-040", "all or nothing");
    for p in [json!({"levels": "deep"}), json!({"group_by": ["colour"]}), json!({"group_by": 3}), json!({"component": "Nope"})] {
        assert!(s.execute("assembly.bom", &p).is_err(), "{p}");
    }
    // The root reads as the design's own properties.
    run(&mut s, "document.metadata.set", json!({"key": "part_number", "value": "ASM-1"}));
    assert_eq!(run(&mut s, "component.metadata", json!({"component": 0}))["part_number"], "ASM-1");
}

#[test]
fn a_components_refusals_speak_of_part_properties() {
    let mut s = assembly();
    let undo = s.undo.len();
    let refusal = |s: &mut Session, p: Value| s.execute("component.metadata.set", &p).unwrap_err().to_string();
    let bogus = refusal(&mut s, json!({"component": "Pin", "values": {"bogus": "x"}}));
    assert!(
        bogus.ends_with(
            "`bogus` is not a part property: Intcad's are project, part_number, revision, author, organization, description, \
             process, finish, license, bom_type; another tool's data goes under a reverse-DNS key such as `com.example.tool`"
        ),
        "{bogus}"
    );
    assert!(!bogus.contains("design property"), "{bogus}");
    assert!(refusal(&mut s, json!({"component": "Pin", "values": {"": "x"}})).contains("`` is not a part property"));
    // Nothing to change: the same list as before the table.
    assert!(refusal(&mut s, json!({"component": "Pin"})).ends_with(
        "give part_number, description, revision, process, finish, bom_type, values or properties (project, part_number, \
         revision, author, organization, description, process, finish, license, bom_type)"
    ));
    // Only the bill of materials' keys are parameters of their own; the others go in `values`.
    assert!(refusal(&mut s, json!({"component": "Pin", "author": "Jane"})).contains("give part_number, description, revision"));
    let long = refusal(&mut s, json!({"component": "Pin", "properties": {"finish": "x".repeat(5000)}}));
    assert!(long.ends_with("property `finish` is longer than 4096 bytes"), "{long}");
    let bell = refusal(&mut s, json!({"component": "Pin", "properties": {"finish": "a\u{7}"}}));
    assert!(bell.ends_with("property `finish` has a control character"), "{bell}");
    assert_eq!(s.undo.len(), undo, "nothing changed");
    // The design keeps its own words.
    let design = s.execute("document.metadata.set", &json!({"key": "bogus", "value": "x"})).unwrap_err().to_string();
    assert!(design.contains("`bogus` is not a design property"), "{design}");
}

#[test]
fn every_key_a_component_took_before_is_still_taken() {
    let mut s = assembly();
    let keys = ["project", "part_number", "revision", "author", "organization", "description", "license"];
    let mut values: serde_json::Map<String, Value> = keys.iter().map(|k| (k.to_string(), json!(format!("{k} text")))).collect();
    values.insert("com.acme.shop".into(), json!({"id": 7}));
    let r = run(&mut s, "component.metadata.set", json!({"component": "Plate", "values": values}));
    assert_eq!(r["changed"].as_array().map(Vec::len), Some(keys.len() + 1), "{r}");
    let plate = run(&mut s, "component.metadata", json!({"component": "Plate"}));
    for k in keys {
        assert_eq!(plate["metadata"][k], format!("{k} text"), "{k}");
    }
    for k in ["part_number", "description", "revision"] {
        assert_eq!(plate[k], format!("{k} text"), "the bill of materials' field {k}: {plate}");
    }
    assert!(plate.get("author").is_none(), "the others stay in metadata: {plate}");
    // The shortcuts and the root read the same fields.
    run(&mut s, "component.metadata.set", json!({"component": "Pin", "part_number": "", "description": "Pin", "revision": "D"}));
    let pin = run(&mut s, "component.metadata", json!({"component": "Pin"}));
    assert_eq!((&pin["part_number"], &pin["description"], &pin["revision"]), (&Value::Null, &json!("Pin"), &json!("D")), "{pin}");
    let root = run(&mut s, "component.metadata", json!({"component": 0}));
    assert_eq!((&root["component"], &root["part_number"], &root["properties"]), (&json!(0), &Value::Null, &json!({})), "{root}");
}

#[test]
fn a_component_refused_past_its_limits_says_part_properties() {
    let mut s = assembly();
    // The pin holds a part number and a description: room for this many more keys.
    let room = solidcraft_doc::metadata::MAX_KEYS - 2;
    let values: serde_json::Map<String, Value> = (0..room).map(|i| (format!("org.k{i}"), json!({}))).collect();
    run(&mut s, "component.metadata.set", json!({"component": "Pin", "values": values}));
    let over = s.execute("component.metadata.set", &json!({"component": "Pin", "values": {"org.one_more": {}}})).unwrap_err().to_string();
    assert!(over.ends_with("part properties are limited to 256 keys and 256 KiB"), "{over}");
}

/// Two hex bolts, each with a washer and a nut placed inside it, and a third bolt alone.
fn bolts() -> Session {
    let mut s = Session::default();
    for x in [0, 30] {
        let bolt = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 30, "point": [x, 0, 0], "direction": [0, 0, 1]}));
        run(&mut s, "component.activate", json!({"component": bolt["component"]}));
        run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "point": [x, 0, -2], "direction": [0, 0, -1]}));
        run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M6", "point": [x, 0, -4], "direction": [0, 0, -1]}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 30, "point": [60, 0, 0], "direction": [0, 0, 1]}));
    s
}

#[test]
fn group_children_keeps_a_bolts_washer_and_nut_in_its_row() {
    let mut s = bolts();
    let plain = run(&mut s, "assembly.bom", json!({}));
    let numbers: Vec<(String, u64)> = summary(&plain).into_iter().map(|(pn, _, n)| (pn, n)).collect();
    assert_eq!(numbers, [("ISO 4017 M6x30".into(), 3), ("ISO 4032 M6".into(), 2), ("ISO 7089 M6".into(), 2)], "{plain}");

    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "the bolts with a nut and the bolt alone: {r}");
    let kit = &rows[0];
    assert_eq!((kit["part_number"].as_str(), kit["count"].as_u64()), (Some("ISO 4017 M6x30"), Some(2)), "{r}");
    let children: Vec<(&str, &str, u64, u64)> = kit["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["item"].as_str().unwrap(), c["part_number"].as_str().unwrap(), c["each"].as_u64().unwrap(), c["count"].as_u64().unwrap()))
        .collect();
    assert_eq!(children, [("1.1", "ISO 4032 M6", 1, 2), ("1.2", "ISO 7089 M6", 1, 2)]);
    assert_eq!((rows[1]["count"].as_u64(), rows[1].get("children")), (Some(1), None));
    assert_eq!(r["total_occurrences"], plain["total_occurrences"], "the same parts, folded");
    // The bolts with a kit and the bolt alone are one part number on two rows: a conflict in what
    // they hold, not in their bill of materials types (every one of them is normal).
    assert_eq!(conflict_of(&r, "ISO 4017 M6x30")["differs"], json!(["contents", "geometry"]), "{r}");

    let dir = scratch("kit");
    let path = dir.join("bom.csv");
    run(&mut s, "assembly.bom", json!({"group_children": true, "path": path.to_str().unwrap()}));
    let text = std::fs::read_to_string(&path).unwrap();
    let items: Vec<&str> = text.lines().skip(1).map(|l| l.split(',').next().unwrap()).collect();
    assert_eq!(items, ["\"1\"", "\"1.1\"", "\"1.2\"", "\"2\""], "{text}");
    assert!(s.execute("assembly.bom", &json!({"group_children": "yes"})).is_err());
}

/// The definitions with the part number `pn`, lowest id first.
fn numbered(s: &Session, pn: &str) -> Vec<u64> {
    let mut ids: Vec<u64> = s.doc.components.iter().filter(|c| c.metadata.part_number() == Some(pn)).map(|c| c.id).collect();
    ids.sort_unstable();
    ids
}

/// The reply's conflict over the part number `pn`.
fn conflict_of<'a>(r: &'a Value, pn: &str) -> &'a Value {
    r["conflicts"].as_array().and_then(|c| c.iter().find(|c| c["part_number"] == pn)).unwrap_or_else(|| panic!("no conflict over {pn}: {r}"))
}

/// The item and the `conflict` cell of each CSV line with the part number `pn`.
fn csv_conflicts(s: &mut Session, mut params: Value, name: &str, pn: &str) -> Vec<(String, String)> {
    let dir = scratch(name);
    let path = dir.join("bom.csv");
    params["path"] = json!(path);
    run(s, "assembly.bom", params);
    let table = csv_table(&std::fs::read_to_string(&path).unwrap());
    let (item, number, conflict) = (column(&table, "item"), column(&table, "part_number"), column(&table, "conflict"));
    let out = table.iter().skip(1).filter(|l| l[number] == pn).map(|l| (l[item].clone(), l[conflict].clone())).collect();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// Two different washers with one part number in a bolt's kit are a conflict with
/// `group_children` as without it: the conflict names the kits' rows and every child with the
/// number, the warning names the rows, and each child's CSV `conflict` cell names the others.
#[test]
fn a_part_number_shared_inside_a_kit_is_a_conflict() {
    let mut s = bolts();
    let bolt = numbered(&s, "ISO 4017 M6x30")[0];
    run(&mut s, "component.activate", json!({"component": bolt}));
    run(&mut s, "component.create", json!({"name": "Shim"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 14, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Shim", "part_number": "ISO 7089 M6", "description": "Shim 14 x 1"}));

    let folded = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let kit = folded["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["children"].as_array().is_some_and(|c| c.len() == 3))
        .unwrap_or_else(|| panic!("the bolt with its nut, washer and shim: {folded}"));
    assert_eq!(kit["children"].as_array().unwrap().iter().filter(|c| c["part_number"] == "ISO 7089 M6").count(), 2, "{folded}");
    // Every kit's part with the number: the shim and the washer in its bolt's kit, and the washer
    // in the other bolt's kit.
    let (mut rows, mut washers) = (Vec::new(), Vec::new());
    for r in folded["rows"].as_array().unwrap() {
        for c in r["children"].as_array().into_iter().flatten().filter(|c| c["part_number"] == "ISO 7089 M6") {
            if !rows.contains(&r["item"].as_u64().unwrap()) {
                rows.push(r["item"].as_u64().unwrap());
            }
            washers.push(c["item"].as_str().unwrap().to_string());
        }
    }
    assert_eq!((rows.len(), washers.len()), (2, 3), "{folded}");
    let c = conflict_of(&folded, "ISO 7089 M6");
    assert_eq!((&c["rows"], &c["children"]), (&json!(rows), &json!(washers)), "{folded}");
    assert!(c["differs"].as_array().unwrap().contains(&json!("geometry")), "{folded}");
    assert!(warnings(&folded).iter().any(|(code, r, _, _)| code == "part_number_conflict" && r == &rows), "{folded}");
    let cells = csv_conflicts(&mut s, json!({"group_children": true}), "kit-conflict", "ISO 7089 M6");
    let others = |w: &String| washers.iter().filter(|o| *o != w).cloned().collect::<Vec<_>>().join("; ");
    assert_eq!(cells, washers.iter().map(|w| (w.clone(), others(w))).collect::<Vec<_>>());

    // Without `group_children` the washers are rows of their own, and the conflict is the same.
    let flat = run(&mut s, "assembly.bom", json!({}));
    let same = conflict_of(&flat, "ISO 7089 M6");
    assert_eq!((same["rows"].as_array().map(Vec::len), &same["differs"]), (Some(2), &c["differs"]), "{flat}");
    assert!(same.get("children").is_none(), "{flat}");
}

/// A kit's child and a different part beside the kits with its part number are a conflict too;
/// one washer, loose and in a kit, is not.
#[test]
fn a_kits_child_and_a_different_part_with_its_number_are_a_conflict() {
    let mut s = bolts();
    run(&mut s, "component.create", json!({"name": "Spacer"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 4}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Spacer", "part_number": "ISO 4032 M6", "description": "Spacer"}));
    run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "point": [90, 0, 0], "direction": [0, 0, 1]}));

    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let kit = r["rows"].as_array().unwrap().iter().find(|r| r.get("children").is_some()).unwrap_or_else(|| panic!("{r}"));
    let nut = kit["children"].as_array().unwrap().iter().find(|c| c["part_number"] == "ISO 4032 M6").unwrap_or_else(|| panic!("{r}"));
    let spacer = row_of(&r, "Spacer");
    let c = conflict_of(&r, "ISO 4032 M6");
    assert_eq!((&c["rows"], &c["children"]), (&json!([kit["item"], spacer["item"]]), &json!([nut["item"]])), "{r}");
    assert!(c["differs"].as_array().unwrap().contains(&json!("geometry")), "{r}");
    assert!(r["conflicts"].as_array().unwrap().iter().all(|c| c["part_number"] != "ISO 7089 M6"), "one washer, loose and in a kit: {r}");
    let cells = csv_conflicts(&mut s, json!({"group_children": true}), "kit-child-conflict", "ISO 4032 M6");
    let (n, sp) = (nut["item"].as_str().unwrap().to_string(), spacer["item"].to_string());
    assert_eq!(cells, [(n.clone(), sp.clone()), (sp, n)]);
}

/// A numbered kit and its independent copy each hold a copy of one unnumbered nut: the kits are
/// one part, one row of 2, and no conflict. Once the copy's nut differs, the kits are two rows and
/// a conflict that says what differs: never one that names nothing.
#[test]
fn a_copied_kit_holding_an_unnumbered_part_is_one_row() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Kit", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Nut", "parent": "Kit"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 5}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Kit", "part_number": "BK-1", "description": "Bolt kit"}));
    let copy = run(&mut s, "component.paste_new", json!({"component": "Kit", "translate": [40, 0, 0]}))["component"].as_u64().unwrap();
    let nuts: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.parent == copy).map(|o| o.component).collect();
    assert_eq!(nuts.len(), 1);
    assert_ne!(nuts[0], id(&s, "Nut"), "the copy holds a nut of its own");

    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("BK-1", 2)], "{r}");
    assert!(conflicts.is_empty(), "{r}");
    assert!(warnings(&r).iter().all(|(code, ..)| code != "part_number_conflict"), "{r}");
    let children = r["rows"][0]["children"].as_array().unwrap();
    assert_eq!((children.len(), &children[0]["count"]), (1, &json!(2)), "{r}");

    run(&mut s, "component.metadata.set", json!({"component": nuts[0], "finish": "zinc"}));
    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.len(), 2, "{r}");
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!(conflicts[0]["differs"], json!(["contents"]), "{r}");
}

/// Two of one standard bolt, each holding a copy of one unnumbered spacer, are one row. Once the
/// spacers are of different materials the kits are two rows and a conflict in material: one part
/// number on two rows is never silent.
#[test]
fn kits_whose_unnumbered_parts_differ_in_material_are_a_conflict_in_material() {
    let mut s = Session::default();
    let mut spacers = Vec::new();
    for name in ["SpacerA", "SpacerB"] {
        let bolt = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 30, "point": [0, 0, 0], "direction": [0, 0, 1]}));
        run(&mut s, "component.activate", json!({"component": bolt["component"]}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.cylinder", json!({"diameter": 12, "height": 2}));
        run(&mut s, "component.activate", json!({"component": 0}));
        spacers.push(bodies_of(&s, name));
    }
    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("ISO 4017 M6x30", 2)], "{r}");
    assert!(conflicts.is_empty(), "{r}");

    for (bodies, material) in spacers.iter().zip(["Steel", "Aluminum"]) {
        run(&mut s, "material.assign", json!({"bodies": bodies, "material": material}));
    }
    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.len(), 2, "{r}");
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!((&conflicts[0]["part_number"], &conflicts[0]["differs"]), (&json!("ISO 4017 M6x30"), &json!(["material"])), "{r}");
    assert!(warnings(&r).iter().any(|(code, rows, ..)| code == "part_number_conflict" && rows.as_slice() == [1, 2]), "{r}");
}

/// Two bolts whose kits each hold a different shim with one part number are two kits: two rows,
/// each listing its own shim, and a conflict over the shims' number, as without `group_children`.
#[test]
fn kits_holding_different_parts_with_one_part_number_are_different_rows() {
    let mut s = bolts();
    let bolts = numbered(&s, "ISO 4017 M6x30");
    for (bolt, (name, diameter)) in bolts.iter().zip([("ShimA", 14), ("ShimB", 20)]) {
        run(&mut s, "component.activate", json!({"component": bolt}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.cylinder", json!({"diameter": diameter, "height": 1}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": "SH-1", "description": "Shim"}));
    }
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert!(conflict_of(&flat, "SH-1")["differs"].as_array().unwrap().contains(&json!("geometry")), "{flat}");

    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    // Each kit's shim, under its own bolt: its row's count, its item and its definition.
    let mut shims: Vec<(u64, String, String)> = Vec::new();
    for row in r["rows"].as_array().unwrap() {
        for c in row["children"].as_array().into_iter().flatten().filter(|c| c["part_number"] == "SH-1") {
            shims.push((row["count"].as_u64().unwrap(), c["item"].as_str().unwrap().to_string(), c["definition"].as_str().unwrap().to_string()));
        }
    }
    assert_eq!(shims.iter().map(|(n, _, d)| (*n, d.as_str())).collect::<Vec<_>>(), [(1, "ShimA"), (1, "ShimB")], "{r}");
    let c = conflict_of(&r, "SH-1");
    assert_eq!(c["children"], json!(shims.iter().map(|(_, item, _)| item).collect::<Vec<_>>()), "{r}");
    assert!(c["differs"].as_array().unwrap().contains(&json!("geometry")), "{r}");
}

/// The washer in the bolts' kits and the same washer bought loose are one part number of two bill
/// of materials types: a conflict with `group_children` as without it.
#[test]
fn a_kits_part_and_the_same_part_bought_loose_are_a_conflict_in_bom_type() {
    let mut s = bolts();
    let loose = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "point": [90, 0, 0], "direction": [0, 0, 1]}));
    run(&mut s, "component.metadata.set", json!({"component": loose["component"], "bom_type": "purchased"}));
    let flat = run(&mut s, "assembly.bom", json!({}));
    let differs = &conflict_of(&flat, "ISO 7089 M6")["differs"];
    assert!(differs.as_array().unwrap().contains(&json!("bom_type")), "{flat}");

    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let kit = r["rows"].as_array().unwrap().iter().find(|r| r.get("children").is_some()).unwrap_or_else(|| panic!("{r}"));
    let washer = kit["children"].as_array().unwrap().iter().find(|c| c["part_number"] == "ISO 7089 M6").unwrap_or_else(|| panic!("{r}"));
    let c = conflict_of(&r, "ISO 7089 M6");
    assert_eq!((&c["children"], &c["differs"]), (&json!([washer["item"]]), differs), "{r}");
}

#[test]
fn changing_part_properties_does_not_evaluate_the_model_again() {
    let mut s = bolts();
    s.evaluations = 0;
    run(&mut s, "component.metadata.set", json!({"component": 1, "description": "Bolt", "properties": {"finish": "zinc"}}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.evaluations, 0, "part properties change no geometry");
    assert_eq!(run(&mut s, "component.metadata", json!({"component": 1}))["description"], "Bolt");
    // A geometric edit after it finds every other feature's earlier result.
    let first = run(&mut s, "assembly.bom", json!({}))["rows"][1]["components"][0].clone();
    run(&mut s, "parts.resize", json!({"component": first, "size": "M8"}));
    run(&mut s, "parts.resize", json!({"component": first, "size": "M6"}));
    // Anything else still evaluates.
    run(&mut s, "occurrence.copy", json!({"component": 1, "translate": [0, 40, 0]}));
    assert!(s.evaluations > 0);
}

#[test]
fn body_owners_match_each_bodys_component() {
    for s in [assembly(), bolts()] {
        let st = s.model.state();
        let each: std::collections::HashSet<u64> = st.bodies.iter().map(|b| s.doc.model_body_component(b)).collect();
        assert_eq!(s.doc.body_owners(&st), each);
        assert!(each.len() > 1);
        // The same answers body by body, in the state's order.
        let in_order: Vec<u64> = st.bodies.iter().map(|b| s.doc.model_body_component(b)).collect();
        assert_eq!(s.doc.model_body_components(&st), in_order);
    }
}

/// A machine: a plate, and a gearbox (no bodies of its own) that holds a shaft and a bearing.
/// Each is placed once.
fn machine() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Gearbox", "activate": false}));
    for (name, diameter, height) in [("Shaft", 10, 80), ("Bearing", 22, 7)] {
        run(&mut s, "component.create", json!({"name": name, "parent": "Gearbox"}));
        run(&mut s, "solid.cylinder", json!({"diameter": diameter, "height": height}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    for (c, pn) in [("Plate", "PL-1"), ("Gearbox", "GB-1"), ("Shaft", "SH-1"), ("Bearing", "BR-1")] {
        run(&mut s, "component.metadata.set", json!({"component": c, "part_number": pn}));
    }
    s
}

/// Each row's part number, bill of materials type and count.
fn typed(r: &Value) -> Vec<(String, String, u64)> {
    r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["part_number"].as_str().unwrap().to_string(), r["bom_type"].as_str().unwrap().to_string(), r["count"].as_u64().unwrap()))
        .collect()
}

fn row(part_number: &str, bom_type: &str, count: u64) -> (String, String, u64) {
    (part_number.to_string(), bom_type.to_string(), count)
}

fn set_type(s: &mut Session, component: &str, bom_type: &str) {
    run(s, "component.metadata.set", json!({"component": component, "bom_type": bom_type}));
}

#[test]
fn bom_types_decide_what_is_a_row_and_what_counts_inside_it() {
    let mut s = machine();
    let top = |s: &mut Session| typed(&run(s, "assembly.bom", json!({"levels": "top"})));
    let flat = |s: &mut Session| typed(&run(s, "assembly.bom", json!({})));
    let own = |s: &mut Session| typed(&run(s, "assembly.bom", json!({"component": "Gearbox"})));
    // Normal: the gearbox is a row at the top and is listed through its parts in parts only.
    assert_eq!(top(&mut s), [row("GB-1", "normal", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "normal", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);

    // Purchased: one row, with nothing inside it listed; its own bill of materials still lists it.
    set_type(&mut s, "Gearbox", "purchased");
    assert_eq!(top(&mut s), [row("GB-1", "purchased", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("GB-1", "purchased", 1), row("PL-1", "normal", 1)]);
    assert_eq!(own(&mut s), [row("BR-1", "normal", 1), row("SH-1", "normal", 1)]);

    // Inseparable: one row; of what it holds only purchased parts reach the parts-only list.
    set_type(&mut s, "Gearbox", "inseparable");
    assert_eq!(flat(&mut s), [row("GB-1", "inseparable", 1), row("PL-1", "normal", 1)]);
    set_type(&mut s, "Bearing", "purchased");
    assert_eq!(top(&mut s), [row("GB-1", "inseparable", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "purchased", 1), row("GB-1", "inseparable", 1), row("PL-1", "normal", 1)]);
    assert_eq!(own(&mut s), [row("BR-1", "purchased", 1), row("SH-1", "normal", 1)], "in its own context an ordinary assembly");

    // Reference: counted nowhere, and nothing inside it is counted, purchased parts included.
    set_type(&mut s, "Gearbox", "reference");
    assert_eq!(top(&mut s), [row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("PL-1", "normal", 1)]);
    assert_eq!(run(&mut s, "assembly.bom", json!({}))["total_occurrences"], 1);

    // Phantom: no row; what it holds counts where it is placed, at the top level too.
    set_type(&mut s, "Gearbox", "phantom");
    assert_eq!(top(&mut s), [row("BR-1", "purchased", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "purchased", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);

    // Back to normal (empty text removes the key) gives the first lists again.
    set_type(&mut s, "Gearbox", "");
    set_type(&mut s, "Bearing", "normal");
    assert_eq!(top(&mut s), [row("GB-1", "normal", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "normal", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Gearbox"}))["bom_type"], "normal");
}

#[test]
fn group_children_keeps_an_inseparable_parts_purchased_children_in_its_row() {
    let mut s = Session::default();
    for (name, parent, part_number, bom_type) in
        [("Sub", "root", "SUB-1", "inseparable"), ("Screw", "Sub", "M2x10", "purchased"), ("Pin", "Sub", "PIN-1", "normal")]
    {
        run(&mut s, "component.create", json!({"name": name, "parent": parent, "activate": false}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": part_number, "bom_type": bom_type}));
    }
    run(&mut s, "occurrence.copy", json!({"component": "Screw", "parent": "Sub"}));
    run(&mut s, "occurrence.copy", json!({"component": "Sub"}));
    let plain = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&plain), [row("M2x10", "purchased", 4), row("SUB-1", "inseparable", 2)]);
    for levels in ["flat", "top"] {
        for group in ["part_number", "definition"] {
            let r = run(&mut s, "assembly.bom", json!({"levels": levels, "group_by": [group], "group_children": true}));
            assert_eq!(typed(&r), [row("SUB-1", "inseparable", 2)], "{r}");
            assert_eq!(r["total_occurrences"], plain["total_occurrences"]);
            let children = r["rows"][0]["children"].as_array().unwrap();
            assert_eq!(children.len(), 1, "the made Pin stays inside the inseparable part: {r}");
            assert_eq!(children[0]["item"], "1.1");
            assert_eq!(children[0]["part_number"], "M2x10");
            assert_eq!(children[0]["bom_type"], "purchased");
            assert_eq!(children[0]["each"], 2);
            assert_eq!(children[0]["count"], 4);
        }
    }
    let path = scratch("inseparable-kit").join("bom.csv");
    run(&mut s, "assembly.bom", json!({"group_children": true, "path": path}));
    let text = std::fs::read_to_string(path).unwrap();
    let rows: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!(
        rows,
        [
            "\"1\",\"SUB-1\",\"\",\"\",\"2\",\"Sub\",\"EA\",\"make\",\"\",\"\",\"\",\"not_applicable\",\"\",\"\",\"\",\"not_applicable\",\"inseparable\",\"\",\"\"",
            "\"1.1\",\"M2x10\",\"\",\"\",\"4\",\"Screw\",\"EA\",\"buy\",\"\",\"\",\"\",\"\",\"\",\"\",\"\",\"\",\"purchased\",\"\",\"\""
        ]
    );

    // In its own context the component still lists all its parts, regardless of its type.
    let own = run(&mut s, "assembly.bom", json!({"component": "Sub", "group_children": true}));
    assert_eq!(typed(&own), [row("M2x10", "purchased", 2), row("PIN-1", "normal", 1)]);
    // Only numbered parts fold; turning the option off or removing the number keeps the flat list.
    run(&mut s, "component.metadata.set", json!({"component": "Sub", "part_number": ""}));
    assert_eq!(run(&mut s, "assembly.bom", json!({"group_children": true}))["rows"], run(&mut s, "assembly.bom", json!({}))["rows"]);
}

#[test]
fn an_inseparable_kit_finds_nested_purchased_parts_without_opening_purchased_or_reference_parts() {
    let mut s = Session::default();
    for (name, parent, bom_type) in [
        ("Sub", "root", "inseparable"),
        ("Carrier", "Sub", "normal"),
        ("Nested", "Carrier", "inseparable"),
        ("Bolt", "Nested", "purchased"),
        ("Phantom", "Sub", "phantom"),
        ("Reference", "Sub", "reference"),
        ("Bought", "Sub", "purchased"),
    ] {
        run(&mut s, "component.create", json!({"name": name, "parent": parent, "activate": false}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": name, "bom_type": bom_type}));
    }
    for parent in ["Phantom", "Reference", "Bought"] {
        run(&mut s, "occurrence.copy", json!({"component": "Bolt", "parent": parent}));
    }
    let plain = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&plain), [row("Bolt", "purchased", 2), row("Bought", "purchased", 1), row("Sub", "inseparable", 1)]);
    let folded = run(&mut s, "assembly.bom", json!({"group_children": true}));
    assert_eq!(typed(&folded), [row("Sub", "inseparable", 1)]);
    assert_eq!(folded["total_occurrences"], plain["total_occurrences"]);
    let children = &folded["rows"][0]["children"];
    assert_eq!(children.as_array().unwrap().len(), 2, "{folded}");
    assert_eq!(children[0]["part_number"], "Bolt");
    assert_eq!(children[0]["each"], 2);
    assert_eq!(children[1]["part_number"], "Bought");
    assert_eq!(children[1]["each"], 1);

    // Two definitions with the same number but different purchased contents stay separate kits.
    run(&mut s, "component.create", json!({"name": "Other", "activate": false}));
    run(&mut s, "component.metadata.set", json!({"component": "Other", "part_number": "Sub", "bom_type": "inseparable"}));
    run(&mut s, "occurrence.copy", json!({"component": "Bolt", "parent": "Other"}));
    let different = run(&mut s, "assembly.bom", json!({"group_children": true}));
    assert_eq!(typed(&different), [row("Sub", "inseparable", 1), row("Sub", "inseparable", 1)]);
    assert_eq!(different["total_occurrences"], 6);
    // Buying the whole parent makes one purchased row, with no children listed.
    set_type(&mut s, "Sub", "purchased");
    let bought = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let sub = bought["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Sub").unwrap();
    assert!(sub.get("children").is_none(), "{bought}");
}

#[test]
fn a_phantom_counts_what_it_holds_in_its_parent_merged_with_the_same_parts() {
    // A fastener set (no bodies) of two screws, placed three times, and one more screw placed directly.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Set", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Screw", "parent": "Set"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "Screw", "parent": "Set", "translate": [10, 0, 0]}));
    for y in [50, 100] {
        run(&mut s, "occurrence.copy", json!({"component": "Set", "translate": [0, y, 0]}));
    }
    run(&mut s, "occurrence.copy", json!({"component": "Screw", "parent": 0, "translate": [0, -50, 0]}));
    run(&mut s, "component.metadata.set", json!({"component": "Screw", "part_number": "SC-6"}));
    run(&mut s, "component.metadata.set", json!({"component": "Set", "part_number": "SET-1"}));
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("SC-6", "normal", 1), row("SET-1", "normal", 3)]);
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({}))), [row("SC-6", "normal", 7)], "2 x 3 + 1");

    set_type(&mut s, "Set", "phantom");
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("SC-6", "normal", 7)], "promoted and merged");
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&flat), [row("SC-6", "normal", 7)]);
    assert_eq!(flat["total_occurrences"], 7);

    // A phantom inside a phantom promotes through both.
    run(&mut s, "component.create", json!({"name": "Kit", "activate": false}));
    run(&mut s, "occurrence.copy", json!({"component": "Set", "parent": "Kit"}));
    run(&mut s, "occurrence.copy", json!({"component": "Kit", "translate": [0, 200, 0]}));
    set_type(&mut s, "Kit", "phantom");
    // The Kit created at the root holds one Set; its copy holds the same: 2 kits x 2 screws more.
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("SC-6", "normal", 11)]);
}

/// Kits with one part number fold into one row only when what they hold is the same, its bill of
/// materials types included: a kit holding a bought bolt isn't the kit holding a made one.
#[test]
fn kits_with_one_part_number_fold_together_only_when_their_contents_types_match() {
    let mut s = Session::default();
    for (kit, bolt) in [("KitA", "BoltA"), ("KitB", "BoltB")] {
        run(&mut s, "component.create", json!({"name": kit, "activate": false}));
        run(&mut s, "component.create", json!({"name": bolt, "parent": kit}));
        run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": kit, "part_number": "KIT"}));
        run(&mut s, "component.metadata.set", json!({"component": bolt, "part_number": "BOLT"}));
    }
    // Each kit row: its count, and each child's definition, count in one kit and count in all.
    let kits = |s: &mut Session| -> Vec<(u64, Vec<(String, u64, u64)>)> {
        let r = run(s, "assembly.bom", json!({"group_children": true}));
        let child = |c: &Value| (c["definition"].as_str().unwrap().to_string(), c["each"].as_u64().unwrap(), c["count"].as_u64().unwrap());
        r["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| (k["count"].as_u64().unwrap(), k["children"].as_array().unwrap().iter().map(child).collect()))
            .collect()
    };
    let same = kits(&mut s);
    assert_eq!((same.len(), same[0].0, same[0].1.len(), same[0].1[0].1, same[0].1[0].2), (1, 2, 1, 1, 2), "{same:?}");
    set_type(&mut s, "BoltB", "purchased");
    assert_eq!(kits(&mut s), [(1, vec![("BoltA".into(), 1, 1)]), (1, vec![("BoltB".into(), 1, 1)])]);
    // The one part number on two kit rows is a conflict, in the types of what the kits hold; so is
    // the bolt, made in one kit and bought in the other, as without `group_children`.
    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let (_, conflicts) = rows_and_conflicts(&r);
    let found: Vec<(&Value, &Value)> = conflicts.iter().map(|c| (&c["part_number"], &c["differs"])).collect();
    assert_eq!(found, [(&json!("BOLT"), &json!(["bom_type"])), (&json!("KIT"), &json!(["bom_type"]))], "{r}");
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(conflict_of(&flat, "BOLT")["differs"], json!(["bom_type"]), "{flat}");
}

#[test]
fn swapping_which_bodies_belong_to_phantoms_keeps_assembly_rows_separate() {
    let mut s = Session::default();
    for (suffix, phantom_length) in [("A", 10), ("B", 20)] {
        let group = format!("Group{suffix}");
        run(&mut s, "component.create", json!({"name": group, "activate": false}));
        run(&mut s, "component.metadata.set", json!({"component": group, "part_number": "GROUP"}));
        for length in [10, 20] {
            let part = format!("Part{length}{suffix}");
            let body = format!("Body{length}{suffix}");
            run(&mut s, "component.create", json!({"name": part, "parent": group}));
            run(&mut s, "solid.box", json!({"length": length, "width": 10, "height": 10, "body_name": body}));
            run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
            if length == phantom_length {
                set_type(&mut s, &part, "phantom");
            }
        }
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let mass = design_mass(&mut s);
    for params in [json!({}), json!({"levels": "top"}), json!({"group_children": true})] {
        let bom = run(&mut s, "assembly.bom", params);
        let (rows, conflicts) = rows_and_conflicts(&bom);
        assert_eq!(rows.iter().filter(|(number, _, _)| number == "GROUP").count(), 2, "{bom}");
        assert_eq!(conflicts.len(), 1, "{bom}");
        assert_eq!(conflicts[0]["differs"], json!(["bom_type"]), "{bom}");
        assert!(near(bom["total_mass_g"].as_f64().unwrap_or(f64::NAN), mass), "{mass} {bom}");
    }
}

#[test]
fn a_purchased_part_keeps_what_is_placed_inside_it_out_of_the_list() {
    let mut s = bolts();
    // Each inserted bolt is a definition of its own; buy them all.
    let bolts = run(&mut s, "assembly.bom", json!({}))["rows"][0]["components"].clone();
    assert_eq!(bolts.as_array().map(Vec::len), Some(3));
    for bolt in bolts.as_array().unwrap() {
        run(&mut s, "component.metadata.set", json!({"component": bolt, "bom_type": "purchased"}));
    }
    // The washers and nuts placed inside two of them are no longer listed.
    let plain = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&plain), [row("ISO 4017 M6x30", "purchased", 3)], "{plain}");
    assert_eq!(plain["total_occurrences"], 3);
    // Folding has nothing to fold: a purchased part is one row already.
    let folded = run(&mut s, "assembly.bom", json!({"group_children": true}));
    assert_eq!(typed(&folded), [row("ISO 4017 M6x30", "purchased", 3)]);
    assert!(folded["rows"][0].get("children").is_none(), "{folded}");
    // One bolt bought and two made gives two rows for the one part number.
    run(&mut s, "component.metadata.set", json!({"component": bolts[0], "bom_type": null}));
    run(&mut s, "component.metadata.set", json!({"component": bolts[1], "bom_type": null}));
    let mixed = typed(&run(&mut s, "assembly.bom", json!({})));
    assert!(mixed.contains(&row("ISO 4017 M6x30", "normal", 2)) && mixed.contains(&row("ISO 4017 M6x30", "purchased", 1)), "{mixed:?}");
}

#[test]
fn a_bom_type_is_one_undo_step_survives_save_and_open_and_evaluates_nothing() {
    let dir = scratch("bom-type");
    let mut s = machine();
    let undo = s.undo.len();
    s.evaluations = 0;
    let r = run(&mut s, "component.metadata.set", json!({"component": "Gearbox", "bom_type": "inseparable"}));
    assert_eq!(r["changed"], json!(["bom_type"]));
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.evaluations, 0, "a part property changes no geometry");
    for (file, format) in [("machine.json", "json"), ("machine.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        assert_eq!(run(&mut back, "component.metadata", json!({"component": "Gearbox"}))["bom_type"], "inseparable", "{format}");
        assert_eq!(typed(&run(&mut back, "assembly.bom", json!({}))), typed(&run(&mut s, "assembly.bom", json!({}))), "{format}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Gearbox"}))["bom_type"], "normal");
    // Through `values` too, and the same word again changes nothing.
    run(&mut s, "component.metadata.set", json!({"component": "Gearbox", "values": {"bom_type": "phantom"}}));
    let again = run(&mut s, "component.metadata.set", json!({"component": "Gearbox", "bom_type": "phantom"}));
    assert_eq!(again["changed"], json!([]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A small shop assembly: plates placed three times, a hinge placed twice holding a pin, a
/// purchased bolt, a washer, and a bracket that reuses the plate's part number by mistake. Plate
/// Aluminum, pin Stainless Steel, washer Steel; the bolt and the bracket have no material.
fn shop_assembly() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 3, "body_name": "PlateBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Hinge", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Pin", "parent": "Hinge"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 30, "body_name": "PinBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "Plate", "translate": [50, 0, 0]}));
    run(&mut s, "occurrence.copy", json!({"component": "Plate", "translate": [100, 0, 0]}));
    run(&mut s, "occurrence.copy", json!({"component": "Hinge", "translate": [0, 50, 0]}));
    for (name, body, diameter, height) in [("Bolt", "BoltBody", 5, 20), ("Washer", "WasherBody", 10, 1)] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.cylinder", json!({"diameter": diameter, "height": height, "body_name": body}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BracketBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "part_number": "PL-100", "description": "Plate, 3 mm", "revision": "B"}));
    run(
        &mut s,
        "component.metadata.set",
        json!({"component": "Pin", "part_number": "PN-040", "description": "Pin 4 x 30", "properties": {"finish": "zinc"}}),
    );
    run(
        &mut s,
        "component.metadata.set",
        json!({"component": "Bolt", "part_number": "PN-2", "description": "Bolt M5 x 20", "bom_type": "purchased",
            "properties": {"vendor": "ACME Fasteners", "material": "A2-70"}}),
    );
    run(&mut s, "component.metadata.set", json!({"component": "Washer", "part_number": "PN-10", "description": "Washer M5"}));
    run(
        &mut s,
        "component.metadata.set",
        json!({"component": "Bracket", "part_number": "PL-100", "description": "Bracket, 10 mm cube", "revision": "A"}),
    );
    for (body, material) in [("PlateBody", "Aluminum"), ("PinBody", "Stainless Steel"), ("WasherBody", "Steel")] {
        run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
    }
    s
}

/// The rows' part numbers, definitions and counts, and the reply's conflicts.
fn rows_and_conflicts(r: &Value) -> (Vec<(String, String, u64)>, Vec<Value>) {
    (summary(r), r["conflicts"].as_array().cloned().unwrap_or_else(|| panic!("`conflicts` is always a list: {r}")))
}

fn id(s: &Session, name: &str) -> u64 {
    s.doc.find_component(name).unwrap()
}

/// #19: the bracket that reuses the plate's part number is a row of its own and a
/// conflict that says what differs, in the reply, the CSV and the JSON file.
#[test]
fn a_part_number_shared_by_different_parts_is_a_conflict_not_a_merge() {
    let mut s = shop_assembly();
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(
        rows,
        [
            ("PL-100".into(), "Bracket".into(), 1),
            ("PL-100".into(), "Plate".into(), 3),
            ("PN-2".into(), "Bolt".into(), 1),
            ("PN-10".into(), "Washer".into(), 1),
            ("PN-040".into(), "Pin".into(), 2)
        ],
        "{r}"
    );
    assert_eq!((r["rows"][0]["description"].as_str(), r["rows"][0]["revision"].as_str()), (Some("Bracket, 10 mm cube"), Some("A")));
    assert_eq!((r["rows"][1]["description"].as_str(), r["rows"][1]["revision"].as_str()), (Some("Plate, 3 mm"), Some("B")));
    assert_eq!(r["total_occurrences"], 8, "the same parts, counted apart");
    assert_eq!(
        conflicts,
        [json!({"part_number": "PL-100", "rows": [1, 2], "components": [id(&s, "Bracket"), id(&s, "Plate")],
            "differs": ["description", "revision", "material", "geometry"]})],
        "{r}"
    );

    // The CSV says which other rows share the number; the JSON file carries the conflicts.
    let dir = scratch("conflict");
    let csv = dir.join("bom.csv");
    run(&mut s, "assembly.bom", json!({"path": csv}));
    let table = csv_table(&std::fs::read_to_string(&csv).unwrap());
    let conflict = column(&table, "conflict");
    let line = |i: usize| (table[i][..6].to_vec(), table[i][conflict].clone());
    let cells = |c: [&str; 6]| c.map(String::from).to_vec();
    assert_eq!(line(1), (cells(["1", "PL-100", "Bracket, 10 mm cube", "A", "1", "Bracket"]), "2".into()));
    assert_eq!(line(2), (cells(["2", "PL-100", "Plate, 3 mm", "B", "3", "Plate"]), "1".into()));
    assert_eq!(line(3), (cells(["3", "PN-2", "Bolt M5 x 20", "", "1", "Bolt"]), String::new()));
    let json_path = dir.join("bom.json");
    run(&mut s, "assembly.bom", json!({"path": json_path}));
    let back: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(back["conflicts"], r["conflicts"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #19: placements of one definition, definitions linked to one file, and an unlinked part
/// built the same way with the same properties are one part: one row, no conflict. Parts linked to
/// one file stay one row even after one of them is changed here.
#[test]
fn parts_linked_to_one_file_and_an_identical_unlinked_part_share_a_row() {
    let dir = scratch("linked-plate");
    let source = dir.join("plate.sc");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut part, "document.metadata.set", json!({"values": {"part_number": "PL-100", "description": "Plate, 3 mm", "revision": "B"}}));
    run(&mut part, "file.save", json!({"path": source}));

    let mut s = Session::default();
    // Two definitions linked to the file, the second placed twice: three plates.
    let first = run(&mut s, "component.insert_design", json!({"path": source, "name": "PlateA", "reuse": false}))["component"].as_u64().unwrap();
    let second =
        run(&mut s, "component.insert_design", json!({"path": source, "name": "PlateB", "reuse": false, "translate": [50, 0, 0]}))["component"]
            .as_u64()
            .unwrap();
    assert_ne!(first, second, "two definitions linked to one file");
    run(&mut s, "occurrence.copy", json!({"component": second, "translate": [100, 0, 0]}));
    // The same plate built here, not linked, with the same part properties.
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "PlateCopy"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "PlateCopy", "part_number": "PL-100", "description": "Plate, 3 mm", "revision": "B"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("PL-100", 4)], "{r}");
    assert_eq!(r["rows"][0]["components"].as_array().map(Vec::len), Some(3), "{r}");
    assert!(conflicts.is_empty(), "{r}");

    // The linked parts stay one part whatever is changed here; the unlinked one is compared.
    run(&mut s, "component.metadata.set", json!({"component": second, "description": "Plate, 3 mm, here"}));
    run(&mut s, "component.metadata.set", json!({"component": "PlateCopy", "revision": "C"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    let counts: Vec<(&str, u64)> = rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect();
    assert_eq!(counts, [("PL-100", 3), ("PL-100", 1)], "the linked plates and the copy: {r}");
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!(conflicts[0]["differs"], json!(["revision"]), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An L-shaped bracket, from `x` along X (`-1`: mirrored in the YZ plane), in a component of its own.
fn l_bracket(s: &mut Session, name: &str, x: f64) {
    run(s, "component.create", json!({"name": name}));
    let corner = |length: f64| if x < 0.0 { -length } else { 0.0 };
    run(s, "solid.box", json!({"length": 30, "width": 10, "height": 3, "corner": [corner(30.0), 0, 0]}));
    run(s, "solid.box", json!({"length": 3, "width": 10, "height": 20, "corner": [corner(3.0), 0, 0], "operation": "join"}));
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.metadata.set", json!({"component": name, "part_number": "BR-1", "description": "Bracket"}));
}

/// #19: a bracket and its mirror image measure the same volume and area, but their centres of
/// mass are on either side of the mirror: two rows and a conflict in geometry.
#[test]
fn a_part_and_its_mirror_image_sharing_a_part_number_are_a_conflict() {
    let mut s = Session::default();
    l_bracket(&mut s, "BracketL", 1.0);
    l_bracket(&mut s, "BracketR", -1.0);
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows, [("BR-1".into(), "BracketL".into(), 1), ("BR-1".into(), "BracketR".into(), 1)], "{r}");
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!(conflicts[0]["differs"], json!(["geometry"]), "{r}");
    assert_eq!(conflicts[0]["rows"], json!([1, 2]));
}

/// #19: two different subassemblies with one part number and one description, neither with bodies
/// of its own, are compared on everything placed below them: at the top level they are two rows
/// and a conflict in geometry, not one row that counts the first one's contents twice.
#[test]
fn different_subassemblies_sharing_a_part_number_are_a_conflict_in_geometry() {
    let mut s = Session::default();
    for (group, part, length) in [("GroupA", "PartA", 10), ("GroupB", "PartB", 30)] {
        run(&mut s, "component.create", json!({"name": group, "activate": false}));
        run(&mut s, "component.create", json!({"name": part, "parent": group}));
        run(&mut s, "solid.box", json!({"length": length, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": group, "part_number": "GB-1", "description": "Gear group"}));
    }
    let r = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows, [("GB-1".into(), "GroupA".into(), 1), ("GB-1".into(), "GroupB".into(), 1)], "{r}");
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!(conflicts[0]["differs"], json!(["geometry"]), "{r}");
    assert_eq!(conflicts[0]["rows"], json!([1, 2]), "{r}");
    // Each row weighs its own contents, so the total is the design's mass.
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    let r = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    let mass = design_mass(&mut s);
    assert!(near(r["total_mass_g"].as_f64().unwrap_or(f64::NAN), mass), "the design's mass {mass}: {r}");
}

/// `levels: top`: two subassemblies with one part number, alike but for the part properties of the
/// screw each holds (its part number, description, revision, finish, process or a free property),
/// are two rows and a conflict in their contents; alike in every way, they are one row.
#[test]
fn subassemblies_whose_parts_differ_only_in_part_properties_are_a_conflict() {
    let mut s = Session::default();
    for (group, screw) in [("GroupA", "ScrewA"), ("GroupB", "ScrewB")] {
        run(&mut s, "component.create", json!({"name": group, "activate": false}));
        run(&mut s, "component.create", json!({"name": screw, "parent": group}));
        run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 12}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": group, "part_number": "ASM-1", "description": "Screw set"}));
        run(&mut s, "component.metadata.set", json!({"component": screw, "part_number": "SCR-ZN", "description": "Screw M4", "finish": "zinc"}));
    }
    let top = |s: &mut Session| rows_and_conflicts(&run(s, "assembly.bom", json!({"levels": "top"})));
    let (rows, conflicts) = top(&mut s);
    assert_eq!(rows, [("ASM-1".into(), "GroupA; GroupB".into(), 2)]);
    assert!(conflicts.is_empty());
    for change in [
        json!({"part_number": "SCR-SS", "finish": "passivated"}),
        json!({"part_number": "SCR-SS"}),
        json!({"description": "Screw M4, stainless"}),
        json!({"revision": "B"}),
        json!({"finish": "passivated"}),
        json!({"process": "rolled"}),
        json!({"properties": {"coating": "wax"}}),
    ] {
        let mut p = change.clone();
        p["component"] = json!("ScrewB");
        run(&mut s, "component.metadata.set", p);
        let (rows, conflicts) = top(&mut s);
        assert_eq!(rows, [("ASM-1".into(), "GroupA".into(), 1), ("ASM-1".into(), "GroupB".into(), 1)], "{change}");
        assert_eq!(conflicts.len(), 1, "{change}");
        assert_eq!(conflicts[0]["differs"], json!(["contents"]), "{change}: {conflicts:?}");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// #19: two otherwise identical parts with one part number, one bought and one made, are two rows
/// (a bought part is not a made one) and a conflict in their bill of materials type: one part
/// number on two rows is never silent.
#[test]
fn one_part_number_bought_and_made_is_a_conflict_in_bom_type() {
    let mut s = Session::default();
    for name in ["BoughtX", "MadeX"] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": "X", "description": "Block"}));
    }
    set_type(&mut s, "BoughtX", "purchased");
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&r), [row("X", "purchased", 1), row("X", "normal", 1)], "{r}");
    let (_, conflicts) = rows_and_conflicts(&r);
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!(conflicts[0]["differs"], json!(["bom_type"]), "{r}");
    assert_eq!(conflicts[0]["rows"], json!([1, 2]), "{r}");
    assert_eq!(conflicts[0]["components"], json!([id(&s, "BoughtX"), id(&s, "MadeX")]), "{r}");
    // Grouped by definition, the same part on two rows is what was asked for: no conflict.
    set_type(&mut s, "BoughtX", "normal");
    let r = run(&mut s, "assembly.bom", json!({"group_by": ["definition"]}));
    assert_eq!(typed(&r), [row("X", "normal", 1), row("X", "normal", 1)], "{r}");
    assert!(rows_and_conflicts(&r).1.is_empty(), "{r}");
}

/// #19: two unlinked parts with the same geometry and every property the same are one row;
/// a different finish on one of them makes two rows and a conflict in finish.
#[test]
fn identical_parts_share_a_row_until_their_finish_differs() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Spacer"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 12}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "component.metadata.set",
        json!({"component": "Spacer", "part_number": "SP-8", "description": "Spacer 8 x 12", "finish": "anodised"}),
    );
    run(&mut s, "component.paste_new", json!({"component": "Spacer", "translate": [20, 0, 0]}));
    assert_eq!(s.doc.components.len(), 2, "an independent copy is a definition of its own");
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("SP-8", 2)], "{r}");
    assert!(conflicts.is_empty(), "{r}");

    let copy = s.doc.components.iter().map(|c| c.id).max().unwrap();
    run(&mut s, "component.metadata.set", json!({"component": copy, "finish": "black oxide"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("SP-8", 1), ("SP-8", 1)], "{r}");
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!(conflicts[0]["differs"], json!(["finish"]), "{r}");
    let finishes: Vec<&str> = r["rows"].as_array().unwrap().iter().filter_map(|row| row["finish"].as_str()).collect();
    assert_eq!(finishes.len(), 2, "each row says its own finish: {r}");
    assert!(finishes.contains(&"anodised") && finishes.contains(&"black oxide"), "{r}");
}

/// #19: a size of socket head cap screw inserted twice is one row of two, without a conflict.
#[test]
fn two_inserted_screws_of_one_size_are_one_row() {
    let mut s = Session::default();
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20}));
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [30, 0, 0]}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("ISO 4762 M5x20", 2)], "{r}");
    assert_eq!(r["rows"][0]["components"].as_array().map(Vec::len), Some(2));
    assert!(conflicts.is_empty(), "{r}");
}

/// #19's standard-part rule on its own: one size of a standard part is one row even when the two
/// definitions no longer have the same properties, so the geometry rule could not have merged them.
#[test]
fn standard_parts_of_one_size_share_a_row_even_when_their_properties_differ() {
    let mut s = Session::default();
    let a = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20}))["component"].as_u64().unwrap();
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [30, 0, 0]}));
    run(&mut s, "component.metadata.set", json!({"component": a, "description": "Cap screw, A2", "properties": {"vendor": "ACME"}}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("ISO 4762 M5x20", 2)], "{r}");
    assert!(conflicts.is_empty(), "{r}");
    // Another length is another part: its own number, its own row.
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 25, "point": [60, 0, 0]}));
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(rows_and_conflicts(&r).0.len(), 2, "{r}");
}

/// #20: a design that is one part, with its own part number, is one row from the
/// design's own properties.
#[test]
fn a_single_part_design_is_one_row_from_its_own_properties() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 4, "body_name": "Bracket"}));
    run(&mut s, "document.metadata.set", json!({"values": {"part_number": "BR-001", "revision": "A", "description": "Bracket, 4 mm"}}));
    run(&mut s, "material.assign", json!({"bodies": ["Bracket"], "material": "Steel"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{r}");
    let row = &rows[0];
    assert_eq!((row["part_number"].as_str(), row["count"].as_u64()), (Some("BR-001"), Some(1)), "{r}");
    assert_eq!((row["description"].as_str(), row["revision"].as_str()), (Some("Bracket, 4 mm"), Some("A")));
    assert_eq!(row["definition"].as_str(), Some(s.doc.name.as_str()), "the design's name");
    assert_eq!(row["components"], json!([0]), "the design's own bodies are the root's");
    assert_eq!(row["bom_type"], "normal");
    assert_eq!(r["total_occurrences"], 1);
    assert!(r["conflicts"].as_array().is_some_and(Vec::is_empty), "{r}");
    // Its finish and process are the design's.
    run(&mut s, "document.metadata.set", json!({"values": {"finish": "powder coat, RAL 9005", "process": "laser cut"}}));
    let row = run(&mut s, "assembly.bom", json!({}))["rows"][0].clone();
    assert_eq!((row["finish"].as_str(), row["process"].as_str()), (Some("powder coat, RAL 9005"), Some("laser cut")), "{row}");
}

/// #20: the design's own bodies are one row beside its components' rows; without a part
/// number the row is named after the design and its part number is empty. A component's own bill of
/// materials has no such row.
#[test]
fn the_designs_own_bodies_are_a_row_beside_its_components() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 5, "body_name": "Base"}));
    for (name, x) in [("Post", 0), ("Cap", 20)] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 0, 5]}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    run(&mut s, "component.metadata.set", json!({"component": "Post", "part_number": "PO-1"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{r}");
    let design = s.doc.name.clone();
    let root: Vec<&Value> = rows.iter().filter(|row| row["components"] == json!([0])).collect();
    assert_eq!(root.len(), 1, "{r}");
    assert_eq!(
        (root[0]["part_number"].as_str(), root[0]["definition"].as_str(), root[0]["count"].as_u64()),
        (Some(""), Some(design.as_str()), Some(1))
    );
    assert_eq!(r["total_occurrences"], 3);
    assert_eq!(summary(&run(&mut s, "assembly.bom", json!({"levels": "top"}))).len(), 3, "at the top level too");
    assert_eq!(summary(&run(&mut s, "assembly.bom", json!({"component": "Post"}))).len(), 0, "a component lists what it holds");
}

/// #20: finish and process are part properties of the design and of each component, set and read
/// like the part number, and each row carries them.
#[test]
fn finish_and_process_are_part_properties_of_the_design_and_of_each_component() {
    let mut s = assembly();
    let r = run(&mut s, "component.metadata.set", json!({"component": "Plate", "finish": "anodised, clear", "process": "CNC milling"}));
    assert_eq!(r["changed"], json!(["process", "finish"]), "in the bill of materials' column order: {r}");
    let plate = run(&mut s, "component.metadata", json!({"component": "Plate"}));
    assert_eq!((plate["finish"].as_str(), plate["process"].as_str()), (Some("anodised, clear"), Some("CNC milling")), "{plate}");
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!((r["rows"][0]["finish"].as_str(), r["rows"][0]["process"].as_str()), (Some("anodised, clear"), Some("CNC milling")), "{r}");
    assert_eq!(
        (r["rows"][1]["finish"].as_str(), r["rows"][1]["process"].as_str()),
        (Some("zinc"), Some("")),
        "an empty fixed finish reads the free property of that name (#22): {r}"
    );
    assert_eq!(r["rows"][1]["properties"], json!({"finish": "zinc"}), "which stays a free property: {r}");
    run(&mut s, "document.metadata.set", json!({"values": {"finish": "none", "process": "assembly"}}));
    let design = run(&mut s, "document.metadata", json!({}));
    assert_eq!((design["properties"]["finish"].as_str(), design["properties"]["process"].as_str()), (Some("none"), Some("assembly")), "{design}");
    assert!(s.execute("component.metadata.set", &json!({"component": "Plate", "finish": 7})).is_err(), "text only");
}

/// #20: finish and process, a component's and the design's, survive save and open in both formats,
/// and the reopened bill of materials carries them.
#[test]
fn finish_and_process_survive_save_and_open() {
    let dir = scratch("finish-roundtrip");
    let mut s = assembly();
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "finish": "anodised, clear", "process": "CNC milling"}));
    run(&mut s, "document.metadata.set", json!({"values": {"finish": "none", "process": "assembly"}}));
    for (file, format) in [("finish.json", "json"), ("finish.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        let plate = run(&mut back, "component.metadata", json!({"component": "Plate"}));
        assert_eq!((plate["finish"].as_str(), plate["process"].as_str()), (Some("anodised, clear"), Some("CNC milling")), "{format}: {plate}");
        let design = run(&mut back, "document.metadata", json!({}));
        let kept = (design["properties"]["finish"].as_str(), design["properties"]["process"].as_str());
        assert_eq!(kept, (Some("none"), Some("assembly")), "{format}: {design}");
        let r = run(&mut back, "assembly.bom", json!({}));
        let plate = row_of(&r, "Plate");
        assert_eq!((plate["finish"].as_str(), plate["process"].as_str()), (Some("anodised, clear"), Some("CNC milling")), "{format}: {r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hostile_bom_types_are_refused_without_a_change() {
    let mut s = machine();
    let undo = s.undo.len();
    for p in [
        json!({"component": "Gearbox", "bom_type": "virtual"}),
        json!({"component": "Gearbox", "bom_type": "Phantom"}),
        json!({"component": "Gearbox", "bom_type": 3}),
        json!({"component": "Gearbox", "bom_type": ["phantom"]}),
        json!({"component": "Gearbox", "bom_type": "x".repeat(5000)}),
        json!({"component": "Gearbox", "values": {"bom_type": "phantom\u{7}"}}),
        json!({"component": 0, "bom_type": "phantom"}),
        json!({"component": "Gearbox", "part_number": "GB-2", "bom_type": "nope"}),
    ] {
        assert!(s.execute("component.metadata.set", &p).is_err(), "{p}");
    }
    assert!(s.execute("document.metadata.set", &json!({"key": "bom_type", "value": "phantom"})).is_err(), "not a design property");
    assert!(s.execute("document.metadata.set", &json!({"values": {"bom_type": "purchased"}})).is_err());
    assert_eq!(s.undo.len(), undo, "nothing changed");
    let gb = run(&mut s, "component.metadata", json!({"component": "Gearbox"}));
    assert_eq!((gb["part_number"].as_str(), gb["bom_type"].as_str()), (Some("GB-1"), Some("normal")), "all or nothing");
    // A word another build wrote is kept and reads as normal.
    let id = s.doc.find_component("Gearbox").unwrap();
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id) {
        c.metadata.0.insert("bom_type".into(), json!("kit"));
    }
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Gearbox"}))["bom_type"], "normal");
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("GB-1", "normal", 1), row("PL-1", "normal", 1)]);
}

/// A CSV file's lines and fields, every field quoted as the bill of materials writes them (a
/// doubled quote is one quote), after its byte order mark.
fn csv_table(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut table = Vec::new();
    for line in text.lines() {
        let mut fields = Vec::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            assert_eq!(c, '"', "every field is quoted: {line}");
            let mut field = String::new();
            loop {
                match chars.next() {
                    Some('"') if chars.peek() == Some(&'"') => {
                        chars.next();
                        field.push('"');
                    }
                    Some('"') => break,
                    Some(c) => field.push(c),
                    None => panic!("an open quote: {line}"),
                }
            }
            fields.push(field);
            assert!(matches!(chars.next(), None | Some(',')), "fields are separated by commas: {line}");
        }
        table.push(fields);
    }
    table
}

/// The index of the column named `name` in a CSV table's first line.
fn column(table: &[Vec<String>], name: &str) -> usize {
    table[0].iter().position(|h| h == name).unwrap_or_else(|| panic!("no column `{name}`: {:?}", table[0]))
}

/// The reply's row for the component named `definition`.
fn row_of<'a>(r: &'a Value, definition: &str) -> &'a Value {
    r["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["definition"] == definition))
        .unwrap_or_else(|| panic!("no row {definition}: {r}"))
}

/// Each warning's code, rows, components and bodies.
fn warnings(r: &Value) -> Vec<(String, Vec<u64>, Vec<u64>, Vec<String>)> {
    let list = |w: &Value, k: &str| w[k].as_array().unwrap_or_else(|| panic!("`{k}` is a list: {w}")).clone();
    r["warnings"]
        .as_array()
        .unwrap_or_else(|| panic!("`warnings` is always a list: {r}"))
        .iter()
        .map(|w| {
            (
                w["code"].as_str().unwrap().to_string(),
                list(w, "rows").iter().map(|v| v.as_u64().unwrap()).collect(),
                list(w, "components").iter().map(|v| v.as_u64().unwrap()).collect(),
                list(w, "bodies").iter().map(|v| v.as_str().unwrap().to_string()).collect(),
            )
        })
        .collect()
}

/// What one body weighs, as `inspect.measure` says.
fn body_mass(s: &mut Session, body: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({"bodies": [body]}));
    m["total"]["mass_g"].as_f64().unwrap_or_else(|| panic!("{body} has a mass: {m}"))
}

/// The design's mass, as the root's `component.properties` says.
fn design_mass(s: &mut Session) -> f64 {
    let p = run(s, "component.properties", json!({"component": "root"}));
    p["total"]["mass_g"].as_f64().unwrap_or_else(|| panic!("the design has a mass: {p}"))
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()))
}

/// The names of the bodies of the component named `name`.
fn bodies_of(s: &Session, name: &str) -> Vec<String> {
    let c = id(s, name);
    let st = s.model.state();
    st.bodies.iter().filter(|b| s.doc.model_body_component(b) == c).map(|b| b.name.clone()).collect()
}

/// #22: a bought part (purchased, or a size of a library standard part) is `buy`, any other row
/// `make`, and every row counts in each (`EA`).
#[test]
fn bought_and_standard_parts_are_buy_and_every_row_counts_in_each() {
    let mut s = Session::default();
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20}));
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [30, 0, 0]}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let screws = &r["rows"][0];
    assert_eq!(
        (screws["part_number"].as_str(), screws["count"].as_u64(), screws["make_or_buy"].as_str(), screws["unit"].as_str()),
        (Some("ISO 4762 M5x20"), Some(2), Some("buy"), Some("EA")),
        "a standard part is bought: {r}"
    );
    assert_eq!(screws["bom_type"], "normal", "without being marked purchased: {r}");

    let mut s = shop_assembly();
    let r = run(&mut s, "assembly.bom", json!({}));
    for (definition, make_or_buy) in [("Bracket", "make"), ("Plate", "make"), ("Bolt", "buy"), ("Washer", "make"), ("Pin", "make")] {
        let row = row_of(&r, definition);
        assert_eq!((row["make_or_buy"].as_str(), row["unit"].as_str()), (Some(make_or_buy), Some("EA")), "{definition}: {row}");
    }
}

/// #22: a design that is one part with a built-in material lists that material, generic because
/// a built-in material has no grade, and weighs it as measured.
#[test]
fn a_single_part_design_with_a_library_material_is_generic() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 4, "body_name": "Bracket"}));
    run(&mut s, "document.metadata.set", json!({"values": {"part_number": "BR-001", "revision": "A", "description": "Bracket, 4 mm"}}));
    run(&mut s, "material.assign", json!({"bodies": ["Bracket"], "material": "Steel"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let row = &r["rows"][0];
    assert_eq!(
        (row["part_number"].as_str(), row["material"].as_str(), row["material_status"].as_str(), row["grade_source"].as_str()),
        (Some("BR-001"), Some("Steel"), Some("generic"), Some("")),
        "{r}"
    );
    assert_eq!((row["mass_status"].as_str(), row["thickness_mm"].as_str(), &row["files"]), (Some("measured"), Some(""), &json!([])), "{r}");
    let mass = design_mass(&mut s);
    assert!(near(row["mass_g"].as_f64().unwrap_or(f64::NAN), mass), "the design's mass {mass}: {r}");
    assert!(near(mass, 60.0 * 30.0 * 4.0 * 7.85 / 1000.0), "Steel at 7.85 g/cm³: {mass}");
    assert!(near(r["total_mass_g"].as_f64().unwrap_or(f64::NAN), mass) && near(r["known_mass_g"].as_f64().unwrap_or(f64::NAN), mass), "{r}");
    assert_eq!(r["unknown_mass_rows"], json!([]), "{r}");
}

/// #22 with #21: a row with a body without a material has an unknown mass, and the totals say what
/// is known: no total, the known part (three plates, two pins and the washer) and the unknown
/// rows (the bracket and the bolt). With the old behaviour those two are assumed at the default
/// density and the total is the design's mass.
#[test]
fn rows_without_a_material_have_unknown_mass_and_the_totals_say_what_is_known() {
    let mut s = shop_assembly();
    let (plate, pin, washer) = (body_mass(&mut s, "PlateBody"), body_mass(&mut s, "PinBody"), body_mass(&mut s, "WasherBody"));
    let r = run(&mut s, "assembly.bom", json!({}));
    for definition in ["Bracket", "Bolt"] {
        let row = row_of(&r, definition);
        assert_eq!((&row["mass_g"], row["mass_status"].as_str()), (&Value::Null, Some("unknown")), "{definition}: {row}");
    }
    for (definition, mass) in [("Plate", plate), ("Pin", pin), ("Washer", washer)] {
        let row = row_of(&r, definition);
        assert_eq!(row["mass_status"], "measured", "{definition}: {row}");
        assert!(near(row["mass_g"].as_f64().unwrap_or(f64::NAN), mass), "{definition}, one unit {mass}: {row}");
    }
    assert!(r["total_mass_g"].is_null(), "no total when a row is unknown: {r}");
    let known = 3.0 * plate + 2.0 * pin + washer;
    assert!(near(r["known_mass_g"].as_f64().unwrap_or(f64::NAN), known), "plates, pins and washer {known}: {r}");
    let items = |names: &[&str]| -> Value { json!(names.iter().map(|n| row_of(&r, n)["item"].clone()).collect::<Vec<_>>()) };
    assert_eq!(r["unknown_mass_rows"], items(&["Bracket", "Bolt"]), "{r}");
    assert_eq!(r["unknown_mass_rows"], json!([1, 3]));

    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    let r = run(&mut s, "assembly.bom", json!({}));
    for (definition, volume) in [("Bracket", 1000.0), ("Bolt", std::f64::consts::PI * 2.5 * 2.5 * 20.0)] {
        let row = row_of(&r, definition);
        assert_eq!(row["mass_status"], "assumed", "{definition}: {row}");
        let assumed = volume * solidcraft_doc::DEFAULT_DENSITY / 1000.0;
        assert!((row["mass_g"].as_f64().unwrap_or(f64::NAN) - assumed).abs() < 1e-3 * assumed, "{definition} {assumed}: {row}");
    }
    let mass = design_mass(&mut s);
    assert!(near(r["total_mass_g"].as_f64().unwrap_or(f64::NAN), mass), "the design's mass {mass}: {r}");
    assert!(near(r["known_mass_g"].as_f64().unwrap_or(f64::NAN), mass), "{r}");
    assert_eq!(r["unknown_mass_rows"], json!([]), "{r}");
}

/// #22: a row that stands for a whole subassembly (at the top level, a folded numbered part, a
/// bought or an inseparable one) weighs every body below it and is known as well as its least
/// known body; a row without bodies is not applicable and stays out of the totals. However the
/// list is cut, its total is the design's mass, a phantom's own bodies included: they count where
/// the phantom is placed, here in the design's own row.
#[test]
fn a_subassembly_row_weighs_everything_below_it_and_the_total_does_not_depend_on_the_cut() {
    let mut s = machine();
    let (plate, shaft, bearing) = (bodies_of(&s, "Plate"), bodies_of(&s, "Shaft"), bodies_of(&s, "Bearing"));
    assert_eq!((plate.len(), shaft.len(), bearing.len()), (1, 1, 1));
    run(&mut s, "material.assign", json!({"bodies": plate, "material": "Aluminum"}));
    run(&mut s, "material.assign", json!({"bodies": shaft, "material": "Steel"}));
    // The bearing has no material: the gearbox holding it is unknown at the top level.
    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    let gearbox = row_of(&top, "Gearbox");
    assert_eq!(
        (&gearbox["mass_g"], gearbox["mass_status"].as_str(), gearbox["material"].as_str(), gearbox["material_status"].as_str()),
        (&Value::Null, Some("unknown"), Some("Steel"), Some("mixed")),
        "{top}"
    );
    assert_eq!(top["unknown_mass_rows"], json!([gearbox["item"]]), "{top}");
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(
        (row_of(&flat, "Shaft")["mass_status"].as_str(), row_of(&flat, "Bearing")["mass_status"].as_str()),
        (Some("measured"), Some("unknown"))
    );

    // Weighed the old way, the gearbox is assumed and weighs its shaft and bearing.
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    let (shaft_mass, bearing_mass) = (body_mass(&mut s, &shaft[0]), body_mass(&mut s, &bearing[0]));
    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    let gearbox = row_of(&top, "Gearbox");
    assert_eq!(gearbox["mass_status"], "assumed", "{top}");
    assert!(near(gearbox["mass_g"].as_f64().unwrap_or(f64::NAN), shaft_mass + bearing_mass), "{top}");

    // A row without bodies (a manual, say) is not applicable and adds nothing.
    run(&mut s, "component.create", json!({"name": "Manual", "activate": false}));
    run(&mut s, "component.metadata.set", json!({"component": "Manual", "part_number": "DOC-1"}));
    // The gearbox has a body of its own, a housing.
    let gearbox_id = id(&s, "Gearbox");
    run(&mut s, "component.activate", json!({"component": gearbox_id}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, -20], "body_name": "Housing"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    assert_eq!(bodies_of(&s, "Gearbox"), ["Housing"]);
    let housing = body_mass(&mut s, "Housing");
    let mass = design_mass(&mut s);
    let flat = run(&mut s, "assembly.bom", json!({}));
    let manual = row_of(&flat, "Manual");
    assert_eq!(
        (&manual["mass_g"], manual["mass_status"].as_str(), manual["material_status"].as_str()),
        (&Value::Null, Some("not_applicable"), Some("not_applicable")),
        "{flat}"
    );

    let cuts = [json!({}), json!({"levels": "top"}), json!({"group_children": true}), json!({"levels": "top", "group_by": ["definition"]})];
    for (gearbox_type, bearing_type) in
        [("normal", "normal"), ("purchased", "normal"), ("inseparable", "normal"), ("inseparable", "purchased"), ("phantom", "normal")]
    {
        set_type(&mut s, "Gearbox", gearbox_type);
        set_type(&mut s, "Bearing", bearing_type);
        for p in &cuts {
            let r = run(&mut s, "assembly.bom", p.clone());
            assert!(near(r["total_mass_g"].as_f64().unwrap_or(f64::NAN), mass), "gearbox {gearbox_type}, bearing {bearing_type}, {p}: {mass} {r}");
            assert_eq!(r["unknown_mass_rows"], json!([]), "{r}");
        }
    }
    // The phantom gearbox has no row; its housing is in the design's own row.
    for p in &cuts {
        let r = run(&mut s, "assembly.bom", p.clone());
        let design = r["rows"].as_array().and_then(|rows| rows.iter().find(|row| row["components"] == json!([0])));
        let design = design.unwrap_or_else(|| panic!("a row of the design's own bodies, {p}: {r}"));
        assert!(near(design["mass_g"].as_f64().unwrap_or(f64::NAN), housing), "the housing {housing}, {p}: {r}");
        assert!(r["rows"].as_array().unwrap().iter().all(|row| row["definition"] != "Gearbox"), "{p}: {r}");
    }
}

/// #22: a row lists its bodies' materials (`; ` between different ones, a subassembly's of every
/// body in it) and says whether every body has one: generic (built-in materials have no grade),
/// none, mixed, or not applicable without bodies.
#[test]
fn a_row_lists_its_materials_and_says_whether_every_body_has_one() {
    let mut s = Session::default();
    for (component, bodies) in [
        ("Two", &[("TwoA", Some("Steel")), ("TwoB", Some("Aluminum"))][..]),
        ("Half", &[("HalfA", Some("Steel")), ("HalfB", None)][..]),
        ("Bare", &[("BareA", None)][..]),
    ] {
        run(&mut s, "component.create", json!({"name": component}));
        for (i, (body, material)) in bodies.iter().enumerate() {
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20 * i, 0, 0], "body_name": body}));
            if let Some(material) = material {
                run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
            }
        }
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    run(&mut s, "component.create", json!({"name": "Label", "activate": false}));
    let r = run(&mut s, "assembly.bom", json!({}));
    for (definition, material, status) in
        [("Two", "Aluminum; Steel", "generic"), ("Half", "Steel", "mixed"), ("Bare", "", "none"), ("Label", "", "not_applicable")]
    {
        let row = row_of(&r, definition);
        assert_eq!((row["material"].as_str(), row["material_status"].as_str()), (Some(material), Some(status)), "{definition}: {row}");
        assert_eq!(row["grade_source"], "", "built-in materials have no grade: {row}");
    }

    // At the top level the hinge's row lists the material of the pin inside it.
    let mut s = shop_assembly();
    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    let hinge = row_of(&top, "Hinge");
    assert_eq!((hinge["material"].as_str(), hinge["material_status"].as_str()), (Some("Stainless Steel"), Some("generic")), "{top}");
}

/// #22: an open body (a construction surface) is not made and weighs nothing, so it counts toward
/// no row's material, as it counts toward no mass: a steel solid beside an open sheet without a
/// material is generic, not mixed; and a design whose own bodies are all open has no row for them
/// (which would want a finish and a process).
#[test]
fn open_bodies_count_toward_no_rows_material_and_make_no_row_of_the_design() {
    let mut s = Session::default();
    let open_sheet = |s: &mut Session, sketch: &str, x: f64, body: &str| {
        run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        run(s, "sketch.line", json!({"points": [[x, 0], [x + 10.0, 0]], "ids": ["l1"]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.extrude", json!({"sketch": sketch, "curves": ["l1"], "distance": 10, "body_name": body}));
    };
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BracketBody"}));
    open_sheet(&mut s, "Guide", 30.0, "Construction");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "material.assign", json!({"bodies": ["BracketBody"], "material": "Steel"}));
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "part_number": "BR-1"}));
    assert_eq!(bodies_of(&s, "Bracket"), ["BracketBody", "Construction"]);
    let r = run(&mut s, "assembly.bom", json!({}));
    let bracket = row_of(&r, "Bracket");
    assert_eq!(
        (bracket["material"].as_str(), bracket["material_status"].as_str(), bracket["mass_status"].as_str()),
        (Some("Steel"), Some("generic"), Some("measured")),
        "{r}"
    );
    let codes: Vec<String> = warnings(&r).into_iter().map(|(code, ..)| code).collect();
    assert!(!codes.iter().any(|c| c == "material_mixed" || c == "material_none"), "{r}");
    assert_eq!(r["rows"].as_array().map(Vec::len), Some(1), "{r}");

    // The design's own bodies, open only: no row.
    open_sheet(&mut s, "Datum", 60.0, "DatumSheet");
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(summary(&r), [("BR-1".into(), "Bracket".into(), 1)], "{r}");
}

/// #22: a sheet metal part's row says its sheet's thickness, a subassembly's the thicknesses of the
/// sheets in it (`; ` between different ones), and any other row nothing.
#[test]
fn sheet_metal_rows_say_the_sheets_thickness() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame", "activate": false}));
    for (name, body, t, x) in [("SideA", "SideABody", 2.0, 0.0), ("SideB", "SideBBody", 1.5, 200.0)] {
        run(&mut s, "component.create", json!({"name": name, "parent": "Frame"}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": t, "corner": [x, 0, 0], "body_name": body}));
        run(&mut s, "sheet.convert", json!({"body": body, "face": [x + 50.0, 30, t]}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 100, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let flat = run(&mut s, "assembly.bom", json!({}));
    for (definition, thickness) in [("SideA", "2"), ("SideB", "1.5"), ("Block", "")] {
        assert_eq!(row_of(&flat, definition)["thickness_mm"].as_str(), Some(thickness), "{definition}: {flat}");
    }
    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    assert_eq!(row_of(&top, "Frame")["thickness_mm"], "1.5; 2", "{top}");
}

/// #22: a row's finish and process are its fixed part properties; when one is empty, a free
/// property with that name fills it, and when both are set and differ the fixed one wins with a
/// warning.
#[test]
fn a_free_finish_or_process_fills_an_empty_fixed_one_and_a_different_one_is_warned_about() {
    let mut s = shop_assembly();
    let mismatches = |r: &Value| -> Vec<(String, Vec<u64>)> {
        warnings(r)
            .into_iter()
            .filter(|(code, ..)| code.ends_with("_property_mismatch") && code != "material_property_mismatch")
            .map(|(c, rows, ..)| (c, rows))
            .collect()
    };
    let r = run(&mut s, "assembly.bom", json!({}));
    let pin = row_of(&r, "Pin");
    assert_eq!((pin["finish"].as_str(), pin["process"].as_str()), (Some("zinc"), Some("")), "the free finish fills the empty one: {r}");
    assert!(mismatches(&r).is_empty(), "{r}");

    run(&mut s, "component.metadata.set", json!({"component": "Pin", "properties": {"process": "turning"}}));
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(row_of(&r, "Pin")["process"], "turning", "{r}");

    run(&mut s, "component.metadata.set", json!({"component": "Pin", "finish": "nickel", "process": "turning"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let pin = row_of(&r, "Pin");
    assert_eq!((pin["finish"].as_str(), pin["process"].as_str()), (Some("nickel"), Some("turning")), "the fixed ones win: {r}");
    let item = pin["item"].as_u64().unwrap();
    assert_eq!(mismatches(&r), [("finish_property_mismatch".to_string(), vec![item])], "the same process is no mismatch: {r}");

    run(&mut s, "component.metadata.set", json!({"component": "Pin", "process": "grinding"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(mismatches(&r), [("finish_property_mismatch".to_string(), vec![item]), ("process_property_mismatch".to_string(), vec![item])], "{r}");
}

/// #22: `warnings` names each problem once, by a fixed code, with its rows, their components and
/// the bodies concerned: the shared part number, the bracket and the bolt without a material and
/// so of unknown mass, the generic materials, the bolt's free property `material` that no body
/// has, and the made parts without a finish or a process. With the old behaviour the unknown
/// masses are assumed.
#[test]
fn warnings_name_the_rows_components_and_bodies_of_each_problem() {
    let mut s = shop_assembly();
    let r = run(&mut s, "assembly.bom", json!({}));
    let (bracket, plate, bolt, washer, pin) = (id(&s, "Bracket"), id(&s, "Plate"), id(&s, "Bolt"), id(&s, "Washer"), id(&s, "Pin"));
    let w = |code: &str, rows: &[u64], components: &[u64], bodies: &[&str]| {
        (code.to_string(), rows.to_vec(), components.to_vec(), bodies.iter().map(|b| b.to_string()).collect::<Vec<String>>())
    };
    let expected = |mass: &str| {
        vec![
            w("part_number_conflict", &[1, 2], &[bracket, plate], &[]),
            w("material_none", &[1, 3], &[bracket, bolt], &["BracketBody", "BoltBody"]),
            w("material_generic", &[2, 4, 5], &[plate, washer, pin], &["PlateBody", "WasherBody", "PinBody"]),
            w("material_property_mismatch", &[3], &[bolt], &["BoltBody"]),
            w("finish_missing", &[1, 2, 4], &[bracket, plate, washer], &[]),
            w("process_missing", &[1, 2, 4, 5], &[bracket, plate, washer, pin], &[]),
            w(mass, &[1, 3], &[bracket, bolt], &["BracketBody", "BoltBody"]),
        ]
    };
    assert_eq!(warnings(&r), expected("mass_unknown"), "{r}");
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    assert_eq!(warnings(&run(&mut s, "assembly.bom", json!({}))), expected("mass_assumed"));
}

/// A row lists each body's material by its grade when it has one (else by its name), says where
/// the grades came from (`library`: the reviewed grade library, `user`: typed in), and is `grade`
/// when every body's material has a grade, however many; one material without a grade makes it
/// `generic`. `material_generic` names the bodies whose material has no grade, and
/// `material_grade_unreviewed` the bodies whose grade was typed in.
#[test]
fn a_rows_material_is_its_grade_and_says_where_each_grade_came_from() {
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "Bracket alloy", "density_g_cm3": 2.70, "grade": "6082-T6"}));
    let parts: [(&str, &[(&str, &str)]); 5] = [
        ("Plate", &[("PlateA", "6061-T6"), ("PlateB", "6061-T6")]),
        ("Pin", &[("PinBody", "Steel")]),
        ("Bracket", &[("BracketBody", "Bracket alloy")]),
        ("Mixed", &[("MixedA", "6061-T6"), ("MixedB", "Bracket alloy")]),
        ("Half", &[("HalfA", "6061-T6"), ("HalfB", "Steel")]),
    ];
    for (k, (component, bodies)) in parts.iter().enumerate() {
        run(&mut s, "component.create", json!({"name": component}));
        for (i, (body, material)) in bodies.iter().enumerate() {
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20 * i, 20 * k, 0], "body_name": body}));
            run(&mut s, "material.assign", json!({"bodies": [body], "material": material, "acknowledge_reference": true}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let r = run(&mut s, "assembly.bom", json!({}));
    for (definition, material, source, status) in [
        ("Plate", "6061-T6", "library", "grade"),
        ("Pin", "Steel", "", "generic"),
        ("Bracket", "6082-T6", "user", "grade"),
        ("Mixed", "6061-T6; 6082-T6", "library; user", "grade"),
        ("Half", "6061-T6; Steel", "library", "generic"),
    ] {
        let row = row_of(&r, definition);
        assert_eq!(
            (row["material"].as_str(), row["grade_source"].as_str(), row["material_status"].as_str()),
            (Some(material), Some(source), Some(status)),
            "{definition}: {row}"
        );
    }
    // Each warning's rows, in item order, and the bodies concerned in that order.
    let expect = |concerned: &[(&str, &[&str])]| {
        let mut rows: Vec<(u64, Vec<String>)> = concerned
            .iter()
            .map(|(definition, bodies)| (row_of(&r, definition)["item"].as_u64().unwrap(), bodies.iter().map(|b| b.to_string()).collect()))
            .collect();
        rows.sort();
        Some((rows.iter().map(|(item, _)| *item).collect::<Vec<u64>>(), rows.into_iter().flat_map(|(_, b)| b).collect::<Vec<String>>()))
    };
    let found = warnings(&r);
    let of = |code: &str| found.iter().find(|w| w.0 == code).map(|(_, rows, _, bodies)| (rows.clone(), bodies.clone()));
    assert_eq!(of("material_generic"), expect(&[("Pin", &["PinBody"]), ("Half", &["HalfB"])]), "{r}");
    assert_eq!(of("material_grade_unreviewed"), expect(&[("Bracket", &["BracketBody"]), ("Mixed", &["MixedB"])]), "{r}");
    assert_eq!(of("material_process_mismatch"), None, "{r}");
}

/// A part whose material was made with `material.create` and a typed grade is listed by that
/// grade as the user's, `grade`, with a `material_grade_unreviewed` warning naming its row,
/// component and body; it is no longer `generic`.
#[test]
fn a_typed_grade_is_listed_as_the_users_and_warned_about_as_unreviewed() {
    let mut s = shop_assembly();
    run(&mut s, "material.create", json!({"name": "Plate alloy", "density_g_cm3": 2.70, "grade": "6082-T6"}));
    run(&mut s, "material.assign", json!({"bodies": ["PlateBody"], "material": "Plate alloy"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let plate = row_of(&r, "Plate");
    assert_eq!(
        (plate["material"].as_str(), plate["grade_source"].as_str(), plate["material_status"].as_str()),
        (Some("6082-T6"), Some("user"), Some("grade")),
        "{r}"
    );
    let item = plate["item"].as_u64().unwrap();
    let found = warnings(&r);
    let unreviewed: Vec<_> = found.iter().filter(|w| w.0 == "material_grade_unreviewed").cloned().collect();
    assert_eq!(unreviewed, [("material_grade_unreviewed".to_string(), vec![item], vec![id(&s, "Plate")], vec!["PlateBody".to_string()])], "{r}");
    assert!(found.iter().filter(|w| w.0 == "material_generic").all(|w| !w.1.contains(&item)), "{r}");
}

/// A library grade made by one process only (a laser-sintering powder) is warned about on a part
/// whose process, the part property or else the free property, is another one; its own process in
/// any case is no warning, and an empty process gives only `process_missing`. A grade for any
/// process is never warned about.
#[test]
fn a_grade_for_one_process_only_is_warned_about_on_a_part_made_another_way() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Housing"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "HousingBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Housing", "part_number": "HS-1", "process": "CNC", "finish": "原样"}));
    run(&mut s, "material.assign", json!({"bodies": ["HousingBody"], "material": "PA12", "acknowledge_reference": true}));
    let housing = id(&s, "Housing");
    let r = run(&mut s, "assembly.bom", json!({}));
    let row = &r["rows"][0];
    assert_eq!(
        (row["material"].as_str(), row["grade_source"].as_str(), row["material_status"].as_str(), row["process"].as_str()),
        (Some("PA12"), Some("library"), Some("grade"), Some("CNC")),
        "{r}"
    );
    let mismatch = || vec![("material_process_mismatch".to_string(), vec![1], vec![housing], vec!["HousingBody".to_string()])];
    assert_eq!(warnings(&r), mismatch(), "{r}");

    run(&mut s, "component.metadata.set", json!({"component": "Housing", "process": "sls"}));
    assert!(warnings(&run(&mut s, "assembly.bom", json!({}))).is_empty(), "its own process, in any case");

    // A free property fills the empty part property and is read the same way.
    run(&mut s, "component.metadata.set", json!({"component": "Housing", "process": "", "properties": {"process": "milling"}}));
    assert_eq!(warnings(&run(&mut s, "assembly.bom", json!({}))), mismatch());
    run(&mut s, "component.metadata.set", json!({"component": "Housing", "properties": {"process": "Selective Laser Sintering"}}));
    assert!(warnings(&run(&mut s, "assembly.bom", json!({}))).is_empty());

    // No process: only `process_missing`.
    run(&mut s, "component.metadata.set", json!({"component": "Housing", "properties": {"process": ""}}));
    assert_eq!(warnings(&run(&mut s, "assembly.bom", json!({}))), [("process_missing".to_string(), vec![1], vec![housing], vec![])]);

    run(&mut s, "component.metadata.set", json!({"component": "Housing", "process": "CNC"}));
    run(&mut s, "material.assign", json!({"bodies": ["HousingBody"], "material": "6061-T6", "acknowledge_reference": true}));
    assert!(warnings(&run(&mut s, "assembly.bom", json!({}))).is_empty(), "a grade for any process");
}

/// The free property `material` is compared with the grade of a material that has one and with
/// the material's name, in any case: either names it. Another grade is a mismatch.
#[test]
fn the_free_property_material_is_compared_with_the_grade_when_the_material_has_one() {
    let mut s = Session::default();
    run(&mut s, "material.create", json!({"name": "AlMg sheet", "density_g_cm3": 2.68, "grade": "5052-H32"}));
    for (component, body, material, x) in [("Panel", "PanelBody", "AlMg sheet", 0), ("Rod", "RodBody", "Steel", 50)] {
        run(&mut s, "component.create", json!({"name": component}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 2, "corner": [x, 0, 0], "body_name": body}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
    }
    let mismatched = |s: &mut Session| -> Vec<Vec<String>> {
        warnings(&run(s, "assembly.bom", json!({}))).into_iter().filter(|w| w.0 == "material_property_mismatch").map(|w| w.3).collect()
    };
    run(&mut s, "component.metadata.set", json!({"component": "Panel", "properties": {"material": "5052-h32"}}));
    run(&mut s, "component.metadata.set", json!({"component": "Rod", "properties": {"material": "steel"}}));
    assert!(mismatched(&mut s).is_empty());
    run(&mut s, "component.metadata.set", json!({"component": "Panel", "properties": {"material": "AlMg sheet"}}));
    assert!(mismatched(&mut s).is_empty(), "the material's own name names it too");
    run(&mut s, "component.metadata.set", json!({"component": "Panel", "properties": {"material": "5083-H111"}}));
    assert_eq!(mismatched(&mut s), [["PanelBody".to_string()]]);
}

/// #23: the CSV starts with a UTF-8 byte order mark (so a spreadsheet shows Chinese text), keeps
/// today's six columns first, then the other columns in a fixed order, then a `prop:` column per
/// free property, by name; lines end in LF and every field is quoted. The JSON file carries the
/// totals and warnings too.
#[test]
fn the_csv_starts_with_a_byte_order_mark_and_writes_every_column() {
    let dir = scratch("every-column");
    let mut s = shop_assembly();
    let path = dir.join("bom.csv");
    let r = run(&mut s, "assembly.bom", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.get(..3), Some(&[0xEF, 0xBB, 0xBF][..]), "a UTF-8 byte order mark");
    let text = std::str::from_utf8(&bytes[3..]).unwrap();
    assert!(!text.contains('\r'), "LF line endings");
    assert_eq!(
        text.lines().next(),
        Some(
            "\"item\",\"part_number\",\"description\",\"revision\",\"count\",\"definition\",\"unit\",\"make_or_buy\",\"process\",\"material\",\
             \"grade_source\",\"material_status\",\"thickness_mm\",\"finish\",\"mass_g\",\"mass_status\",\"bom_type\",\"conflict\",\"files\",\
             \"prop:finish\",\"prop:material\",\"prop:vendor\""
        ),
        "{text}"
    );
    let table = csv_table(text);
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(table.len(), 1 + rows.len(), "a line per row: {text}");
    let line = |definition: &str| table.iter().find(|l| l.get(5).is_some_and(|d| d == definition)).cloned().unwrap();
    let field = |l: &[String], name: &str| l[column(&table, name)].clone();
    for (i, l) in table.iter().skip(1).enumerate() {
        assert_eq!(l[0], (i + 1).to_string(), "in the reply's order: {text}");
    }
    let bolt = line("Bolt");
    for (name, value) in [
        ("make_or_buy", "buy"),
        ("unit", "EA"),
        ("bom_type", "purchased"),
        ("material", ""),
        ("material_status", "none"),
        ("mass_g", ""),
        ("mass_status", "unknown"),
        ("prop:material", "A2-70"),
        ("prop:vendor", "ACME Fasteners"),
        ("prop:finish", ""),
    ] {
        assert_eq!(field(&bolt, name), value, "the bolt's {name}: {text}");
    }
    let plate = line("Plate");
    let plate_mass = row_of(&r, "Plate")["mass_g"].to_string();
    for (name, value) in [
        ("make_or_buy", "make"),
        ("material", "Aluminum"),
        ("material_status", "generic"),
        ("mass_g", plate_mass.as_str()),
        ("mass_status", "measured"),
        ("conflict", "1"),
        ("grade_source", ""),
        ("thickness_mm", ""),
        ("files", ""),
    ] {
        assert_eq!(field(&plate, name), value, "the plate's {name}: {text}");
    }
    let pin = line("Pin");
    assert_eq!((field(&pin, "finish"), field(&pin, "prop:finish")), ("zinc".to_string(), "zinc".to_string()), "{text}");

    let json_path = dir.join("bom.json");
    run(&mut s, "assembly.bom", json!({"path": json_path}));
    let back: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    for k in ["rows", "total_mass_g", "known_mass_g", "unknown_mass_rows", "warnings", "conflicts"] {
        assert_eq!(back[k], r[k], "the JSON file's {k}");
    }
    assert!(back["total_mass_g"].is_null() && back["known_mass_g"].is_number(), "{back}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #23: part numbers sort with their digits read as numbers, so PN-2 comes before PN-10 and PN-040;
/// rows with one part number sort by name, then by id, as before, and rows without one come last.
#[test]
fn part_numbers_sort_with_their_digits_read_as_numbers() {
    let mut s = shop_assembly();
    let r = run(&mut s, "assembly.bom", json!({}));
    let order: Vec<(String, String, u64)> = r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["part_number"].as_str().unwrap().into(), row["definition"].as_str().unwrap().into(), row["item"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        order,
        [
            ("PL-100".into(), "Bracket".into(), 1),
            ("PL-100".into(), "Plate".into(), 2),
            ("PN-2".into(), "Bolt".into(), 3),
            ("PN-10".into(), "Washer".into(), 4),
            ("PN-040".into(), "Pin".into(), 5)
        ],
        "{r}"
    );

    // Digits anywhere, letters after them, leading zeros, runs longer than any integer, and
    // characters that are not digits sorting as before.
    let mut s = Session::default();
    let numbers = ["a1", "X100000000000000000000000", "A10", "", "B-1", "A2b", "A010", "X99999999999999999999999", "A2", "A2a", "A-5", "A5"];
    for (i, pn) in numbers.iter().enumerate() {
        let name = format!("C{i}");
        run(&mut s, "component.create", json!({"name": name, "activate": false}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": pn}));
    }
    let r = run(&mut s, "assembly.bom", json!({}));
    let sorted: Vec<&str> = r["rows"].as_array().unwrap().iter().map(|row| row["part_number"].as_str().unwrap()).collect();
    assert_eq!(
        sorted,
        ["A-5", "A2", "A2a", "A2b", "A5", "A010", "A10", "B-1", "X99999999999999999999999", "X100000000000000000000000", "a1", ""],
        "{r}"
    );
}

/// A part number only one definition has needs no comparing: nothing of that definition, nor of
/// the design's own bodies when the design has a number of its own, is measured to tell it apart.
#[test]
fn a_part_number_only_one_definition_has_is_not_measured_to_tell_it_apart() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 2}));
    let washer = run(&mut s, "component.create", json!({"name": "Washer"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"diameter": 10, "height": 1}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Washer", "part_number": "W-1"}));
    run(&mut s, "document.metadata.set", json!({"values": {"part_number": "ASM-1"}}));
    run(&mut s, "assembly.bom", json!({}));
    let ix = super::Index::new(&s);
    let mut parts = super::Parts::new(&s, &ix);
    let same = parts.identify([0, washer].into_iter());
    assert_eq!(same, [(0, 0), (washer, washer)].into_iter().collect());
    let measured: Vec<u64> = parts.facts.keys().chain(parts.shapes.keys()).chain(parts.contents.keys()).copied().collect();
    assert!(measured.is_empty(), "measured {measured:?}");
}

/// A window waiting for the bill of materials beside it can stop it, as it can Properties.
#[test]
fn a_watched_bill_of_materials_stops_when_cancelled() {
    use std::sync::Arc;
    let mut s = assembly();
    let progress = Arc::new(solidcraft_doc::progress::Progress::default());
    let r = solidcraft_doc::progress::watch(progress.clone(), || s.execute("assembly.bom", &json!({})));
    assert_eq!(r.unwrap()["rows"].as_array().map(Vec::len), Some(2));
    progress.cancel();
    let stopped = solidcraft_doc::progress::watch(progress, || s.execute("assembly.bom", &json!({})));
    assert!(stopped.is_err_and(|e| e.to_string().contains("cancelled")));
    assert_eq!(run(&mut s, "assembly.bom", json!({}))["rows"].as_array().map(Vec::len), Some(2), "unwatched, it runs");
}

/// A window that stops the bill of materials while it compares the rows that share a part number
/// stops it within a few hundred comparisons or, once all are compared, before it writes its file:
/// a file already at the path stays as it was.
#[test]
fn a_bill_of_materials_stopped_while_comparing_writes_nothing() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    };
    /// Cancels when the comparing reports having compared some pairs, but not all (`end` false),
    /// or all of them (`end` true); counts the reports after that.
    struct CancelAt {
        end: bool,
        cancelled: AtomicBool,
        after: AtomicUsize,
    }
    impl solidcraft_kernel::watch::Watch for CancelAt {
        fn cancelled(&self) -> bool {
            self.cancelled.load(Relaxed)
        }
        fn progress(&self, stage: &'static str, done: usize, total: usize) {
            if stage != "bom_conflicts" {
                return;
            }
            let reached = if self.end { done == total && total > 0 } else { done > 0 && done < total };
            if self.cancelled.load(Relaxed) {
                self.after.fetch_add(1, Relaxed);
            } else if reached {
                self.cancelled.store(true, Relaxed);
            }
        }
    }
    // Forty different plates with one part number: 780 pairs to compare.
    let mut s = Session::default();
    for i in 0..40 {
        let name = format!("Plate {i}");
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10 + i, "width": 10, "height": 2}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": "TBD"}));
    }
    let dir = scratch("stopped-while-comparing");
    let path = dir.join("bom.csv");
    for end in [false, true] {
        std::fs::write(&path, b"previous").unwrap();
        let watch = Arc::new(CancelAt { end, cancelled: AtomicBool::new(false), after: AtomicUsize::new(0) });
        let r = solidcraft_kernel::watch::watching(watch.clone(), || s.execute("assembly.bom", &json!({"path": path})));
        assert!(watch.cancelled.load(Relaxed), "the comparing said how far it was (end {end})");
        assert!(r.is_err_and(|e| e.to_string().contains("cancelled")), "a cancel is not ignored (end {end})");
        assert_eq!(watch.after.load(Relaxed), 0, "nothing more was compared (end {end})");
        assert_eq!(std::fs::read(&path).unwrap(), b"previous", "nothing was written (end {end})");
    }
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(1), "unwatched, it runs: {r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part whose two bodies follow its part material, from the grade library: the row's material
/// is 6061-T6 from the library, then 304, and what one weighs changes by 7.9 / 2.70.
#[test]
fn a_rows_material_is_its_parts_material_when_the_bodies_follow_it() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    for (body, x) in [("BracketA", 0), ("BracketB", 20)] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "part_number": "BR-7", "process": "CNC", "finish": "anodised"}));
    let mut weights = Vec::new();
    for grade in ["6061-T6", "304"] {
        run(&mut s, "component.material.set", json!({"component": "Bracket", "material": grade, "acknowledge_reference": true}));
        let r = run(&mut s, "assembly.bom", json!({}));
        let row = row_of(&r, "Bracket");
        assert_eq!(
            (row["material"].as_str(), row["grade_source"].as_str(), row["material_status"].as_str(), row["mass_status"].as_str()),
            (Some(grade), Some("library"), Some("grade"), Some("measured")),
            "{r}"
        );
        assert!(warnings(&r).is_empty(), "{r}");
        weights.push(row["mass_g"].as_f64().unwrap());
    }
    assert!(near(weights[0], 2.0 * 2.70) && near(weights[1] / weights[0], 7.9 / 2.70), "{weights:?}");
}

/// A free property `material` that is not the part material (A2-70 on a bolt whose part material
/// is 304) is warned about. `material.adopt_property` will not take A2-70 for 304: the grade
/// library has no A2-70, so it is refused with a way on, and nothing changes.
#[test]
fn a_free_material_that_is_not_the_part_material_is_warned_about_and_never_adopted_as_a_guess() {
    let mut s = shop_assembly();
    run(&mut s, "component.material.set", json!({"component": "Bolt", "material": "304", "acknowledge_reference": true}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let bolt = row_of(&r, "Bolt");
    assert_eq!((bolt["material"].as_str(), bolt["material_status"].as_str()), (Some("304"), Some("grade")), "{r}");
    let item = bolt["item"].as_u64().unwrap();
    let mismatch: Vec<_> = warnings(&r).into_iter().filter(|w| w.0 == "material_property_mismatch").collect();
    assert_eq!(mismatch, [("material_property_mismatch".to_string(), vec![item], vec![id(&s, "Bolt")], vec!["BoltBody".to_string()])], "{r}");

    let (doc, undo) = (s.doc.clone(), s.undo.len());
    for p in [json!({"component": "Bolt"}), json!({"component": "Bolt", "acknowledge_reference": true})] {
        let refused = s.execute("material.adopt_property", &p).unwrap_err().to_string();
        for says in ["A2-70", "material.create", "grade"] {
            assert!(refused.contains(says), "{p}: {refused}");
        }
    }
    assert_eq!((&*s.doc, s.undo.len()), (&*doc, undo), "nothing changes");
    let read = run(&mut s, "component.metadata", json!({"component": "Bolt"}));
    assert_eq!((read["part_material"]["material"].as_str(), read["properties"]["material"].as_str()), (Some("304"), Some("A2-70")), "{read}");
}

/// `material.adopt_property` makes the free property `material` the part material when it names
/// one exactly, in any case: a built-in material, a design material by its name or its grade, or a
/// grade of the grade library (whose first use needs `acknowledge_reference`). The free property
/// goes in the same undo step, and the reply and the command's help say so. A grade two design
/// materials share names neither, and is refused.
#[test]
fn a_free_material_naming_a_material_exactly_becomes_the_part_material() {
    let help = crate::find_command("material.adopt_property").map(|c| c.params).unwrap_or_default();
    assert!(help.contains("removed_property"), "{help}");
    let mut s = shop_assembly();
    run(&mut s, "material.create", json!({"name": "Plate alloy", "density_g_cm3": 2.70, "grade": "6082-T6"}));
    let undo = s.undo.len();
    let read = |s: &mut Session, c: &str| run(s, "component.metadata", json!({"component": c}));
    for (component, property, part_material) in
        [("Washer", "steel", "Steel"), ("Plate", "6082-t6", "Plate alloy"), ("Bracket", "plate alloy", "Plate alloy")]
    {
        run(&mut s, "component.metadata.set", json!({"component": component, "properties": {"material": property}}));
        let adopted = run(&mut s, "material.adopt_property", json!({"component": component}));
        assert_eq!((adopted["material"].as_str(), adopted["property"].as_str()), (Some(part_material), Some(property)), "{adopted}");
        assert_eq!(adopted["removed_property"], "material", "the reply says the free property is gone: {adopted}");
        let r = read(&mut s, component);
        assert_eq!(r["part_material"]["material"].as_str(), Some(part_material), "{r}");
        assert!(r["properties"].get("material").is_none(), "the free property is gone: {r}");
    }
    assert_eq!(s.undo.len(), undo + 6, "one undo step each");

    run(&mut s, "component.metadata.set", json!({"component": "Pin", "properties": {"material": "6061-T6"}}));
    let refused = s.execute("material.adopt_property", &json!({"component": "Pin"})).unwrap_err().to_string();
    assert!(refused.contains("acknowledge_reference"), "{refused}");
    let adopted = run(&mut s, "material.adopt_property", json!({"component": "Pin", "acknowledge_reference": true}));
    assert_eq!((adopted["material"].as_str(), adopted["grade_source"].as_str()), (Some("6061-T6"), Some("library")), "{adopted}");
    run(&mut s, "edit.undo", json!({}));
    let r = read(&mut s, "Pin");
    assert!(r["part_material"].is_null() && r["properties"]["material"] == "6061-T6", "undone in one step: {r}");

    run(&mut s, "material.create", json!({"name": "Other alloy", "density_g_cm3": 2.69, "grade": "6082-T6"}));
    run(&mut s, "component.metadata.set", json!({"component": "Pin", "properties": {"material": "6082-T6"}}));
    let refused = s.execute("material.adopt_property", &json!({"component": "Pin"})).unwrap_err().to_string();
    assert!(refused.contains("Plate alloy") && refused.contains("Other alloy"), "names both: {refused}");
    assert!(s.execute("material.adopt_property", &json!({"component": "Hinge"})).is_err(), "no free property material");
}

/// A free property `material` that names the part's material by its name or by its grade, in any
/// case, matches it, as `material.adopt_property` reads it: no `material_property_mismatch`. Any
/// other text is one.
#[test]
fn a_free_material_naming_the_part_material_by_its_name_or_grade_is_no_mismatch() {
    let mut s = shop_assembly();
    run(&mut s, "material.create", json!({"name": "Plate alloy", "density_g_cm3": 2.70, "grade": "6082-T6"}));
    run(&mut s, "component.material.set", json!({"component": "Bracket", "material": "Plate alloy"}));
    let bracket = id(&s, "Bracket");
    let mismatch = |s: &mut Session| {
        let r = run(s, "assembly.bom", json!({}));
        warnings(&r).into_iter().any(|(code, _, components, _)| code == "material_property_mismatch" && components.contains(&bracket))
    };
    for named in ["Plate alloy", "PLATE ALLOY", "6082-T6", "6082-t6"] {
        run(&mut s, "component.metadata.set", json!({"component": "Bracket", "properties": {"material": named}}));
        assert!(!mismatch(&mut s), "`{named}` names the part material");
    }
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "properties": {"material": "6061-T6"}}));
    assert!(mismatch(&mut s), "another grade");
}

/// Two definitions that share a part number are one part when their bodies are made of the same
/// materials, whether a body has it of its own or by its part material; a part material that
/// differs makes them a conflict in `material`.
#[test]
fn parts_made_of_one_material_by_part_material_or_by_assignment_are_one_part() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Left"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "LeftBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Left", "part_number": "BL-1"}));
    run(&mut s, "component.paste_new", json!({"component": "Left", "translate": [30, 0, 0]}));
    let right = s.doc.components.iter().map(|c| c.id).max().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["LeftBody"], "material": "Steel"}));
    run(&mut s, "component.material.set", json!({"component": right, "material": "Steel"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("BL-1", 2)], "{r}");
    assert!(conflicts.is_empty(), "{r}");
    run(&mut s, "component.material.set", json!({"component": right, "material": "Aluminum"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.len(), 2, "{r}");
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!(conflicts[0]["differs"], json!(["material"]), "{r}");
}

/// What one component says of its declared mass, as `component.metadata` reads it back.
fn declared_mass_of(s: &mut Session, component: Value) -> Value {
    run(s, "component.metadata", json!({"component": component}))["declared_mass"].clone()
}

/// A bought part takes the mass its supplier declares, with where that value came from: its row
/// weighs that, `declared`, with the source in the reply and the JSON file (the CSV keeps its
/// columns), the totals count it, and only the bracket is still unknown. The root's properties
/// list the declaration. A made part takes none, and neither does a value without a source, a
/// mass that is not a positive number, or a component that does not exist: nothing changes. One
/// undo step; the same value again is no change; `null` clears it.
#[test]
fn a_bought_part_takes_a_declared_mass_with_its_source_and_a_made_one_takes_none() {
    let mut s = shop_assembly();
    let bolt = id(&s, "Bolt");
    let undo = s.undo.len();
    let set = run(&mut s, "component.mass.set", json!({"component": "Bolt", "mass_g": 3.1, "source": "供应商规格书"}));
    assert_eq!(
        (set["component"].as_u64(), set["name"].as_str(), set["mass_g"].as_f64(), set["source"].as_str()),
        (Some(bolt), Some("Bolt"), Some(3.1), Some("供应商规格书")),
        "{set}"
    );
    assert_eq!(set["changed"], json!([{"component": bolt, "name": "Bolt"}]), "{set}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    assert_eq!(declared_mass_of(&mut s, json!("Bolt")), json!({"mass_g": 3.1, "source": "供应商规格书"}));

    let (plate, pin, washer) = (body_mass(&mut s, "PlateBody"), body_mass(&mut s, "PinBody"), body_mass(&mut s, "WasherBody"));
    let dir = scratch("declared-mass");
    let r = run(&mut s, "assembly.bom", json!({"path": dir.join("bom.json").to_string_lossy()}));
    let row = row_of(&r, "Bolt");
    assert_eq!(
        (row["mass_g"].as_f64(), row["mass_status"].as_str(), row["mass_source"].as_str()),
        (Some(3.1), Some("declared"), Some("供应商规格书")),
        "{row}"
    );
    for definition in ["Plate", "Pin", "Washer"] {
        assert_eq!(row_of(&r, definition)["mass_source"], "", "a measured row has no source: {r}");
    }
    assert_eq!(r["unknown_mass_rows"], json!([row_of(&r, "Bracket")["item"]]), "only the bracket: {r}");
    let known = 3.0 * plate + 2.0 * pin + washer + 3.1;
    assert!(near(r["known_mass_g"].as_f64().unwrap_or(f64::NAN), known), "{known}: {r}");
    assert!(!warnings(&r).iter().any(|(code, _, components, _)| code == "mass_unknown" && components.contains(&bolt)), "{r}");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("bom.json")).unwrap()).unwrap();
    let written = file["rows"].as_array().unwrap().iter().find(|row| row["definition"] == "Bolt").cloned().unwrap_or_default();
    assert_eq!((written["mass_status"].as_str(), written["mass_source"].as_str()), (Some("declared"), Some("供应商规格书")), "{file}");
    run(&mut s, "assembly.bom", json!({"path": dir.join("bom.csv").to_string_lossy()}));
    let table = csv_table(&std::fs::read_to_string(dir.join("bom.csv")).unwrap());
    assert!(!table[0].iter().any(|h| h == "mass_source"), "the CSV keeps its columns: {:?}", table[0]);
    let line = table.iter().find(|l| l.get(column(&table, "definition")).is_some_and(|d| d == "Bolt")).unwrap();
    assert_eq!((line[column(&table, "mass_g")].as_str(), line[column(&table, "mass_status")].as_str()), ("3.1", "declared"));

    let p = run(&mut s, "component.properties", json!({"component": "root"}));
    assert_eq!(p["declared"], json!([{"component": bolt, "name": "Bolt", "mass_g": 3.1, "source": "供应商规格书"}]), "{p}");

    let (doc, undo) = (s.doc.clone(), s.undo.len());
    for (params, says) in [
        (json!({"component": "Plate", "mass_g": 50, "source": "a guess"}), "bought"),
        (json!({"component": "Bolt", "mass_g": 3.2}), "source"),
        (json!({"component": "Bolt", "mass_g": 3.2, "source": "  "}), "source"),
        (json!({"component": "Bolt", "mass_g": 3.2, "source": 7}), "source"),
        (json!({"component": "Bolt", "mass_g": 0, "source": "x"}), "mass_g"),
        (json!({"component": "Bolt", "mass_g": -1, "source": "x"}), "mass_g"),
        (json!({"component": "Bolt", "mass_g": "3", "source": "x"}), "mass_g"),
        (json!({"component": "Bolt", "mass_g": 1e308, "source": "x"}), "1e9"),
        (json!({"component": "Bolt", "mass_g": 1.000_001e9, "source": "x"}), "1e9"),
        (json!({"component": "Bolt", "source": "x"}), "mass_g"),
        (json!({"component": "Nothing", "mass_g": 1, "source": "x"}), "Nothing"),
    ] {
        let refused = s.execute("component.mass.set", &params).map(|v| v.to_string()).unwrap_err().to_string();
        assert!(refused.contains(says), "{params}: {refused}");
    }
    let refused = s.execute("component.mass.set", &json!({"component": "Plate", "mass_g": 50, "source": "a guess"})).unwrap_err().to_string();
    assert!(refused.contains("purchased") && refused.contains("standard"), "says which parts take one: {refused}");
    assert_eq!((&*s.doc, s.undo.len()), (&*doc, undo), "nothing changes");

    let again = run(&mut s, "component.mass.set", json!({"component": bolt, "mass_g": 3.1, "source": "供应商规格书"}));
    assert_eq!((again["changed"].clone(), s.undo.len()), (json!([]), undo), "the same value again is no change: {again}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(declared_mass_of(&mut s, json!("Bolt")), Value::Null, "undone in one step");
    assert_eq!(row_of(&run(&mut s, "assembly.bom", json!({})), "Bolt")["mass_status"], "unknown");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(row_of(&run(&mut s, "assembly.bom", json!({})), "Bolt")["mass_status"], "declared");
    let cleared = run(&mut s, "component.mass.set", json!({"component": "Bolt", "mass_g": null}));
    assert!(cleared["mass_g"].is_null() && cleared["source"].is_null(), "{cleared}");
    assert_eq!(declared_mass_of(&mut s, json!("Bolt")), Value::Null);

    // A saved value past the bound (a damaged file) is used by no reader: the bolt is unknown.
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == bolt) {
        c.declared_mass = Some(solidcraft_doc::declared_mass::DeclaredMass { mass_g: 1e308, source: "x".into() });
    }
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!((&row_of(&r, "Bolt")["mass_g"], row_of(&r, "Bolt")["mass_status"].as_str()), (&Value::Null, Some("unknown")), "{r}");
    let p = run(&mut s, "component.properties", json!({"component": "Bolt"}));
    assert_eq!((&p["total"]["mass_g"], p["total"]["mass_status"].as_str()), (&Value::Null, Some("unknown")), "{p}");
    let _ = std::fs::remove_dir_all(dir);
}

fn insert_screw(s: &mut Session, x: f64) -> u64 {
    let r = run(s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20, "point": [x, 0, 0]}));
    r["component"].as_u64().unwrap_or_else(|| panic!("{r}"))
}

/// A standard part's declared mass belongs to its size: set on one screw it is every screw of
/// that size's, a screw of that size inserted later has it too, and the design keeps it when no
/// screw of that size is left. The reply names every definition it changed. A value without a
/// source is refused; `null` clears it for the size, and the screws are unknown again.
#[test]
fn a_standard_parts_declared_mass_is_its_sizes_and_the_design_keeps_it() {
    let mut s = Session::default();
    let (a, b) = (insert_screw(&mut s, 0.0), insert_screw(&mut s, 30.0));
    let refused = s.execute("component.mass.set", &json!({"component": a, "mass_g": 4.2})).unwrap_err().to_string();
    assert!(refused.contains("source"), "{refused}");
    let set = run(&mut s, "component.mass.set", json!({"component": a, "mass_g": 4.2, "source": "ISO 4762 catalogue"}));
    let changed: Vec<u64> = set["changed"].as_array().unwrap_or_else(|| panic!("{set}")).iter().filter_map(|c| c["component"].as_u64()).collect();
    assert_eq!(changed, [a, b], "{set}");
    assert_eq!(set["part"], json!({"family": "socket_head_cap_screw", "size": "M5", "length": 20.0}), "{set}");
    assert_eq!(declared_mass_of(&mut s, json!(b)), json!({"mass_g": 4.2, "source": "ISO 4762 catalogue"}));

    let c = insert_screw(&mut s, 60.0);
    let r = run(&mut s, "assembly.bom", json!({}));
    let row = &r["rows"][0];
    assert_eq!(
        (row["count"].as_u64(), row["mass_g"].as_f64(), row["mass_status"].as_str(), row["mass_source"].as_str()),
        (Some(3), Some(4.2), Some("declared"), Some("ISO 4762 catalogue")),
        "{r}"
    );
    assert!(near(r["total_mass_g"].as_f64().unwrap_or(f64::NAN), 3.0 * 4.2), "{r}");
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!(p["total"]["mass_status"], "declared", "{p}");
    assert!(near(p["total"]["mass_g"].as_f64().unwrap_or(f64::NAN), 4.2), "the third screw: {p}");
    assert!(near(design_mass(&mut s), 3.0 * 4.2));

    for screw in [a, b, c] {
        run(&mut s, "component.delete", json!({"component": screw}));
    }
    let d = insert_screw(&mut s, 0.0);
    assert_eq!(declared_mass_of(&mut s, json!(d)), json!({"mass_g": 4.2, "source": "ISO 4762 catalogue"}), "the design kept it");
    let cleared = run(&mut s, "component.mass.set", json!({"component": d, "mass_g": null}));
    assert_eq!(cleared["changed"], json!([{"component": d, "name": s.doc.components.iter().find(|x| x.id == d).unwrap().name}]), "{cleared}");
    let e = insert_screw(&mut s, 30.0);
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!((r["rows"][0]["mass_status"].as_str(), &r["rows"][0]["mass_g"]), (Some("unknown"), &Value::Null), "{r}");
    assert_eq!(declared_mass_of(&mut s, json!(e)), Value::Null);
}

/// A bought part without bodies (a tube of grease, listed only) weighs what is declared for it in
/// the bill of materials and in the design's properties, whose centre of mass is then unknown; a
/// bought part with a material weighs the declared value and says what its material would make
/// it weigh (`modelled_mass_g`). Weighing bodies without a material at the default density
/// changes no declared value, and the values are saved and read back.
#[test]
fn a_declared_mass_counts_without_bodies_wins_over_a_material_and_is_saved() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Grease"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Spacer"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "body_name": "SpacerBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "material.assign", json!({"bodies": ["SpacerBody"], "material": "Steel"}));
    for (name, part_number) in [("Grease", "GR-1"), ("Spacer", "SP-1")] {
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": part_number, "bom_type": "purchased"}));
    }
    run(&mut s, "component.mass.set", json!({"component": "Grease", "mass_g": 12, "source": "tube label"}));
    run(&mut s, "component.mass.set", json!({"component": "Spacer", "mass_g": 2, "source": "datasheet"}));
    let check = |s: &mut Session| {
        let r = run(s, "assembly.bom", json!({}));
        for (definition, mass) in [("Grease", 12.0), ("Spacer", 2.0)] {
            let row = row_of(&r, definition);
            assert_eq!((row["mass_g"].as_f64(), row["mass_status"].as_str()), (Some(mass), Some("declared")), "{definition}: {r}");
        }
        assert!(near(r["total_mass_g"].as_f64().unwrap_or(f64::NAN), 14.0), "{r}");
        let p = run(s, "component.properties", json!({"component": "root"}));
        assert!(near(p["total"]["mass_g"].as_f64().unwrap_or(f64::NAN), 14.0), "the grease counts: {p}");
        assert_eq!(p["total"]["mass_status"], "declared", "{p}");
        assert!(p["total"]["center_of_mass"].is_null() && p["total"]["inertia_g_mm2"].is_null(), "the grease has no centre: {p}");
        let spacer = run(s, "component.properties", json!({"component": "Spacer"}));
        let body = &spacer["bodies"][0];
        assert_eq!((body["mass_g"].as_f64(), body["mass_status"].as_str()), (Some(2.0), Some("declared")), "{spacer}");
        assert!(near(body["modelled_mass_g"].as_f64().unwrap_or(f64::NAN), 200.0 * 7.85 / 1000.0), "Steel would weigh: {spacer}");
        assert!(spacer["total"]["center_of_mass"].is_array(), "the spacer has a centre: {spacer}");
    };
    check(&mut s);
    crate::cmd::mass_properties::weigh_unassigned_as_before(&mut s);
    check(&mut s);

    let dir = scratch("declared-mass-saved");
    for name in ["d.solidcraft", "d.json"] {
        let path = dir.join(name);
        run(&mut s, "file.save_as", json!({"path": path.to_string_lossy()}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
        assert_eq!(declared_mass_of(&mut opened, json!("Grease")), json!({"mass_g": 12.0, "source": "tube label"}), "{name}");
        check(&mut opened);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A bought part whose declared mass stays when it is made again: the value is kept, but the
/// part weighs by its bodies, and the bill of materials and the properties warn that a declared
/// mass is not used. Bought again, it weighs the declared value again.
#[test]
fn a_declared_mass_on_a_part_made_again_is_kept_but_not_used() {
    let mut s = shop_assembly();
    let bolt = id(&s, "Bolt");
    run(&mut s, "component.mass.set", json!({"component": "Bolt", "mass_g": 3.1, "source": "供应商规格书"}));
    run(&mut s, "component.metadata.set", json!({"component": "Bolt", "bom_type": "normal"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let row = row_of(&r, "Bolt");
    assert_eq!((&row["mass_g"], row["mass_status"].as_str()), (&Value::Null, Some("unknown")), "{row}");
    let item = row["item"].as_u64().unwrap();
    assert!(warnings(&r).contains(&("mass_declared_on_make".into(), vec![item], vec![bolt], Vec::new())), "{r}");
    let p = run(&mut s, "component.properties", json!({"component": "Bolt"}));
    assert_eq!(p["total"]["mass_status"], "unknown", "{p}");
    let warned = p["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with("mass_declared_on_make"))));
    assert!(warned, "{p}");
    assert_eq!(p["declared"], json!([]), "{p}");
    assert_eq!(declared_mass_of(&mut s, json!("Bolt")), json!({"mass_g": 3.1, "source": "供应商规格书"}), "kept");
    let refused = s.execute("component.mass.set", &json!({"component": "Bolt", "mass_g": 3.3, "source": "x"})).unwrap_err().to_string();
    assert!(refused.contains("bought"), "{refused}");
    run(&mut s, "component.metadata.set", json!({"component": "Bolt", "bom_type": "purchased"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(row_of(&r, "Bolt")["mass_status"], "declared", "{r}");
    assert!(!warnings(&r).iter().any(|(code, ..)| code == "mass_declared_on_make"), "{r}");
}

/// Two bought parts that share a part number and are alike in every other way are one row only
/// when their declared masses are equal: with a value on one of them they are two rows and a
/// conflict in `mass`, and the reply that set it names the other definition as having none.
#[test]
fn two_bought_parts_with_one_part_number_are_one_row_only_with_one_declared_mass() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Clip"}));
    run(&mut s, "solid.box", json!({"length": 8, "width": 4, "height": 2, "body_name": "ClipBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Clip", "part_number": "CL-1", "description": "Clip", "bom_type": "purchased"}));
    run(&mut s, "component.paste_new", json!({"component": "Clip", "translate": [20, 0, 0]}));
    let clip = id(&s, "Clip");
    let other = s.doc.components.iter().map(|c| c.id).max().unwrap();
    let other_name = s.doc.components.iter().find(|c| c.id == other).unwrap().name.clone();
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(rows_and_conflicts(&r).0.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("CL-1", 2)], "{r}");

    let set = run(&mut s, "component.mass.set", json!({"component": clip, "mass_g": 1.5, "source": "datasheet"}));
    assert_eq!(set["undeclared"], json!([{"component": other, "name": other_name}]), "{set}");
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.len(), 2, "{r}");
    assert_eq!(conflicts.len(), 1, "{r}");
    assert_eq!(conflicts[0]["differs"], json!(["mass"]), "{r}");

    let set = run(&mut s, "component.mass.set", json!({"component": other, "mass_g": 1.5, "source": "datasheet, page 2"}));
    assert_eq!(set["undeclared"], json!([]), "{set}");
    let r = run(&mut s, "assembly.bom", json!({}));
    let (rows, conflicts) = rows_and_conflicts(&r);
    assert_eq!(rows.iter().map(|(pn, _, n)| (pn.as_str(), *n)).collect::<Vec<_>>(), [("CL-1", 2)], "{r}");
    assert!(conflicts.is_empty(), "{r}");
    assert_eq!((r["rows"][0]["mass_g"].as_f64(), r["rows"][0]["mass_source"].as_str()), (Some(1.5), Some("datasheet; datasheet, page 2")), "{r}");
    run(&mut s, "component.mass.set", json!({"component": other, "mass_g": 1.6, "source": "datasheet"}));
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(rows_and_conflicts(&r).1.first().map(|c| c["differs"].clone()), Some(json!(["mass"])), "{r}");
}

/// A bought module whose declared mass covers everything in it counts once however its parts are
/// declared: two placements of a 100 g module that each hold a 5 g declared screw weigh 200 g,
/// not 210 g, in the bill of materials (listed whole, its contents kept out of it), the design's
/// properties and the measure of every body. The inner value is warned about as not used. Each
/// body weighs the module's mass spread over its volume, and so does the screw's placement in a
/// module, which lists the module's declaration. Measured alone, the screw weighs its own, with a
/// warning that wherever it is placed the module's value counts instead.
#[test]
fn a_bought_module_declared_whole_counts_once_over_the_parts_declared_inside_it() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Module"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "ModuleBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Screw", "parent": "Module"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 5, "height": 10, "base": [5, 5, 12], "body_name": "ScrewBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "Module", "translate": [50, 0, 0]}));
    run(&mut s, "component.metadata.set", json!({"component": "Module", "part_number": "MOD-1", "bom_type": "purchased"}));
    run(&mut s, "component.metadata.set", json!({"component": "Screw", "part_number": "SC-1", "bom_type": "purchased"}));
    run(&mut s, "component.mass.set", json!({"component": "Module", "mass_g": 100, "source": "module datasheet"}));
    run(&mut s, "component.mass.set", json!({"component": "Screw", "mass_g": 5, "source": "screw datasheet"}));
    let (module, screw) = (id(&s, "Module"), id(&s, "Screw"));

    for levels in ["flat", "top"] {
        let r = run(&mut s, "assembly.bom", json!({"levels": levels}));
        assert_eq!(rows_and_conflicts(&r).0, [("MOD-1".into(), "Module".into(), 2)], "{levels}: {r}");
        assert_eq!((r["rows"][0]["mass_g"].as_f64(), r["rows"][0]["mass_status"].as_str()), (Some(100.0), Some("declared")), "{r}");
        assert!(near(r["total_mass_g"].as_f64().unwrap_or(f64::NAN), 200.0), "{levels}: {r}");
        let nested = warnings(&r).into_iter().find(|(code, ..)| code == "mass_declared_nested");
        assert!(nested.is_some_and(|(_, _, components, _)| components.contains(&screw)), "{levels}: {r}");
    }
    let p = run(&mut s, "component.properties", json!({"component": "root"}));
    assert!(near(p["total"]["mass_g"].as_f64().unwrap_or(f64::NAN), 200.0), "200 g, not 210 g: {p}");
    assert_eq!(p["total"]["mass_status"], "declared", "{p}");
    assert_eq!(p["declared"], json!([{"component": module, "name": "Module", "mass_g": 100.0, "source": "module datasheet"}]), "{p}");
    let warned = p["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with("mass_declared_nested"))));
    assert!(warned, "{p}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!(near(m["total"]["mass_g"].as_f64().unwrap_or(f64::NAN), 200.0), "{m}");
    let screw_volume = std::f64::consts::PI * 2.5 * 2.5 * 10.0;
    let share = 100.0 * 4000.0 / (4000.0 + screw_volume);
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "ModuleBody").cloned().unwrap_or_default();
    assert_eq!(body["mass_status"], "declared", "{m}");
    assert!((body["mass_g"].as_f64().unwrap_or(f64::NAN) - share).abs() < 1e-3 * share, "{share}: {m}");
    let alone = run(&mut s, "component.properties", json!({"component": "Screw"}));
    assert!(near(alone["total"]["mass_g"].as_f64().unwrap_or(f64::NAN), 5.0), "{alone}");
    let nested =
        |p: &Value| p["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.starts_with("mass_declared_nested"))));
    assert!(nested(&alone), "every placement of the screw is inside the module: {alone}");

    let path = s.doc.first_path(screw);
    let placed = run(&mut s, "occurrence.properties", json!({"occurrence": path.last().copied().unwrap_or_default(), "path": path}));
    let screw_share = 100.0 - share;
    assert!((placed["total"]["mass_g"].as_f64().unwrap_or(f64::NAN) - screw_share).abs() < 1e-3 * screw_share, "{screw_share}: {placed}");
    assert_eq!(placed["total"]["mass_status"], "declared", "{placed}");
    assert_eq!(placed["declared"], json!([{"component": module, "name": "Module", "mass_g": 100.0, "source": "module datasheet"}]), "{placed}");
    assert!(nested(&placed), "{placed}");
}
