//! Part properties and the bill of materials. `component.metadata` and
//! `component.metadata.set` read and change a component definition's part number, description,
//! revision and free properties (shared by every occurrence, saved with the component; the keys
//! and their checks are `solidcraft_doc::metadata`'s `KEYS`, the rows a component takes);
//! `component.material.set` and `material.adopt_property` set its part material, what its bodies
//! are made of unless a body has a material of its own (`part_material.rs`);
//! `assembly.bom` counts the placed components of the design, or of one component, and lists
//! them as rows, optionally written to a CSV or JSON file. With `group_children`, a part with a
//! part number keeps the parts placed inside it (a bolt's washers and nut) in its own row.
//!
//! A component's bill of materials type (`bom_type`, a part property) decides how it counts: a
//! phantom has no row and what it holds, its own bodies too, counts in its parent; a reference
//! counts nowhere, and nothing inside it does; a purchased or inseparable component is one row,
//! and of what an inseparable one holds only its purchased parts reach the parts-only list.
//!
//! A part number names one part (#19). Definitions that share one are one row only
//! when they are one part: placements of one definition, definitions linked to one design file,
//! one size of one standard part, or definitions that measure the same (each body of them and
//! placed below them where it sits in the definition's own frame, within `same_solid`'s
//! tolerance) with the same description, revision, materials, finish, process and free
//! properties, and whose parts placed below them have the same part properties. Any other
//! definitions that share a number get a row each and a `conflicts` entry saying what differs
//! (never nothing), and so does one part on rows of different bill of materials types or kits;
//! the CSV's `conflict` column names the other rows. The design's own bodies are a part too
//! (#20): one row from the design's properties, counted once.
//!
//! Each row also says what a shop needs to quote it (#22): whether it is bought or made, its
//! materials as assigned to its bodies (each by its stock grade when it has one, with where the
//! grades came from) and whether every body has one with a grade, its sheet thickness, its
//! finish and process (a free property of that name fills an empty one), and what one weighs and
//! how that is known. A row that stands for a whole subassembly (at the top level, a folded
//! numbered part, a purchased or an inseparable one) weighs every body below it; its mass is known
//! as well as its least known body. The totals add each row's mass times its count, and
//! `warnings` lists what to settle first, each problem once with its rows. The CSV writes every
//! column, today's six first, after a UTF-8 byte order mark, and part numbers sort with their
//! digits read as numbers (#23).
//!
//! A bought part can carry the mass its supplier declares (`component.mass.set`,
//! `declared_mass.rs`): its row weighs that, `declared`, with the value's source, and covers
//! everything below it, so a declared value inside it is not counted again
//! (`mass_declared_nested`). Two bought parts with one part number are one part only with equal
//! declared masses.
//!
//! `file.export_release` (`release.rs`) writes a release package from these rows: a folder with
//! each made part's STEP file and flat patterns, the lists with each row's `files`, and a
//! manifest, so a shop can quote every made part without opening the design.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use solidcraft_doc::declared_mass::{Cover, Declarations, mismatch_text};
use solidcraft_doc::metadata::{BOM_KEYS, BOM_TYPE, FINISH, MAX_KEYS, Metadata, Owner, PROCESS, check_text, key_list};
use solidcraft_doc::{BomType, GradeSource, IDENTITY, Mat, ModelBody, ModelState, apply_point, mat_mul};
use solidcraft_kernel::BodyMeasure;

use super::CommandSpec;
use super::component_link::same_measure;
use super::design_link::{absolute, resolve};
use super::inspect::encloses_volume;
use super::mass_properties::weigh_covered;
use crate::params::{bad, str_};
use crate::schema::bom::{
    AdoptPropertyParams, Bom, BomChild, BomConflict, BomParams, BomRow, BomWarning, BomWarningCode, DeclaredMassParams, DeclaredMassReply, MakeOrBuy,
    MaterialStatus, PartMaterial, PartMaterialParams, Release, ReleaseParams,
};
use crate::schema::mass_properties::MassStatus;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[path = "declared_mass.rs"]
mod declared_mass;
#[path = "part_material.rs"]
mod part_material;
#[path = "release.rs"]
mod release;

const BOM_CONTRACT: TypedContract<BomParams> = TypedContract::new();
const DECLARED_MASS_CONTRACT: TypedContract<DeclaredMassParams> = TypedContract::new();
const PART_MATERIAL_CONTRACT: TypedContract<PartMaterialParams> = TypedContract::new();
const ADOPT_PROPERTY_CONTRACT: TypedContract<AdoptPropertyParams> = TypedContract::new();
const RELEASE_CONTRACT: TypedContract<ReleaseParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("component.metadata", "Part Properties", read).icon("settings").noundo().doc_only().params(
        "component: id or name (0 or \"root\": the design's own properties) → component, name, part_number, description, revision, \
         process, finish, bom_type (components only), metadata (as saved, other tools' keys too), properties: {name: text}, \
         part_material: {material, grade, grade_source (library|user), density_g_cm3} or null (see component.material.set), \
         declared_mass: {mass_g, source} or null (see component.mass.set; a standard part's is its size's, a linked component's its \
         source design's)",
    ),
    CommandSpec::new("component.mass.set", "Declared Mass", crate::checked!("component.mass.set", declared_mass::set))
        .icon("measure")
        .contract(&DECLARED_MASS_CONTRACT)
        .output(output_schema_for::<DeclaredMassReply>)
        .params(
            "component: id or name: a bought part (bom_type purchased, or a standard part, whose value is its size's: every \
             definition of that size has it, those inserted later too, and the design keeps it when none is left), or 0 / \
             \"root\": the design itself, not used here but by a design that links this one and buys it. Not a made part (mark it \
             purchased first) nor a linked component (its value comes from its source design). mass_g: grams above 0 and at most 1e9, or null to \
             clear it (with those its bodies kept when its link was broken, see component.break_link); source: where the value comes from (a datasheet, a catalogue, a weighing), required with a mass. The part \
             then weighs the declared mass in the bill of materials (mass_status declared, mass_source), the properties, \
             inspect.measure, assembly.mass_properties and URDF, spread over every closed body below it by volume at one density; a \
             value inside a part with one is not counted again. A part made again keeps its value but does not use it. One undo \
             step; the same value again is no change → component, name, mass_g, source, part ({family, size, length} or null), \
             changed: [{component, name}], undeclared: [{component, name}] (other definitions with its part number and no \
             declared mass: rows of their own until their values agree), warnings",
        ),
    CommandSpec::new("component.material.set", "Part Material", crate::checked!("component.material.set", part_material::set))
        .icon("material")
        .contract(&PART_MATERIAL_CONTRACT)
        .output(output_schema_for::<PartMaterial>)
        .params(
            "component: id or name (0 or \"root\": the design's own bodies; not a linked component, whose material comes from its \
             source design); material: a built-in, design or grade-library material name, looked up in that order, or null (or Default) \
             to clear it; acknowledge_reference?: true adds a grade of the grade library the design does not have yet as a design \
             material, as material.assign does (without it that first use is refused). The part material is what the definition's \
             bodies, in every placement, are made of unless a body has a material of its own (material.assign, which wins; Default \
             removes that): mass, the bill of materials, URDF and the look follow it. Saved with the definition, kept by copies. One undo step; the same material again is no change → component, name, \
             material, grade, grade_source (library|user), density_g_cm3, created (the material added, or null), following: [bodies \
             without their own], own_material: [{body, material}]",
        ),
    CommandSpec::new("material.adopt_property", "Adopt Material Property", crate::checked!("material.adopt_property", part_material::adopt))
        .icon("material")
        .contract(&ADOPT_PROPERTY_CONTRACT)
        .output(output_schema_for::<PartMaterial>)
        .params(
            "component: id or name (not the root, which has no free properties); acknowledge_reference?: as component.material.set. \
             Makes the component's free property material its part material when it names a material exactly, in any case: a \
             built-in or design material by its name, a design material by its grade (refused when several have it), or a grade of \
             the grade library; anything else is refused, never guessed (create the material with material.create and a grade \
             first). The free property is removed in the same undo step → as component.material.set, with property: the text \
             adopted, removed_property: material (the free property it removed)",
        ),
    CommandSpec::new("component.metadata.set", "Change Part Properties", set).icon("settings").doc_only().params(
        "component: id or name (not the root: use document.metadata.set); part_number?, description?, revision?, process?, finish?: \
         text (empty or null removes); bom_type?: normal|phantom|reference|purchased|inseparable (empty or null: normal); values?: \
         {key: value} (Intcad's keys, as document.metadata's properties lists them, bom_type, or a reverse-DNS key holding an object); \
         properties?: {name: text, …} (free properties; empty or null removes). All or nothing, one undo step → component, \
         metadata, properties, changed: [keys]",
    ),
    CommandSpec::new("assembly.bom", "Bill of Materials", crate::checked!("assembly.bom", bom))
        .at("SOLID", "INSPECT")
        .icon("bom")
        .noundo()
        .contract(&BOM_CONTRACT)
        .output(output_schema_for::<Bom>)
        .params(
            "component?: id or name (default the design); levels?: flat (default: every part at any depth, counted through its \
         subassemblies) | top (the component's direct children, subassemblies as one row each); group_by?: [\"part_number\"] \
         (default: definitions with one part number are one row when they are one part: placements of one definition, definitions \
         linked to one file, one size of one standard part, or the same bodies, theirs and those placed below them, measured in \
         their own frames, with the same description, revision, materials, finish, process and properties; other definitions \
         with that number get a row each and a conflict; components without a part number get a row per definition) | \
         [\"definition\"]; group_children?: true (a component with a part number is one row, the parts placed inside it listed \
         under it as children: [{item, part_number, description, revision, each, count, definition}], not as rows of their own; \
         one part's kits are one row when they hold the same parts); path?: write a .csv or .json file (children as items 1.1, \
         1.2…; the CSV's conflict column names the other rows and children with the same part number); format?: csv|json (default from the \
         path). Each component's bom_type counts: phantom has no row (what it holds, its own bodies too, counts here), \
         reference counts nowhere, purchased and inseparable are one row (in flat, an inseparable one's purchased parts are \
         listed too, under it with group_children and a part number). The design's own closed bodies, when it has any, are a \
         row of their own (component 0, the design's properties, its name as definition, count 1) → rows: [{item, part_number, \
         description, revision, count, definition, unit (EA), make_or_buy (buy: purchased or a standard part), process, material \
         (its closed bodies' materials, each by its grade when it has one, else its name; `; ` between), grade_source (library|user: \
         where those grades came from, `; ` between; empty without grades), material_status (grade: every material has a grade|\
         generic|none|mixed|not_applicable), \
         thickness_mm (sheet metal, `; ` between), finish (process and finish: the part property, else a free property of that \
         name), mass_g (one unit; null when unknown or no closed body), mass_status (measured|declared: a bought part's declared \
         mass, which covers everything below it|assumed|unknown|not_applicable), mass_source (where its declared masses came from; \
         JSON only, not a CSV column), bom_type, files (empty here; a release package's files, see file.export_release), components, \
         properties, children?: [{…, unit, make_or_buy}]}] sorted by part number with digits read as numbers (PN-2 before PN-10), \
         total_occurrences (children included), total_mass_g (rows' mass × count; null when a row is unknown), known_mass_g, \
         unknown_mass_rows: [item], conflicts: [{part_number, rows: [item], children?: [item], components, differs: \
         [description|revision|material|finish|process|mass|properties|contents|geometry|bom_type] (never empty)}] (a part number \
         that different parts share, or one part on rows of different bom_types or kits, with group_children the kits' parts \
         too; empty when none), warnings: [{code: \
         part_number_conflict|material_none|material_generic|material_mixed|material_grade_unreviewed (a grade typed in)|\
         material_property_mismatch (the free property material names neither the material nor the grade of the bodies, in any case)|\
         material_process_mismatch (a library grade made by other processes only)|finish_missing|\
         process_missing|finish_property_mismatch|process_property_mismatch|mass_unknown|mass_assumed|mass_declared_mismatch (a \
         linked design declares a standard size at another value, here or between two designs linked below: those bodies' row is \
         unknown)|mass_declared_on_make (a made part \
         keeps a declared mass it does not use)|mass_declared_nested (a declared mass inside a bought part with one: not counted), \
         rows: [item], components, bodies, details?: [text]}]. Bought parts with one part number are one part only with equal \
         declared masses (else differs has mass). A row that stands for a subassembly (top level, folded, purchased or inseparable) weighs every body below it, \
         known as its least known body. The CSV starts with a UTF-8 byte order mark and has every column, today's six first, then \
         prop:<name> per free property; a field that starts with =, +, -, @, a tab or a carriage return is written after a '",
        ),
    CommandSpec::new("file.export_release", "Export Release Package", crate::checked!("file.export_release", release::export))
        .icon("export")
        .noundo()
        .contract(&RELEASE_CONTRACT)
        .output(output_schema_for::<Release>)
        .params(
            "path: the folder to write (made when missing; the folder above it must exist). Writes a release package, what a shop \
             quotes every made part from without opening the design: one STEP file per made part with the part in its own frame \
             wherever it is placed (<part number>[_<revision>].step; the definition's name without a part number), one flat pattern \
             DXF per sheet metal body of a made part as sheet.export_dxf writes it (<part number>[_<revision>]_<body>.dxf), bom.csv and \
             bom.json as assembly.bom writes them with each row's files in files, and manifest.json (format release_package, \
             version, ready, not_ready, design: {file, sha256 of the saved file read back}, files: [{name, sha256, bytes, row}], \
             not_written, warnings: every warning of the bill of materials). Bought parts get no files. In names / \\ : * ? \" < > \
             | ; ~, white space and control characters become _, leading and trailing dots go, a Windows device name gets a _, and \
             no two names differ only in case: rows that would share one get _item<item>, two flat patterns of one part _<n>. A \
             package that is not ready is written all the same: not_ready: [{code: part_number_conflict|material_not_graded (a made \
             part's material_status is not grade)|step_not_written (a mesh body, which STEP can't hold)|body_not_closed (an open \
             surface in a made part, which gets no STEP file; a part without any body needs none, nor a finish or a process)|\
             flat_pattern_not_written (a feature that is not sheet metal changed the body, or it is in the linked design the body comes from)|finish_missing|\
             process_missing|feature_failed|timeline_rolled_back|unsaved_changes|never_saved (no design digest)|\
             design_file_unreadable|design_file_changed (written again since this design was read or saved), rows: [item], bodies, \
             details?}]. The folder changes all at once or not at all: an earlier package in it (its manifest and the files \
             that lists) is replaced whole; a folder holding anything else is refused, naming it; a cancel or a failure leaves it \
             as it was. Any other key is refused at every check level. Opens no dialog → path, ready, not_ready, files: [names], \
             not_written: [{code, file, row (null for open bodies of the design itself, a subassembly or a phantom, which have no \
             row), body, feature, design, reason}], design, replaced: [names of the earlier package], \
             left_behind? (its folder, when it could not be removed), warnings",
        ),
];

/// Longest free property name, in bytes.
const MAX_PROPERTY_NAME_BYTES: usize = 128;
/// How deep, and over how many placements, the bill of materials walks.
const MAX_DEPTH: usize = 64;
const MAX_PLACEMENTS: usize = 100_000;

fn key(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn component_id(s: &Session, p: &Value, cmd: &str) -> Result<u64> {
    let k = key(p.get("component")).ok_or_else(|| bad(cmd, "`component` must be a component id or name"))?;
    s.doc.find_component(&k).ok_or_else(|| bad(cmd, format!("no component `{k}`")))
}

fn read(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.metadata";
    let id = component_id(s, p, cmd)?;
    // The root is the design: its own properties, and no free ones.
    let (name, m, properties) = if id == 0 {
        (&s.doc.name, &s.doc.metadata, json!({}))
    } else {
        let c = s.doc.components.iter().find(|c| c.id == id).ok_or_else(|| bad(cmd, format!("no component `{id}`")))?;
        (&c.name, &c.metadata, json!(c.properties))
    };
    let mut out = Map::new();
    out.insert("component".into(), json!(id));
    out.insert("name".into(), json!(name));
    for k in BOM_KEYS {
        out.insert(k.to_string(), json!(m.text(k)));
    }
    // A bill of materials type is a component's; the design has none.
    if id != 0 {
        out.insert(BOM_TYPE.into(), json!(m.bom_type().as_str()));
    }
    out.insert("metadata".into(), json!(m));
    out.insert("properties".into(), properties);
    out.insert("part_material".into(), part_material::record_json(s, id));
    out.insert("declared_mass".into(), declared_mass::record_json(s, id));
    Ok(Value::Object(out))
}

/// A free property as it may be saved (`None`: remove it), or why not.
fn property(name: &str, value: &Value, cmd: &str) -> Result<Option<String>> {
    let shown: String = name.chars().take(64).collect();
    if name.trim().is_empty() || name.len() > MAX_PROPERTY_NAME_BYTES || name.chars().any(char::is_control) {
        return Err(bad(cmd, format!("property name `{shown}` must be 1…{MAX_PROPERTY_NAME_BYTES} bytes of text without control characters")));
    }
    let text = match value {
        Value::Null => return Ok(None),
        Value::String(t) if t.is_empty() => return Ok(None),
        Value::String(t) => t.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return Err(bad(cmd, format!("property `{shown}` takes text"))),
    };
    // The same text rule as SolidCraft's keys.
    check_text(&format!("property `{shown}`"), &text).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(Some(text))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.metadata.set";
    let id = component_id(s, p, cmd)?;
    if id == 0 {
        return Err(bad(cmd, "the root is the design: its properties are document.metadata.set's"));
    }
    let c = s.doc.components.iter().find(|c| c.id == id).ok_or_else(|| bad(cmd, format!("no component `{id}`")))?;
    let (mut metadata, mut properties) = (c.metadata.clone(), c.properties.clone());
    let mut entries: Vec<(String, Value)> = Vec::new();
    match p.get("values") {
        None => {}
        Some(Value::Object(v)) if v.len() <= MAX_KEYS => entries.extend(v.iter().map(|(k, v)| (k.clone(), v.clone()))),
        Some(Value::Object(_)) => return Err(bad(cmd, format!("`values` can hold at most {MAX_KEYS} keys"))),
        Some(_) => return Err(bad(cmd, "`values` must be an object: {key: value, …}")),
    }
    for k in BOM_KEYS.iter().chain([&BOM_TYPE]) {
        if let Some(v) = p.get(*k) {
            entries.push((k.to_string(), v.clone()));
        }
    }
    let props: Vec<(&String, &Value)> = match p.get("properties") {
        None => Vec::new(),
        Some(Value::Object(v)) if v.len() <= MAX_KEYS => v.iter().collect(),
        Some(Value::Object(_)) => return Err(bad(cmd, format!("`properties` can hold at most {MAX_KEYS} names"))),
        Some(_) => return Err(bad(cmd, "`properties` must be an object: {name: text, …}")),
    };
    if entries.is_empty() && props.is_empty() {
        return Err(bad(cmd, format!("give {}, {BOM_TYPE}, values or properties ({})", BOM_KEYS.join(", "), key_list(Owner::Component))));
    }
    let mut changed: Vec<String> = Vec::new();
    for (k, v) in entries {
        if metadata.set(Owner::Component, &k, v).map_err(|e| bad(cmd, e.to_string()))? && !changed.contains(&k) {
            changed.push(k);
        }
    }
    for (name, value) in props {
        let was = properties.get(name).cloned();
        match property(name, value, cmd)? {
            Some(text) => {
                properties.insert(name.clone(), text);
            }
            None => {
                properties.remove(name);
            }
        }
        if properties.get(name) != was.as_ref() {
            changed.push(format!("properties.{name}"));
        }
    }
    if properties.len() > MAX_KEYS {
        return Err(bad(cmd, format!("a component holds at most {MAX_KEYS} properties")));
    }
    // Only a real change touches the design (an undo step, unsaved changes).
    if !changed.is_empty()
        && let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id)
    {
        c.metadata = metadata;
        c.properties = properties;
    }
    let c = s.doc.components.iter().find(|c| c.id == id);
    Ok(json!({"component": id, "metadata": c.map(|c| &c.metadata), "properties": c.map(|c| &c.properties), "changed": changed}))
}

#[derive(Clone, Copy, PartialEq)]
enum Levels {
    Flat,
    Top,
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    PartNumber,
    Definition,
}

/// One row being gathered.
struct Row {
    part_number: String,
    description: String,
    revision: String,
    process: String,
    finish: String,
    bom_type: BomType,
    count: u64,
    components: Vec<u64>,
    names: Vec<String>,
    properties: BTreeMap<String, String>,
    /// With `group_children`: what is placed inside one of this row's parts, and how often.
    kit: BTreeMap<u64, u64>,
}

/// What the bill of materials lists and how.
#[derive(Clone, Copy)]
struct Options {
    levels: Levels,
    group: Group,
    /// A part with a part number keeps its sub-parts in its row.
    fold: bool,
}

fn options(p: &Value, cmd: &str) -> Result<Options> {
    let levels = match p.get("levels") {
        None | Some(Value::Null) => Levels::Flat,
        Some(Value::String(l)) if l == "flat" => Levels::Flat,
        Some(Value::String(l)) if l == "top" => Levels::Top,
        Some(_) => return Err(bad(cmd, "`levels` is flat or top")),
    };
    let group = match p.get("group_by") {
        None | Some(Value::Null) => Group::PartNumber,
        Some(Value::String(g)) => group_key(g, cmd)?,
        Some(Value::Array(a)) => match a.as_slice() {
            [Value::String(g)] => group_key(g, cmd)?,
            _ => return Err(bad(cmd, "`group_by` is [\"part_number\"] or [\"definition\"]")),
        },
        Some(_) => return Err(bad(cmd, "`group_by` is [\"part_number\"] or [\"definition\"]")),
    };
    let fold = match p.get("group_children") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`group_children` is true or false")),
    };
    Ok(Options { levels, group, fold })
}

/// The design's structure, looked up once per bill of materials.
struct Index {
    /// What each component places (by its id; 0 is the root).
    children: BTreeMap<u64, Vec<u64>>,
    /// Components whose rows carry bodies of their own: closed ones (an open body is not made and
    /// weighs nothing), its own or those of a phantom placed in it (a phantom's own bodies count
    /// where it is placed, as what it holds does).
    owners: HashSet<u64>,
    /// Components with a part number: with `group_children`, one row however much is inside.
    numbered: HashSet<u64>,
    /// Components whose bill of materials type isn't normal.
    types: BTreeMap<u64, BomType>,
}

impl Index {
    fn new(s: &Session) -> Index {
        let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for o in &s.doc.occurrences {
            children.entry(o.parent).or_default().push(o.component);
        }
        let numbered = s.doc.components.iter().filter(|c| c.metadata.part_number().is_some_and(|n| !n.is_empty())).map(|c| c.id).collect();
        let types: BTreeMap<u64, BomType> =
            s.doc.components.iter().map(|c| (c.id, c.metadata.bom_type())).filter(|(_, t)| *t != BomType::Normal).collect();
        let state = s.model.state();
        let mut owners: HashSet<u64> =
            state.bodies.iter().zip(s.doc.model_body_components(&state)).filter(|(b, _)| encloses_volume(&b.body)).map(|(_, c)| c).collect();
        // A phantom with bodies makes its parent hold them, one level up per pass.
        for _ in 0..=MAX_DEPTH {
            let up: Vec<u64> = s
                .doc
                .occurrences
                .iter()
                .filter(|o| types.get(&o.component) == Some(&BomType::Phantom) && owners.contains(&o.component) && !owners.contains(&o.parent))
                .map(|o| o.parent)
                .collect();
            if up.is_empty() {
                break;
            }
            owners.extend(up);
        }
        Index { children, owners, numbered, types }
    }

    fn bom_type(&self, component: u64) -> BomType {
        self.types.get(&component).copied().unwrap_or_default()
    }
}

/// What a walk below a component lists.
#[derive(Clone, Copy, PartialEq)]
enum Walk {
    /// What the bill of materials lists.
    Listed,
    /// Inside an inseparable component, in parts only: just its purchased parts.
    Purchased,
}

fn group_key(g: &str, cmd: &str) -> Result<Group> {
    match g {
        "part_number" => Ok(Group::PartNumber),
        "definition" => Ok(Group::Definition),
        o => Err(bad(cmd, format!("can't group by `{o}` (part_number or definition)"))),
    }
}

/// How many times each component is listed below `root`, by its bill of materials type: in
/// `Top`, the direct children; in `Flat`, the parts at any depth (a part in a subassembly placed
/// twice counts twice), not below a purchased part, nor below a numbered part when `fold`, and of
/// what an inseparable part holds only its purchased parts. A phantom's contents count where the
/// phantom is placed; a reference counts nowhere, and nothing inside it does. `walk` chooses
/// whether the root's contents are listed normally or as an inseparable part's purchased children.
fn counts(ix: &Index, root: u64, levels: Levels, fold: bool, walk: Walk, cmd: &str) -> Result<BTreeMap<u64, u64>> {
    let mut out: BTreeMap<u64, u64> = BTreeMap::new();
    let mut placed = 0usize;
    let mut stack: Vec<(u64, usize, Walk)> = vec![(root, 0, walk)];
    while let Some((comp, depth, walk)) = stack.pop() {
        for child in ix.children.get(&comp).into_iter().flatten() {
            placed += 1;
            if depth >= MAX_DEPTH || placed > MAX_PLACEMENTS {
                return Err(bad(cmd, format!("the assembly is deeper than {MAX_DEPTH} levels or has more than {MAX_PLACEMENTS} placements")));
            }
            let inside = ix.children.contains_key(child);
            match (ix.bom_type(*child), walk) {
                (BomType::Reference, _) => {}
                (BomType::Phantom, _) => stack.push((*child, depth + 1, walk)),
                (BomType::Purchased, _) => *out.entry(*child).or_default() += 1,
                (_, Walk::Purchased) => {
                    if inside {
                        stack.push((*child, depth + 1, Walk::Purchased));
                    }
                }
                (BomType::Inseparable, Walk::Listed) => {
                    *out.entry(*child).or_default() += 1;
                    if levels == Levels::Flat && inside && !(fold && ix.numbered.contains(child)) {
                        stack.push((*child, depth + 1, Walk::Purchased));
                    }
                }
                (BomType::Normal, Walk::Listed) => {
                    // Parts only: a subassembly is listed through its parts, unless it has bodies
                    // of its own (or, folding, a part number).
                    let folded = fold && ix.numbered.contains(child);
                    if levels == Levels::Top || !inside || folded || ix.owners.contains(child) {
                        *out.entry(*child).or_default() += 1;
                    }
                    if levels == Levels::Flat && inside && !folded {
                        stack.push((*child, depth + 1, Walk::Listed));
                    }
                }
            }
        }
    }
    Ok(out)
}

/// How a kit reads when rows are compared: its parts by the definition that stands for their part
/// (`same` for those with a part number, `alike` for the others, so copies of one kit read alike),
/// bill of materials type and count, so a kit holding a bought bolt isn't the kit holding a made
/// one, nor a kit holding one shim the kit holding another shim with its number.
fn kit_key(s: &Session, ix: &Index, kit: &BTreeMap<u64, u64>, same: &BTreeMap<u64, u64>, alike: &BTreeMap<u64, u64>) -> String {
    let mut parts: Vec<String> = kit
        .iter()
        .map(|(id, n)| {
            let pn = s.doc.components.iter().find(|c| c.id == *id).and_then(|c| c.metadata.part_number()).unwrap_or_default();
            let bom_type = ix.bom_type(*id).as_str();
            if pn.is_empty() {
                format!("#{} {bom_type}×{n}", alike.get(id).unwrap_or(id))
            } else {
                format!("{pn} #{} {bom_type}×{n}", same.get(id).unwrap_or(id))
            }
        })
        .collect();
    parts.sort();
    parts.join("\n")
}

/// What a row lists: a component, or the design itself (0) for the bodies of its own. Its name,
/// part properties and free properties (the design has none).
fn definition(s: &Session, id: u64) -> Option<(&str, &Metadata, Option<&BTreeMap<String, String>>)> {
    if id == 0 {
        return Some((s.doc.name.as_str(), &s.doc.metadata, None));
    }
    s.doc.components.iter().find(|c| c.id == id).map(|c| (c.name.as_str(), &c.metadata, Some(&c.properties)))
}

fn part_number(s: &Session, id: u64) -> Option<String> {
    definition(s, id).and_then(|(_, m, _)| m.part_number()).filter(|n| !n.is_empty()).map(str::to_string)
}

/// What two definitions that share a part number are compared on besides their bodies (#19).
#[derive(PartialEq, Debug)]
struct Facts {
    description: String,
    revision: String,
    /// The assigned material of each body of it and placed below it ([`Contents`]) as the design
    /// spells it, sorted. Empty is none, and so is the library's `Default`: a link writes it for a
    /// source body without a material.
    materials: Vec<String>,
    /// The same, of the bodies placed below it only: what it holds.
    held: Vec<String>,
    finish: String,
    process: String,
    properties: BTreeMap<String, String>,
    /// What the definitions placed below it ([`Contents`]) are called, each once, sorted: a
    /// subassembly whose screw has another part number or finish is another part.
    contents: Vec<Named>,
    /// The declared mass it weighs by, when it is a bought part with one.
    mass: Option<f64>,
}

/// A definition's part number, description, revision, finish, process and free properties.
type Named = (String, String, String, String, String, BTreeMap<String, String>);

fn named(s: &Session, id: u64) -> Named {
    let Some((_, m, properties)) = definition(s, id) else { return Named::default() };
    let text = |f: fn(&Metadata) -> Option<&str>| f(m).unwrap_or_default().to_string();
    let properties = properties.cloned().unwrap_or_default();
    (text(Metadata::part_number), text(Metadata::description), text(Metadata::revision), text(Metadata::finish), text(Metadata::process), properties)
}

/// What a definition is made of, to tell parts apart: every body of it and placed below it (not
/// in a reference), each with where it sits in the definition's own frame, so a subassembly is
/// compared on its contents and not only on its own bodies; its bill of materials type, then the
/// different types placed below it; and the definitions placed below it.
struct Contents {
    bodies: Vec<(usize, Mat, BodyScope)>,
    types: (&'static str, BTreeSet<&'static str>),
    placed: BTreeSet<u64>,
}

/// Where a body counts when the definition and its children are listed separately.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyScope {
    Own,
    Nested,
    Purchased,
}

/// Which definitions are one part (#19): the facts and measured contents of the definitions
/// asked about, each worked out once per bill of materials. Also what each definition's own
/// bodies are made of and weigh (#22).
struct Parts<'a> {
    s: &'a Session,
    ix: &'a Index,
    state: Arc<ModelState>,
    /// The model's bodies (by index) of each definition.
    owned: HashMap<u64, Vec<usize>>,
    /// What each component places, with each placement in its frame.
    placed: BTreeMap<u64, Vec<(u64, Mat)>>,
    facts: BTreeMap<u64, Facts>,
    /// Each definition's contents; `None` past the walk's limits.
    contents: HashMap<u64, Option<Contents>>,
    /// Each definition's contents measured in its own frame; `None` when one could not be
    /// measured.
    shapes: BTreeMap<u64, Option<Vec<(BodyMeasure, BodyScope)>>>,
    /// Each definition's own bodies as a row reads them.
    own: HashMap<u64, Vec<BodyFacts>>,
    /// The design's declared masses.
    declared: Declarations,
}

/// One body as a row reads it.
#[derive(Clone)]
struct BodyFacts {
    name: String,
    /// Its material as the design spells it; `None` without one.
    material: Option<String>,
    /// Its material's grade and where the grade came from, when it has one.
    grade: Option<(String, GradeSource)>,
    /// The only processes its material's library grade is made by; empty when it is not tied to one.
    processes: Vec<String>,
    /// A sheet metal body's thickness in mm.
    thickness: Option<f64>,
    /// Whether it encloses a volume: an open body (a construction surface) is not made.
    closed: bool,
    /// How its mass is known (`not_applicable`: an open body) and, when it is, the mass in grams.
    status: MassStatus,
    mass: Option<f64>,
    /// Where the linked design's declared mass it carries came from.
    source: Option<String>,
    /// Why its mass is unknown when a linked design declares its standard size at another value.
    mismatch: Option<String>,
}

/// `b` as a row reads it: weighed as `component.properties` weighs it (its own volume, a
/// perforated sheet's holes taken out, at its material's density, or without a material as the
/// session says, or by the linked design's declared mass it carries). A closed body that cannot
/// be measured has an unknown mass. What a bought part's declared mass covers is [`Parts::made`]'s.
fn body_facts(s: &Session, state: &ModelState, declared: &Declarations, b: &ModelBody) -> BodyFacts {
    let doc = &s.doc;
    let material = doc.model_body_material(b);
    let own = material.as_deref().and_then(|m| doc.user_material(m));
    let grade = own.and_then(|m| m.graded()).map(|(grade, source)| (grade.to_string(), source));
    let processes = own.map(|m| m.library_processes().to_vec()).unwrap_or_default();
    let sheet = state.sheets.iter().find(|sheet| sheet.body == b.definition_name());
    let closed = encloses_volume(&b.body);
    let mut facts = BodyFacts {
        name: b.name.clone(),
        material,
        grade,
        processes,
        thickness: sheet.map(|sheet| sheet.t),
        closed,
        status: MassStatus::NotApplicable,
        mass: None,
        source: None,
        mismatch: None,
    };
    if !closed {
        return facts;
    }
    let cover = declared.cover(&[], b);
    match &cover {
        Cover::Carried { carried, .. } => facts.source = Some(carried.source.clone()),
        Cover::Mismatch { link, carried, other } => {
            facts.mismatch = Some(mismatch_text(carried, *other, doc.links.get(link).map(|l| l.path.as_str())))
        }
        Cover::None | Cover::Declared { .. } => {}
    }
    let weighing = weigh_covered(doc, &cover, b, s.unassigned_material_mass);
    let volume = b
        .measure()
        .ok()
        .and_then(|mut m| {
            if let Some(sheet) = sheet.filter(|sheet| !sheet.perforations.is_empty()) {
                sheet.correct_perforation_properties(&mut m, &IDENTITY).ok()?;
            }
            Some(m.volume)
        })
        .filter(|v| v.is_finite());
    facts.mass = weighing.density.zip(volume).map(|(density, volume)| volume * density / 1000.0).filter(|m| m.is_finite());
    facts.status = if facts.mass.is_some() { weighing.status } else { MassStatus::Unknown };
    facts
}

/// What a row is made of and weighs, over the bodies it stands for.
struct Made {
    /// What one weighs, in grams, when that is known.
    mass: Option<f64>,
    status: MassStatus,
    /// Its closed bodies, each once, in the order found: an open body is not made and weighs
    /// nothing, so it says nothing of the row's material either (as `component.properties`).
    bodies: Vec<BodyFacts>,
    /// Where its declared masses came from, each once.
    sources: Vec<String>,
    /// Declared parts below a declared part, whose values are not used.
    nested: Vec<u64>,
    /// Parts below it (or it) that keep a declared mass they do not use, as they are made.
    on_make: Vec<u64>,
}

impl BodyFacts {
    /// What a row calls its material: its grade when it has one, else its name.
    fn material_label(&self) -> Option<&str> {
        self.grade.as_ref().map(|(grade, _)| grade.as_str()).or(self.material.as_deref())
    }

    /// Whether `text` names its material, by the material's name or its grade, in any case (as
    /// `material.adopt_property` reads it); a body without a material is named by nothing.
    fn named_by(&self, text: &str) -> bool {
        self.material.as_deref().is_some_and(|m| same_text(m, text)) || self.grade.as_ref().is_some_and(|(g, _)| same_text(g, text))
    }
}

impl Made {
    /// The different materials, each by its grade when it has one, sorted, `; ` between them.
    fn material(&self) -> String {
        let names: BTreeSet<&str> = self.bodies.iter().filter_map(BodyFacts::material_label).collect();
        names.into_iter().collect::<Vec<_>>().join("; ")
    }

    /// Where the grades came from, each once (`library`, then `user`), `; ` between them.
    fn grade_source(&self) -> String {
        let sources: BTreeSet<GradeSource> = self.bodies.iter().filter_map(|b| b.grade.as_ref().map(|(_, source)| *source)).collect();
        sources.into_iter().map(GradeSource::as_str).collect::<Vec<_>>().join("; ")
    }

    fn material_status(&self) -> MaterialStatus {
        let with = self.bodies.iter().filter(|b| b.material.is_some()).count();
        match (with, self.bodies.len()) {
            (_, 0) => MaterialStatus::NotApplicable,
            (0, _) => MaterialStatus::NoMaterial,
            (w, n) if w == n && self.bodies.iter().all(|b| b.grade.is_some()) => MaterialStatus::Grade,
            (w, n) if w == n => MaterialStatus::Generic,
            _ => MaterialStatus::Mixed,
        }
    }

    /// The different sheet thicknesses, smallest first, `; ` between them.
    fn thickness(&self) -> String {
        let mut t: Vec<f64> = self.bodies.iter().filter_map(|b| b.thickness).collect();
        t.sort_by(f64::total_cmp);
        t.dedup();
        t.iter().map(f64::to_string).collect::<Vec<_>>().join("; ")
    }

    /// The names of the bodies `keep` picks.
    fn names(&self, keep: impl Fn(&BodyFacts) -> bool) -> Vec<String> {
        self.bodies.iter().filter(|b| keep(b)).map(|b| b.name.clone()).collect()
    }
}

/// Whether a row of `id` stands for everything placed below it (`whole`), and if so whether the
/// purchased parts below it are rows of their own (`apart`): the design's own bodies and a part
/// whose contents are listed apart stand for their own bodies only.
fn reach(ix: &Index, o: Options, id: u64) -> (bool, bool) {
    if id == 0 {
        return (false, false);
    }
    if o.levels == Levels::Top {
        return (true, false);
    }
    let folded = o.fold && ix.numbered.contains(&id);
    match ix.bom_type(id) {
        BomType::Purchased => (true, false),
        // Flat lists an inseparable part's purchased parts as rows, unless they are its children.
        BomType::Inseparable => (true, !folded),
        _ => (folded, false),
    }
}

/// A body measured where `at` puts it in a definition's own frame (after the body's own offset
/// into its component's frame), as Replace with Link's `same_solid` measures it. A move without a
/// turn moves the body's own measurement; any other placement is measured as placed.
fn measure_at(s: &Session, b: &ModelBody, at: &Mat) -> Option<BodyMeasure> {
    let place = s.doc.model_body_offset(b).map_or(*at, |offset| mat_mul(at, offset));
    // Only moved: its upper 3 × 3, the turn, is the identity's.
    let moved = place.iter().zip(IDENTITY).take(3).all(|(axis, unit)| axis.iter().zip(unit).take(3).all(|(x, y)| *x == y));
    if !moved {
        return solidcraft_kernel::transform_matrix(&b.body, place).and_then(|t| solidcraft_kernel::measure(&t)).ok();
    }
    let mut m = b.measure().ok()?;
    m.centroid = apply_point(&place, m.centroid);
    m.bbox.min = apply_point(&place, m.bbox.min);
    m.bbox.max = apply_point(&place, m.bbox.max);
    Some(m)
}

/// The index in `root` of the class that `i` belongs to.
fn class_of(root: &[usize], mut i: usize) -> usize {
    // Each step goes to a lower index, so this ends.
    while let Some(&up) = root.get(i) {
        if up == i {
            break;
        }
        i = up;
    }
    i
}

impl<'a> Parts<'a> {
    fn new(s: &'a Session, ix: &'a Index) -> Self {
        let state = s.model.state();
        let mut owned: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, owner) in s.doc.model_body_components(&state).into_iter().enumerate() {
            owned.entry(owner).or_default().push(i);
        }
        let mut placed: BTreeMap<u64, Vec<(u64, Mat)>> = BTreeMap::new();
        for o in &s.doc.occurrences {
            placed.entry(o.parent).or_default().push((o.component, o.transform));
        }
        let declared = Declarations::new(&s.doc, &state);
        Parts {
            s,
            ix,
            state,
            owned,
            placed,
            facts: BTreeMap::new(),
            contents: HashMap::new(),
            shapes: BTreeMap::new(),
            own: HashMap::new(),
            declared,
        }
    }

    /// A definition's own bodies as a row reads them, each worked out once.
    fn own(&mut self, id: u64) -> &[BodyFacts] {
        if !self.own.contains_key(&id) {
            let (s, state, declared) = (self.s, &self.state, &self.declared);
            let facts: Vec<BodyFacts> =
                self.owned.get(&id).into_iter().flatten().filter_map(|i| state.bodies.get(*i)).map(|b| body_facts(s, state, declared, b)).collect();
            self.own.insert(id, facts);
        }
        self.own.get(&id).map(Vec::as_slice).unwrap_or_default()
    }

    /// What a definition is made of, worked out once; `None` past the walk's limits.
    fn contents(&mut self, id: u64) -> Option<&Contents> {
        if !self.contents.contains_key(&id) {
            let found = self.walk(id);
            self.contents.insert(id, found);
        }
        self.contents.get(&id).and_then(Option::as_ref)
    }

    fn walk(&self, id: u64) -> Option<Contents> {
        let mut contents = Contents { bodies: Vec::new(), types: (self.ix.bom_type(id).as_str(), BTreeSet::new()), placed: BTreeSet::new() };
        let mut placements = 0usize;
        let mut stack = vec![(id, IDENTITY, 0, BodyScope::Own)];
        while let Some((comp, at, depth, scope)) = stack.pop() {
            contents.bodies.extend(self.owned.get(&comp).into_iter().flatten().map(|i| (*i, at, scope)));
            for (child, place) in self.placed.get(&comp).into_iter().flatten() {
                placements += 1;
                if depth >= MAX_DEPTH || placements > MAX_PLACEMENTS {
                    return None;
                }
                let bom_type = self.ix.bom_type(*child);
                let child_scope = match (scope, bom_type) {
                    (_, BomType::Reference) => continue,
                    (BodyScope::Purchased, _) | (_, BomType::Purchased) => BodyScope::Purchased,
                    (_, BomType::Phantom) => scope,
                    _ => BodyScope::Nested,
                };
                contents.types.1.insert(bom_type.as_str());
                contents.placed.insert(*child);
                stack.push((*child, mat_mul(&at, place), depth + 1, child_scope));
            }
        }
        Some(contents)
    }

    /// What a row of `components` is made of and weighs. One of it weighs what the first of them
    /// stands for (they are one part), known as the least known body of any of them. A bought
    /// part with a declared mass weighs that, for everything below it: the bodies it covers add
    /// nothing, and a value declared inside it is not counted.
    fn made(&mut self, ix: &Index, o: Options, components: &[u64], cmd: &str) -> Result<Made> {
        let mut made =
            Made { mass: None, status: MassStatus::NotApplicable, bodies: Vec::new(), sources: Vec::new(), nested: Vec::new(), on_make: Vec::new() };
        let mut seen: HashSet<String> = HashSet::new();
        for (i, id) in components.iter().enumerate() {
            let (whole, apart) = reach(ix, o, *id);
            let mut mass = 0.0;
            for ((k, by), n) in self.below_declared(ix, *id, whole, apart, cmd)? {
                // A declared mass that cannot be spread over the closed bodies it covers leaves
                // them, and so the part, unknown, as every other reader has them.
                let unspread = by.is_some_and(|by| self.declared.volume_below(by) > 0.0 && self.declared.density(by).is_none());
                match self.declared.of(k) {
                    Some(_) if by == Some(k) && unspread => made.status = MassStatus::Unknown,
                    Some(d) if by == Some(k) => {
                        made.status = made.status.max(MassStatus::Declared);
                        mass += d.mass_g * n as f64;
                        if !made.sources.contains(&d.source) {
                            made.sources.push(d.source.clone());
                        }
                    }
                    Some(_) if !made.nested.contains(&k) => made.nested.push(k),
                    _ => {}
                }
                if self.declared.on_make().contains(&k) && !made.on_make.contains(&k) {
                    made.on_make.push(k);
                }
                let covered = by.is_some();
                let mut carried_inside = false;
                for b in self.own(k) {
                    if b.closed && seen.insert(b.name.clone()) {
                        let mut kept = b.clone();
                        if covered {
                            kept.status = if unspread { MassStatus::Unknown } else { MassStatus::Declared };
                        }
                        made.bodies.push(kept);
                    }
                    if covered {
                        carried_inside |= b.source.is_some() || b.mismatch.is_some();
                        continue;
                    }
                    made.status = made.status.max(b.status);
                    mass += b.mass.unwrap_or_default() * n as f64;
                    if let Some(source) = &b.source
                        && !made.sources.contains(source)
                    {
                        made.sources.push(source.clone());
                    }
                }
                // A linked design's declarations inside a declared part are not counted either.
                if carried_inside && !made.nested.contains(&k) {
                    made.nested.push(k);
                }
            }
            if i == 0 {
                made.mass = Some(mass);
            }
        }
        if !matches!(made.status, MassStatus::Measured | MassStatus::Assumed | MassStatus::Declared) {
            made.mass = None;
        }
        if made.mass.is_some_and(|m| !m.is_finite()) {
            return Err(bad(cmd, "a row's mass exceeds the supported numeric range"));
        }
        Ok(made)
    }

    /// The definitions one `root` stands for, each with how many of it one `root` holds (`root`
    /// itself once): with `whole`, everything placed below it at any depth except references and
    /// what they hold (and with `apart`, purchased parts and what they hold); without, the phantoms
    /// placed in it and in them, whose own bodies count where they are placed. Each comes with the
    /// outermost declared bought part it is below (or is), from `root` down, which covers its
    /// bodies; a definition both below a declared part and outside one is counted under each.
    fn below_declared(&self, ix: &Index, root: u64, whole: bool, apart: bool, cmd: &str) -> Result<BTreeMap<(u64, Option<u64>), u64>> {
        let by = |c: u64, outer: Option<u64>| outer.or_else(|| self.declared.of(c).map(|d| d.component));
        let first = by(root, None);
        let mut out = BTreeMap::from([((root, first), 1u64)]);
        let mut placed = 0usize;
        let mut stack: Vec<(u64, u64, usize, Option<u64>)> = vec![(root, 1, 0, first)];
        while let Some((comp, n, depth, outer)) = stack.pop() {
            for child in ix.children.get(&comp).into_iter().flatten() {
                placed += 1;
                if depth >= MAX_DEPTH || placed > MAX_PLACEMENTS {
                    return Err(bad(cmd, format!("the assembly is deeper than {MAX_DEPTH} levels or has more than {MAX_PLACEMENTS} placements")));
                }
                let stands_for = match ix.bom_type(*child) {
                    BomType::Reference => false,
                    BomType::Purchased if apart => false,
                    BomType::Phantom => true,
                    _ => whole,
                };
                if stands_for {
                    let inner = by(*child, outer);
                    let held = out.entry((*child, inner)).or_default();
                    *held = held.saturating_add(n);
                    stack.push((*child, n, depth + 1, inner));
                }
            }
        }
        Ok(out)
    }

    /// Two definitions' facts, each worked out once.
    fn facts(&mut self, a: u64, b: u64) -> (Option<&Facts>, Option<&Facts>) {
        for id in [a, b] {
            if !self.facts.contains_key(&id) {
                let facts = self.facts_of(id);
                self.facts.insert(id, facts);
            }
        }
        (self.facts.get(&a), self.facts.get(&b))
    }

    fn facts_of(&mut self, id: u64) -> Facts {
        let s = self.s;
        let state = Arc::clone(&self.state);
        let found = self.contents(id);
        let bodies = found.map(|c| c.bodies.as_slice()).unwrap_or_default();
        let mut contents: Vec<Named> = found.into_iter().flat_map(|c| &c.placed).map(|c| named(s, *c)).collect();
        contents.sort();
        contents.dedup();
        // What each body is made of: its own material, else its part material.
        let material = |i: &usize| state.bodies.get(*i).map(|b| s.doc.model_body_material(b).unwrap_or_default());
        let mut materials: Vec<String> = bodies.iter().filter_map(|(i, _, _)| material(i)).collect();
        materials.sort();
        let mut held: Vec<String> = bodies.iter().filter(|(_, _, scope)| *scope != BodyScope::Own).filter_map(|(i, _, _)| material(i)).collect();
        held.sort();
        let (m, properties) = match definition(s, id) {
            Some((_, m, properties)) => (Some(m), properties.cloned().unwrap_or_default()),
            None => (None, BTreeMap::new()),
        };
        let text = |f: fn(&Metadata) -> Option<&str>| m.and_then(f).unwrap_or_default().to_string();
        Facts {
            description: text(Metadata::description),
            revision: text(Metadata::revision),
            materials,
            held,
            finish: text(Metadata::finish),
            process: text(Metadata::process),
            properties,
            mass: self.declared.of(id).map(|d| d.mass_g),
            contents,
        }
    }

    /// A definition's contents measured in its own frame, worked out once; `None` when one could
    /// not be measured.
    fn shape(&mut self, id: u64) -> Option<&[(BodyMeasure, BodyScope)]> {
        if !self.shapes.contains_key(&id) {
            let (s, state) = (self.s, Arc::clone(&self.state));
            let measured = self
                .contents(id)
                .and_then(|c| c.bodies.iter().map(|(i, at, scope)| measure_at(s, state.bodies.get(*i)?, at).map(|m| (m, *scope))).collect());
            self.shapes.insert(id, measured);
        }
        self.shapes.get(&id).and_then(Option::as_deref)
    }

    /// Whether the contents measure the same in their own frames, optionally checking which
    /// bodies count toward a row when its children are listed separately.
    fn same_shape(&mut self, a: u64, b: u64, match_scope: bool) -> bool {
        for id in [a, b] {
            self.shape(id);
        }
        let (Some(Some(x)), Some(Some(y))) = (self.shapes.get(&a), self.shapes.get(&b)) else { return false };
        if x.len() != y.len() {
            return false;
        }
        let mut left: Vec<_> = y.iter().collect();
        for (m, scope) in x {
            match left.iter().position(|(o, other_scope)| (!match_scope || scope == other_scope) && same_measure(m, o)) {
                Some(i) => {
                    left.swap_remove(i);
                }
                None => return false,
            }
        }
        true
    }

    /// The design file a definition is linked to.
    fn link(&self, id: u64) -> Option<PathBuf> {
        self.s.doc.links.get(&id).map(|l| absolute(&resolve(self.s.path.as_deref(), &l.path)))
    }

    /// Whether two definitions with one part number are one part.
    fn same_part(&mut self, a: u64, b: u64) -> bool {
        if self.link(a).is_some_and(|l| self.link(b).as_ref() == Some(&l)) {
            return true;
        }
        let parts = &self.s.doc.parts;
        if parts.get(&a).is_some_and(|p| parts.get(&b) == Some(p)) {
            return true;
        }
        let (x, y) = self.facts(a, b);
        x.is_some() && x == y && self.same_shape(a, b, true)
    }

    /// What differs between two definitions, in the order `differs` lists it: for one part on rows
    /// of its own (`one`), only what tells those rows apart: what its contents are made of, their
    /// bill of materials types, what they are called and their geometry. Bill of materials types
    /// differ when the definitions' own do, or when both hold parts and the types of those differ
    /// (a kit and a part alone differ in contents, not type).
    fn differs(&mut self, a: u64, b: u64, one: bool) -> Vec<&'static str> {
        let mut out = Vec::new();
        let same_geometry = self.same_shape(a, b, false);
        for id in [a, b] {
            self.contents(id);
        }
        let types = |id: u64| self.contents.get(&id).and_then(Option::as_ref).map(|c| &c.types);
        let other_types = match (types(a), types(b)) {
            (Some((x, xs)), Some((y, ys))) => x != y || (!xs.is_empty() && !ys.is_empty() && xs != ys),
            (x, y) => x.is_some() != y.is_some(),
        };
        if other_types || (same_geometry && !self.same_shape(a, b, true)) {
            out.push("bom_type");
        }
        if let (Some(x), Some(y)) = self.facts(a, b) {
            // One part's own description and the like are one row's; what it holds may differ. Held
            // bodies of their own count differ in contents or geometry, not material.
            let materials = if one { x.held.len() != y.held.len() || x.held == y.held } else { x.materials == y.materials };
            let fields = [
                ("description", one || x.description == y.description),
                ("revision", one || x.revision == y.revision),
                ("material", materials),
                ("finish", one || x.finish == y.finish),
                ("process", one || x.process == y.process),
                ("mass", one || x.mass == y.mass),
                ("properties", one || x.properties == y.properties),
            ];
            for (field, same) in fields {
                if !same {
                    out.push(field);
                }
            }
            if x.contents != y.contents {
                out.push("contents");
            }
        }
        if !same_geometry {
            out.push("geometry");
        }
        out
    }

    /// Each of `ids` that has a part number, and the definition that stands for its part: the
    /// first (lowest id) of the definitions with that number it is one part with.
    fn identify(&mut self, ids: impl Iterator<Item = u64>) -> BTreeMap<u64, u64> {
        let mut by_number: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for id in ids {
            if let Some(pn) = part_number(self.s, id) {
                by_number.entry(pn).or_default().push(id);
            }
        }
        let mut out = BTreeMap::new();
        for members in by_number.into_values() {
            out.extend(self.classes(members));
        }
        out
    }

    /// Each of `members` and the definition that stands for its part among them: the first (lowest
    /// id) of those it is one part with, directly or through others. Only definitions that could
    /// be one part are compared: those linked to a file or of a standard size with each other, and
    /// any two with equal facts, as many bodies and volumes that add up alike within what
    /// [`same_measure`] allows. So a kit of many different parts is not compared pair by pair.
    fn classes(&mut self, mut members: Vec<u64>) -> BTreeMap<u64, u64> {
        members.sort_unstable();
        members.dedup();
        // One definition is its own part: nothing to compare, so nothing is measured.
        if members.len() < 2 {
            return members.into_iter().map(|m| (m, m)).collect();
        }
        // Each member's class, as the index of a member with a lower index in it.
        let mut root: Vec<usize> = (0..members.len()).collect();
        // Joins the classes of the members at `i` and `j` (`i` lower) when they are one part.
        let join = |parts: &mut Self, root: &mut Vec<usize>, i: usize, j: usize| {
            let (ci, cj) = (class_of(root, i), class_of(root, j));
            if ci != cj
                && let (Some(a), Some(b)) = (members.get(i), members.get(j))
                && parts.same_part(*a, *b)
                && let Some(r) = root.get_mut(ci.max(cj))
            {
                *r = ci.min(cj);
            }
        };
        let sourced: Vec<usize> =
            (0..members.len()).filter(|i| members.get(*i).is_some_and(|id| self.link(*id).is_some() || self.s.doc.parts.contains_key(id))).collect();
        for (k, i) in sourced.iter().enumerate() {
            for j in sourced.iter().skip(k + 1) {
                join(self, &mut root, *i, *j);
            }
        }
        // The others by their facts and number of bodies; in each, by the bodies' total volume.
        let mut groups: BTreeMap<(String, usize), Vec<(f64, f64, usize)>> = BTreeMap::new();
        for (i, id) in members.iter().enumerate() {
            let facts = match self.facts(*id, *id) {
                (Some(f), _) => format!("{f:?}"),
                _ => continue,
            };
            let Some(shape) = self.shape(*id) else { continue };
            let volume: f64 = shape.iter().map(|(m, _)| m.volume).sum();
            let size: f64 = shape.iter().map(|(m, _)| m.volume.abs()).sum();
            groups.entry((facts, shape.len())).or_default().push((volume, size, i));
        }
        for ((_, bodies), mut group) in groups {
            group.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Bodies alike within `same_measure` have volumes within this of each other in all.
            let tolerance = 1e-4 * (bodies as f64 + group.iter().map(|g| g.1).fold(0.0, f64::max));
            for (k, (v, _, i)) in group.iter().enumerate() {
                for (_, _, j) in group.iter().skip(k + 1).take_while(|(w, ..)| w - v <= tolerance) {
                    join(self, &mut root, (*i).min(*j), (*i).max(*j));
                }
            }
        }
        members.iter().enumerate().filter_map(|(i, id)| members.get(class_of(&root, i)).map(|first| (*id, *first))).collect()
    }
}

fn rows(
    s: &Session,
    ix: &Index,
    counts: &BTreeMap<u64, u64>,
    group: Group,
    kits: &BTreeMap<u64, BTreeMap<u64, u64>>,
    same: &BTreeMap<u64, u64>,
    alike: &BTreeMap<u64, u64>,
) -> Vec<Row> {
    let mut grouped: BTreeMap<(String, String, u64, BomType), Row> = BTreeMap::new();
    for (id, n) in counts {
        let Some((name, m, properties)) = definition(s, *id) else { continue };
        let part_number = m.part_number().unwrap_or_default().to_string();
        let kit = kits.get(id).cloned().unwrap_or_default();
        let bom_type = ix.bom_type(*id);
        // Without a part number a definition is its own row; with one, each part (`same`) is a
        // row. Parts with different contents (a bolt with or without its nut) or different bill
        // of materials types are different rows.
        let k = match group {
            Group::PartNumber if !part_number.is_empty() => {
                (part_number.clone(), kit_key(s, ix, &kit, same, alike), same.get(id).copied().unwrap_or(*id), bom_type)
            }
            _ => (String::new(), String::new(), *id, bom_type),
        };
        let row = grouped.entry(k).or_insert_with(|| Row {
            part_number: part_number.clone(),
            description: String::new(),
            revision: String::new(),
            process: String::new(),
            finish: String::new(),
            bom_type,
            count: 0,
            components: Vec::new(),
            names: Vec::new(),
            properties: BTreeMap::new(),
            kit,
        });
        row.count += n;
        row.components.push(*id);
        if !row.names.iter().any(|n| n == name) {
            row.names.push(name.to_string());
        }
        for (field, value) in [
            (&mut row.description, m.description()),
            (&mut row.revision, m.revision()),
            (&mut row.process, m.process()),
            (&mut row.finish, m.finish()),
        ] {
            if field.is_empty() {
                *field = value.unwrap_or_default().to_string();
            }
        }
        for (k, v) in properties.into_iter().flatten() {
            row.properties.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    let mut out: Vec<Row> = grouped.into_values().collect();
    // By part number, its digits read as numbers; rows without one after them, by name.
    out.sort_by(|a, b| {
        a.part_number
            .is_empty()
            .cmp(&b.part_number.is_empty())
            .then_with(|| natural(&a.part_number, &b.part_number))
            .then_with(|| (&a.names, &a.components).cmp(&(&b.names, &b.components)))
    });
    out
}

/// Text in natural order: a run of digits compares by its value (PN-2 before PN-10, however long
/// the run), anything else byte by byte; text that compares equal so (PN-040 and PN-40) is
/// ordered byte by byte, so different text is never equal.
fn natural(a: &str, b: &str) -> Ordering {
    let digits = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (dx, dy) = (digits(x), digits(y));
                let (nx, rest_x) = x.split_at_checked(dx).unwrap_or((x, &[]));
                let (ny, rest_y) = y.split_at_checked(dy).unwrap_or((y, &[]));
                // The value: without leading zeros, a longer run is larger.
                let value = |n: &[u8]| -> Vec<u8> { n.iter().skip_while(|c| **c == b'0').copied().collect() };
                let (vx, vy) = (value(nx), value(ny));
                let order = vx.len().cmp(&vy.len()).then_with(|| vx.cmp(&vy));
                if order != Ordering::Equal {
                    return order;
                }
                (x, y) = (rest_x, rest_y);
            }
            (Some(p), Some(q)) if p != q => return p.cmp(q),
            _ => {
                x = x.get(1..).unwrap_or_default();
                y = y.get(1..).unwrap_or_default();
            }
        }
    }
}

/// Whether two texts say the same, but for case and surrounding spaces.
fn same_text(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// A CSV field, always quoted.
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// A CSV data field: quoted, and after a `'` when it starts like a spreadsheet formula (`=`, `+`,
/// `-`, `@`, a tab or a carriage return), so a spreadsheet shows the text instead of working it out.
fn cell(s: &str) -> String {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { quote(&format!("'{s}")) } else { quote(s) }
}

/// The CSV's columns, today's six first so readers that go by position still find them, then
/// `prop:<name>` per free property.
const CSV_COLUMNS: [&str; 19] = [
    "item",
    "part_number",
    "description",
    "revision",
    "count",
    "definition",
    "unit",
    "make_or_buy",
    "process",
    "material",
    "grade_source",
    "material_status",
    "thickness_mm",
    "finish",
    "mass_g",
    "mass_status",
    "bom_type",
    "conflict",
    "files",
];

/// A JSON value as one CSV field: text as it is, null as nothing, a list `; ` between its items.
fn field_text(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        Value::Array(items) => items.iter().map(field_text).collect::<Vec<_>>().join("; "),
        v => v.to_string(),
    }
}

/// The bill of materials as CSV: a UTF-8 byte order mark (so a spreadsheet reads the text as
/// UTF-8), [`CSV_COLUMNS`], then a `prop:<name>` column per free property by name; every field
/// quoted, a data field that starts like a formula after a `'` ([`cell`]), lines ending in LF.
/// `conflict` names, for a line (a row, or a part in a row's kit) whose part number other parts
/// use too, the other lines with that number (`; ` between them).
fn csv(rows: &[Value], conflicts: &[BomConflict]) -> String {
    let properties: BTreeSet<&str> = rows.iter().filter_map(|r| r["properties"].as_object()).flat_map(|p| p.keys()).map(String::as_str).collect();
    let mut out = String::from('\u{feff}');
    let header: Vec<String> = CSV_COLUMNS.into_iter().map(quote).chain(properties.iter().map(|p| quote(&format!("prop:{p}")))).collect();
    out.push_str(&header.join(","));
    out.push('\n');
    let lines: Vec<&Value> = rows.iter().flat_map(|r| std::iter::once(r).chain(r["children"].as_array().into_iter().flatten())).collect();
    // Each line of a conflict, by its item as text (`2`, `2.1`): every line with the number is one.
    let mut others: BTreeMap<String, String> = BTreeMap::new();
    for c in conflicts {
        let items: Vec<String> = lines.iter().filter(|l| l["part_number"] == c.part_number.as_str()).map(|l| field_text(&l["item"])).collect();
        for item in &items {
            let rest: Vec<&str> = items.iter().filter(|i| *i != item).map(String::as_str).collect();
            others.insert(item.clone(), rest.join("; "));
        }
    }
    for r in lines {
        let mut fields: Vec<String> = Vec::with_capacity(CSV_COLUMNS.len() + properties.len());
        for c in CSV_COLUMNS {
            fields.push(match c {
                "conflict" => cell(others.get(&field_text(&r["item"])).map_or("", String::as_str)),
                c => cell(&field_text(&r[c])),
            });
        }
        fields.extend(properties.iter().map(|p| cell(&field_text(&r["properties"][*p]))));
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

/// A part in a row's kit (`group_children`), as [`conflicts`] compares it with the rows.
struct KitPart {
    /// Its row's item.
    row: usize,
    /// Its own, such as `2.1`.
    item: String,
    part_number: String,
    bom_type: BomType,
    components: Vec<u64>,
}

/// The part numbers among `rows` and the parts in their kits (`kit_parts`) that name more than one
/// thing: different parts share it (by the parts `same` found), or one part is a row or a kit's
/// part of different bill of materials types, or on rows of different kits (`kits`, each row's).
/// Each with its rows, its kits' parts, their definitions and what differs.
fn conflicts(
    parts: &mut Parts<'_>,
    rows: &[BomRow],
    kits: &[String],
    kit_parts: &[KitPart],
    same: &BTreeMap<u64, u64>,
    cmd: &str,
) -> Result<Vec<BomConflict>> {
    /// A row, or a part in a row's kit: its row, its own item (a kit's part), its definitions, its
    /// bill of materials type and, for a row, its kit.
    struct Line<'a> {
        row: usize,
        child: Option<&'a str>,
        components: &'a [u64],
        bom_type: &'a str,
        kit: Option<&'a str>,
    }
    let mut by_number: BTreeMap<&str, Vec<Line<'_>>> = BTreeMap::new();
    for (row, kit) in rows.iter().zip(kits).filter(|(r, _)| !r.part_number.is_empty()) {
        let line = Line { row: row.item, child: None, components: &row.components, bom_type: row.bom_type.as_str(), kit: Some(kit.as_str()) };
        by_number.entry(row.part_number.as_str()).or_default().push(line);
    }
    for k in kit_parts.iter().filter(|k| !k.part_number.is_empty()) {
        let line = Line { row: k.row, child: Some(k.item.as_str()), components: &k.components, bom_type: k.bom_type.as_str(), kit: None };
        by_number.entry(k.part_number.as_str()).or_default().push(line);
    }
    // The part a definition is, by the definition that stands for it.
    let part = |c: &u64| same.get(c).copied().unwrap_or(*c);
    // The numbers to compare, each with its lines, definitions, types and the definitions to
    // compare, so that the pairs are counted before any is compared.
    let mut numbers = Vec::new();
    for (number, shared) in by_number {
        // Each definition once, in the order of its lines.
        let mut listed: HashSet<u64> = HashSet::new();
        let components: Vec<u64> = shared.iter().flat_map(|l| l.components.iter().copied()).filter(|c| listed.insert(*c)).collect();
        let named: BTreeSet<u64> = components.iter().map(part).collect();
        let types: BTreeSet<&str> = shared.iter().map(|l| l.bom_type).collect();
        let kits: BTreeSet<&str> = shared.iter().filter_map(|l| l.kit).collect();
        if named.len() < 2 && types.len() < 2 && kits.len() < 2 {
            continue;
        }
        // Each line by its first definition (a line's definitions are one part), once per part,
        // type and kit: lines alike in all three add nothing to compare. For one part on two
        // lines, only what tells them apart.
        let mut seen: BTreeSet<(u64, &str, Option<&str>)> = BTreeSet::new();
        let mut firsts: Vec<u64> =
            shared.iter().filter_map(|l| l.components.first().filter(|c| seen.insert((part(c), l.bom_type, l.kit))).copied()).collect();
        firsts.sort_unstable();
        firsts.dedup();
        numbers.push((number, shared, components, types, firsts));
    }
    // A window watching the bill of materials (as Properties is watched) sees how far the
    // comparing is, and stops it every few hundred pairs.
    let watch = solidcraft_kernel::watch::current();
    let total: usize = numbers.iter().map(|n| n.4.len() * n.4.len().saturating_sub(1) / 2).sum();
    let look = |done: usize| -> Result<()> {
        if let Some(w) = &watch {
            if w.cancelled() {
                return Err(bad(cmd, "cancelled"));
            }
            w.progress("bom_conflicts", done, total);
        }
        Ok(())
    };
    let mut done = 0;
    let mut out = Vec::new();
    for (number, shared, components, types, firsts) in numbers {
        // `bom_type` is here because one part number on two rows is never silent: a part bought on
        // one row and made on another, or kits whose contents differ in type, are a conflict too;
        // kits whose contents are called otherwise differ in `contents`, in shape in `geometry`.
        let order = ["description", "revision", "material", "finish", "process", "mass", "properties", "contents", "geometry", "bom_type"];
        let mut found: Vec<&'static str> = Vec::new();
        for (i, a) in firsts.iter().enumerate() {
            for b in firsts.iter().skip(i + 1) {
                if done % PAIRS_PER_LOOK == 0 {
                    look(done)?;
                }
                done += 1;
                for field in parts.differs(*a, *b, part(a) == part(b)) {
                    if !found.contains(&field) {
                        found.push(field);
                    }
                }
            }
        }
        // Nothing compared tells them apart (kits that differ only in parts without bodies): what
        // splits them still differs, never a conflict that names nothing.
        if found.is_empty() {
            found.push(if types.len() > 1 { "bom_type" } else { "contents" });
        }
        let differs: Vec<String> = order.iter().filter(|f| found.contains(f)).map(|f| f.to_string()).collect();
        let mut rows: Vec<usize> = shared.iter().map(|l| l.row).collect();
        rows.sort_unstable();
        rows.dedup();
        let mut items: HashSet<&str> = HashSet::new();
        let children: Vec<String> = shared.iter().filter_map(|l| l.child).filter(|c| items.insert(*c)).map(str::to_string).collect();
        out.push(BomConflict { part_number: number.to_string(), rows, children, components, differs });
    }
    look(done)?;
    // In the order of their first rows.
    out.sort_by_key(|c| c.rows.first().copied().unwrap_or_default());
    Ok(out)
}

/// Pairs compared between two looks at the watch over a bill of materials ([`conflicts`]).
const PAIRS_PER_LOOK: usize = 256;

/// The kits' parts without a part number, each by the definition that stands for its part, in the
/// kits that copies could make one: those of rows that would otherwise be one (one part number,
/// part and type) yet hold different definitions. Elsewhere such a part stands for itself, so a
/// kit alone is never compared part by part.
fn alike(parts: &mut Parts<'_>, ix: &Index, kits: &BTreeMap<u64, BTreeMap<u64, u64>>, same: &BTreeMap<u64, u64>) -> BTreeMap<u64, u64> {
    let s = parts.s;
    let mut rows: BTreeMap<(String, u64, BomType), Vec<&BTreeMap<u64, u64>>> = BTreeMap::new();
    for (id, kit) in kits {
        if let Some(pn) = part_number(s, *id) {
            rows.entry((pn, same.get(id).copied().unwrap_or(*id), ix.bom_type(*id))).or_default().push(kit);
        }
    }
    let itself = BTreeMap::new();
    let mut loose: Vec<u64> = Vec::new();
    for kits in rows.values().filter(|k| k.len() > 1) {
        let keys: BTreeSet<String> = kits.iter().map(|k| kit_key(s, ix, k, same, &itself)).collect();
        if keys.len() > 1 {
            loose.extend(kits.iter().flat_map(|k| k.keys().copied()).filter(|id| part_number(s, *id).is_none()));
        }
    }
    parts.classes(loose)
}

/// Refuses to go on when a window that watches this bill of materials (as Properties watches its
/// measuring) no longer wants it.
fn stopped(cmd: &str) -> Result<()> {
    if solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) { Err(bad(cmd, "cancelled")) } else { Ok(()) }
}

fn bom(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.bom";
    let root = if p.get("component").is_some_and(|v| !v.is_null()) { component_id(s, p, cmd)? } else { 0 };
    let o = options(p, cmd)?;
    let ix = Index::new(s);
    let (mut out, _) = build(s, &ix, root, o, cmd)?;
    if let Some(path) = str_(p, "path") {
        let format = match str_(p, "format").map(str::to_ascii_lowercase) {
            Some(f) => f,
            None if path.to_ascii_lowercase().ends_with(".json") => "json".into(),
            None if path.to_ascii_lowercase().ends_with(".csv") => "csv".into(),
            None => return Err(bad(cmd, "`path` must end in .csv or .json, or give `format`")),
        };
        let text = file_text(&out, &format, cmd)?;
        stopped(cmd)?;
        solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        out.path = Some(path.to_string());
        out.format = Some(format);
    }
    serde_json::to_value(out).map_err(|e| bad(cmd, e.to_string()))
}

/// The bill of materials as a file's text: `csv` or `json` (the reply's rows, totals, conflicts
/// and warnings).
fn file_text(out: &Bom, format: &str, cmd: &str) -> Result<String> {
    let rows = out.rows.iter().map(|r| serde_json::to_value(r).map_err(|e| bad(cmd, e.to_string()))).collect::<Result<Vec<Value>>>()?;
    match format {
        "csv" => Ok(csv(&rows, &out.conflicts)),
        "json" => serde_json::to_string_pretty(&json!({"rows": rows, "total_occurrences": out.total_occurrences, "total_mass_g": out.total_mass_g,
            "known_mass_g": out.known_mass_g, "unknown_mass_rows": out.unknown_mass_rows, "conflicts": out.conflicts,
            "warnings": out.warnings}))
        .map_err(|e| bad(cmd, e.to_string())),
        other => Err(bad(cmd, format!("unknown format `{other}` (csv or json)"))),
    }
}

/// The bill of materials of `root` as `o` asks, with the parts it was worked out from (what each
/// row's definitions hold, for a release package's files).
fn build<'a>(s: &'a Session, ix: &'a Index, root: u64, o: Options, cmd: &str) -> Result<(Bom, Parts<'a>)> {
    let mut counts = counts(ix, root, o.levels, o.fold, Walk::Listed, cmd)?;
    // The design's own bodies are a part too: one row, from the design's properties (#20).
    if root == 0 && ix.owners.contains(&0) {
        counts.insert(0, 1);
    }
    // Folding: what one of each numbered part holds, as parts at any depth. Inseparable parts
    // list only purchased descendants; purchased parts keep all their contents out of the list.
    let mut kits: BTreeMap<u64, BTreeMap<u64, u64>> = BTreeMap::new();
    if o.fold {
        for id in counts.keys().filter(|id| ix.numbered.contains(id)) {
            let walk = match ix.bom_type(*id) {
                BomType::Normal => Walk::Listed,
                BomType::Inseparable => Walk::Purchased,
                _ => continue,
            };
            let kit = self::counts(ix, *id, Levels::Flat, false, walk, cmd)?;
            if !kit.is_empty() {
                kits.insert(*id, kit);
            }
        }
    }
    stopped(cmd)?;
    let mut parts = Parts::new(s, ix);
    // One part wherever it is: the rows' definitions and their kits' parts with a part number, each
    // by the definition that stands for its part.
    let same = parts.identify(counts.keys().copied().chain(kits.values().flat_map(|k| k.keys().copied())));
    stopped(cmd)?;
    let alike = alike(&mut parts, ix, &kits, &same);
    stopped(cmd)?;
    let mut total: u64 = 0;
    let found_rows = rows(s, ix, &counts, o.group, &kits, &same, &alike);
    let mut rows: Vec<BomRow> = Vec::with_capacity(found_rows.len());
    let mut kit_keys: Vec<String> = Vec::with_capacity(found_rows.len());
    let mut kit_parts: Vec<KitPart> = Vec::new();
    // Each problem once, with every row it concerns, in the order of its code (and the bodies it
    // names so far).
    let mut found: BTreeMap<BomWarningCode, (BomWarning, HashSet<String>)> = BTreeMap::new();
    // What a declared-mass warning adds to its rows' components (the inner parts it names) and its
    // details, merged in after the rows.
    let mut declared: BTreeMap<BomWarningCode, (Vec<u64>, Vec<String>)> = BTreeMap::new();
    for (i, r) in found_rows.into_iter().enumerate() {
        stopped(cmd)?;
        let item = i + 1;
        total += r.count;
        kit_keys.push(kit_key(s, ix, &r.kit, &same, &alike));
        let children = if r.kit.is_empty() {
            None
        } else {
            let kit = self::rows(s, ix, &r.kit, Group::PartNumber, &BTreeMap::new(), &same, &alike);
            let mut children = Vec::with_capacity(kit.len());
            for (j, c) in kit.into_iter().enumerate() {
                let count = c.count.saturating_mul(r.count);
                total += count;
                let child = format!("{item}.{}", j + 1);
                kit_parts.push(KitPart {
                    row: item,
                    item: child.clone(),
                    part_number: c.part_number.clone(),
                    bom_type: c.bom_type,
                    components: c.components.clone(),
                });
                children.push(BomChild {
                    item: child,
                    make_or_buy: make_or_buy(s, c.bom_type, &c.components),
                    part_number: c.part_number,
                    description: c.description,
                    revision: c.revision,
                    bom_type: c.bom_type.as_str().to_string(),
                    each: c.count,
                    count,
                    definition: c.names.join("; "),
                    unit: UNIT.to_string(),
                });
            }
            Some(children)
        };
        let made = parts.made(ix, o, &r.components, cmd)?;
        let make_or_buy = make_or_buy(s, r.bom_type, &r.components);
        let mut note = |code: BomWarningCode, bodies: Vec<String>| {
            let (w, named) = found.entry(code).or_insert_with(|| {
                (BomWarning { code, rows: Vec::new(), components: Vec::new(), bodies: Vec::new(), details: Vec::new() }, HashSet::new())
            });
            w.rows.push(item);
            w.components.extend(&r.components);
            for b in bodies {
                if named.insert(b.clone()) {
                    w.bodies.push(b);
                }
            }
        };
        let material = made.material();
        let material_status = made.material_status();
        match material_status {
            MaterialStatus::NoMaterial => note(BomWarningCode::MaterialNone, made.names(|b| b.material.is_none())),
            MaterialStatus::Generic => note(BomWarningCode::MaterialGeneric, made.names(|b| b.material.is_some() && b.grade.is_none())),
            MaterialStatus::Mixed => note(BomWarningCode::MaterialMixed, made.names(|b| b.material.is_none())),
            MaterialStatus::Grade | MaterialStatus::NotApplicable => {}
        }
        // A grade typed in, not taken from the reviewed grade library.
        let unreviewed = made.names(|b| b.grade.as_ref().is_some_and(|(_, source)| *source == GradeSource::User));
        if !unreviewed.is_empty() {
            note(BomWarningCode::MaterialGradeUnreviewed, unreviewed);
        }
        // A free property's value, when it has one.
        let free = |key: &str| r.properties.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
        // The free property `material` names what the part should be made of: every body with a
        // material must be made of it, named by the material's name or its grade, and one must be.
        if let Some(named) = free("material") {
            let mut with_material = made.bodies.iter().filter(|b| b.material.is_some()).peekable();
            if with_material.peek().is_none() || with_material.any(|b| !b.named_by(named)) {
                note(BomWarningCode::MaterialPropertyMismatch, made.names(|b| !b.named_by(named)));
            }
        }
        // The part property counts; a free property of that name fills it when it is empty.
        let [finish, process] = [
            (&r.finish, FINISH, BomWarningCode::FinishMissing, BomWarningCode::FinishPropertyMismatch),
            (&r.process, PROCESS, BomWarningCode::ProcessMissing, BomWarningCode::ProcessPropertyMismatch),
        ]
        .map(|(fixed, key, missing, mismatch)| {
            let loose = free(key);
            let value = if fixed.trim().is_empty() { loose.unwrap_or_default().to_string() } else { fixed.clone() };
            if make_or_buy == MakeOrBuy::Make && value.trim().is_empty() {
                note(missing, Vec::new());
            }
            if !fixed.trim().is_empty() && loose.is_some_and(|f| !same_text(f, fixed)) {
                note(mismatch, Vec::new());
            }
            value
        });
        // A library grade made by some processes only (a laser-sintering powder), on a part made
        // by another; an empty process is `process_missing`'s.
        if !process.trim().is_empty() {
            let other = made.names(|b| !b.processes.is_empty() && !b.processes.iter().any(|p| same_text(p, &process)));
            if !other.is_empty() {
                note(BomWarningCode::MaterialProcessMismatch, other);
            }
        }
        // A body a linked design's contradicted declaration leaves unknown is that warning's.
        let mismatched: Vec<(String, String)> = made
            .bodies
            .iter()
            .filter_map(|b| b.mismatch.as_ref().filter(|_| b.status == MassStatus::Unknown).map(|m| (b.name.clone(), m.clone())))
            .collect();
        match made.status {
            MassStatus::Unknown => {
                let unknown = made.names(|b| b.status == MassStatus::Unknown && b.mismatch.is_none());
                if !unknown.is_empty() || mismatched.is_empty() {
                    note(BomWarningCode::MassUnknown, unknown);
                }
            }
            MassStatus::Assumed => note(BomWarningCode::MassAssumed, made.names(|b| b.status == MassStatus::Assumed)),
            MassStatus::Measured | MassStatus::Declared | MassStatus::NotApplicable => {}
        }
        if !mismatched.is_empty() {
            note(BomWarningCode::MassDeclaredMismatch, mismatched.iter().map(|(b, _)| b.clone()).collect());
            let details = &mut declared.entry(BomWarningCode::MassDeclaredMismatch).or_default().1;
            for (body, text) in &mismatched {
                let text = format!("{body}: {text}");
                if !details.contains(&text) {
                    details.push(text);
                }
            }
        }
        if !made.nested.is_empty() {
            note(BomWarningCode::MassDeclaredNested, Vec::new());
            declared.entry(BomWarningCode::MassDeclaredNested).or_default().0.extend(&made.nested);
        }
        if !made.on_make.is_empty() {
            note(BomWarningCode::MassDeclaredOnMake, Vec::new());
            declared.entry(BomWarningCode::MassDeclaredOnMake).or_default().0.extend(&made.on_make);
        }
        rows.push(BomRow {
            item,
            part_number: r.part_number,
            description: r.description,
            revision: r.revision,
            count: r.count,
            definition: r.names.join("; "),
            unit: UNIT.to_string(),
            make_or_buy,
            process,
            material,
            grade_source: made.grade_source(),
            material_status,
            thickness_mm: made.thickness(),
            finish,
            mass_g: made.mass,
            mass_status: made.status,
            mass_source: made.sources.join("; "),
            bom_type: r.bom_type.as_str().to_string(),
            files: Vec::new(),
            components: r.components,
            properties: r.properties,
            children,
        });
    }
    for (code, (components, details)) in declared {
        if let Some((w, _)) = found.get_mut(&code) {
            for c in components {
                if !w.components.contains(&c) {
                    w.components.push(c);
                }
            }
            w.details = details;
        }
    }
    stopped(cmd)?;
    // The kits' parts are compared with each other and with the rows.
    let conflicts = conflicts(&mut parts, &rows, &kit_keys, &kit_parts, &same, cmd)?;
    stopped(cmd)?;
    let mut warnings: Vec<BomWarning> = conflicts
        .iter()
        .map(|c| BomWarning {
            code: BomWarningCode::PartNumberConflict,
            rows: c.rows.clone(),
            components: c.components.clone(),
            bodies: Vec::new(),
            details: Vec::new(),
        })
        .collect();
    warnings.extend(found.into_values().map(|(w, _)| w));
    // Each row's mass times its count: a total only when every row's mass is known.
    let (mut known, mut unknown_mass_rows) = (0.0, Vec::new());
    for row in &rows {
        if row.mass_status == MassStatus::Unknown {
            unknown_mass_rows.push(row.item);
        } else if let Some(mass) = row.mass_g {
            known += mass * row.count as f64;
        }
    }
    if !known.is_finite() {
        return Err(bad(cmd, "the total mass exceeds the supported numeric range"));
    }
    let out = Bom {
        component: root,
        levels: if o.levels == Levels::Top { "top" } else { "flat" }.to_string(),
        group_by: vec![if o.group == Group::Definition { "definition" } else { "part_number" }.to_string()],
        group_children: o.fold,
        path: None,
        format: None,
        rows,
        total_occurrences: total,
        total_mass_g: unknown_mass_rows.is_empty().then_some(known),
        known_mass_g: known,
        unknown_mass_rows,
        conflicts,
        warnings,
        param_warnings: Vec::new(),
    };
    Ok((out, parts))
}

/// Every row counts pieces.
const UNIT: &str = "EA";

/// `buy` for a purchased row or one of library standard parts only, else `make`.
fn make_or_buy(s: &Session, bom_type: BomType, components: &[u64]) -> MakeOrBuy {
    let standard = !components.is_empty() && components.iter().all(|c| s.doc.parts.contains_key(c));
    if bom_type == BomType::Purchased || standard { MakeOrBuy::Buy } else { MakeOrBuy::Make }
}

#[cfg(test)]
#[path = "bom_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
