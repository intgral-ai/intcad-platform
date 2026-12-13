//! Contract and result types for `assembly.bom` in `cmd/bom.rs` (#11075).

use std::borrow::Cow;
use std::collections::BTreeMap;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::mass_properties::MassStatus;

/// The bill of materials below a component: its parts, counted through subassemblies, by part
/// number. Each component's bom type counts: a phantom has no row (what it holds counts where it
/// is placed), a reference counts nowhere, and a purchased or inseparable component is one row.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BomParams {
    /// The component, by id or name (default: the design).
    #[serde(default, deserialize_with = "component")]
    #[schemars(schema_with = "component_schema")]
    pub component: Option<String>,
    /// `flat` (the default): every part at any depth, counted through its subassemblies; `top`:
    /// the component's direct children, subassemblies as one row each.
    #[serde(default, deserialize_with = "levels")]
    #[schemars(schema_with = "levels_schema")]
    pub levels: Option<String>,
    #[serde(default)]
    pub group_by: Option<BomGroupBy>,
    /// A component with a part number is one row, the parts placed inside it listed under it as
    /// `children` rather than as rows of their own (default false).
    #[serde(default, deserialize_with = "group_children")]
    pub group_children: Option<bool>,
    /// Also write the bill of materials to this `.csv` or `.json` file (children as items 1.1,
    /// 1.2…). A CSV field that starts like a spreadsheet formula (`=`, `+`, `-`, `@`, a tab or a
    /// carriage return) is written after a `'`.
    #[serde(default)]
    pub path: Option<String>,
    /// With `path`: `csv` or `json`, in any case (default: from the path's extension).
    #[serde(default)]
    pub format: Option<String>,
}

/// A component's id or name, as the handler reads it, with its message; `null` is none.
fn component<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Number(n) => Ok(Some(n.to_string())),
        Value::String(s) => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("`component` must be a component id or name"))),
    }
}

fn component_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "string", "null"]})
}

/// `flat` or `top`, with the handler's message; `null` is `flat`.
fn levels<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(l) if l == "flat" || l == "top" => Ok(Some(l)),
        _ => Err(D::Error::custom(whole("`levels` is flat or top"))),
    }
}

fn levels_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"enum": ["flat", "top", null]})
}

/// `true` or `false`, with the handler's message; `null` is `false`.
fn group_children<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole("`group_children` is true or false"))),
    }
}

/// What makes two components one row: `part_number` (the default; components without a part
/// number get a row per definition) or `definition`, as a word or a one-item list, with the
/// handler's messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BomGroupBy(pub String);

impl<'de> Deserialize<'de> for BomGroupBy {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let key = |g: String| match g.as_str() {
            "part_number" | "definition" => Ok(BomGroupBy(g)),
            o => Err(D::Error::custom(whole(format!("can't group by `{o}` (part_number or definition)")))),
        };
        let shape = || D::Error::custom(whole("`group_by` is [\"part_number\"] or [\"definition\"]"));
        match Value::deserialize(d)? {
            Value::String(g) => key(g),
            Value::Array(a) => match <[Value; 1]>::try_from(a) {
                Ok([Value::String(g)]) => key(g),
                _ => Err(shape()),
            },
            _ => Err(shape()),
        }
    }
}

impl JsonSchema for BomGroupBy {
    fn schema_name() -> Cow<'static, str> {
        "BomGroupBy".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let key = serde_json::json!({"enum": ["part_number", "definition"]});
        json_schema!({
            "description": "What makes two components one row: part_number (the default; components without a part number get a row per definition) or definition, as a word or a one-item list.",
            "anyOf": [key, {"type": "array", "items": key, "minItems": 1, "maxItems": 1}]
        })
    }
}

/// What `assembly.bom` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Bom {
    /// The component listed, by id (0: the design).
    pub component: u64,
    /// `flat` or `top`.
    pub levels: String,
    /// `["part_number"]` or `["definition"]`.
    pub group_by: Vec<String>,
    pub group_children: bool,
    /// With `path`: the file written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// With `path`: `csv` or `json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// The rows, by part number (digits compared as numbers, so PN-2 comes before PN-10); rows
    /// with one part number by name, and rows without one after them, by name.
    pub rows: Vec<BomRow>,
    /// How many occurrences the rows count, children included.
    pub total_occurrences: u64,
    /// The mass of everything listed, in grams: each row's `mass_g` times its count. `null` when a
    /// row's mass is unknown, never a partial sum.
    pub total_mass_g: Option<f64>,
    /// The part of the mass that is known: the rows whose `mass_g` is a number, each times its
    /// count.
    pub known_mass_g: f64,
    /// The items of the rows whose mass is unknown.
    pub unknown_mass_rows: Vec<usize>,
    /// The part numbers that name more than one thing: different parts share it, each part a row
    /// of its own, or one part is on rows of different bill of materials types or kits (empty:
    /// none).
    pub conflicts: Vec<BomConflict>,
    /// What to settle before the list goes to a shop, each problem once with the rows it concerns
    /// (empty: none).
    pub warnings: Vec<BomWarning>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Whether a row is bought or made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MakeOrBuy {
    Make,
    /// Purchased, or a size of a library standard part.
    Buy,
}

/// Whether every body of a row has a material, and every material a grade.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaterialStatus {
    /// Every body has a material, and every material has a grade (one or several grades).
    Grade,
    /// Every body has a material, and at least one material has no grade (a built-in material,
    /// or a design material without one).
    Generic,
    /// No body has a material.
    #[serde(rename = "none")]
    NoMaterial,
    /// Some bodies have a material and some do not.
    Mixed,
    /// The row has no bodies.
    NotApplicable,
}

/// One row of a bill of materials.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BomRow {
    /// Its number, from 1.
    pub item: usize,
    pub part_number: String,
    pub description: String,
    pub revision: String,
    /// How many are placed.
    pub count: u64,
    /// The components' names, `; ` between them; the design's name for its own bodies.
    pub definition: String,
    /// `EA`: each row counts pieces.
    pub unit: String,
    /// `buy` for a purchased part or a size of a library standard part, else `make`.
    pub make_or_buy: MakeOrBuy,
    /// How it is made: the part property `process`, or when that is empty a free property
    /// `process`.
    pub process: String,
    /// Its bodies' materials (each body's own, else its part material), each by its grade when it
    /// has one and else by its name, `; ` between different ones (a subassembly row: every body
    /// in it); empty when none has one.
    pub material: String,
    /// Where those grades came from: `library` (the reviewed grade library) or `user` (typed in
    /// by a person or an agent, not reviewed), `; ` between them; empty when no material has a
    /// grade.
    pub grade_source: String,
    /// `grade`, `generic`, `none`, `mixed` or `not_applicable` (no bodies).
    pub material_status: MaterialStatus,
    /// The thickness of its sheet metal bodies in mm, `; ` between different ones; empty when it
    /// has none.
    pub thickness_mm: String,
    /// Its surface treatment: the part property `finish`, or when that is empty a free property
    /// `finish`.
    pub finish: String,
    /// What one weighs, in grams: its bodies, or for a row that stands for a subassembly every
    /// body below it; `null` when that is unknown or it has no closed body.
    pub mass_g: Option<f64>,
    /// How `mass_g` is known, as its least known body: `measured`, `declared` (a bought part's
    /// declared mass, which covers every body below it), `assumed` (weighed at the default
    /// density), `unknown`, or `not_applicable` (no closed body).
    pub mass_status: MassStatus,
    /// Where its declared masses came from, `; ` between different ones; empty when none is
    /// declared. In the reply and the JSON file: the CSV keeps its columns.
    pub mass_source: String,
    /// `normal`, `purchased` or `inseparable`.
    pub bom_type: String,
    /// Its files in a release package (`file.export_release`): a made part's STEP file, then a flat
    /// pattern DXF per sheet metal body. Empty in `assembly.bom`, and for a bought part.
    pub files: Vec<String>,
    /// The components' ids; 0 for the design's own bodies.
    pub components: Vec<u64>,
    /// Their free properties, by name.
    pub properties: BTreeMap<String, String>,
    /// With `group_children`: the parts placed inside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<BomChild>>,
}

/// A part number that different parts share, or that one part has on rows of different bill of
/// materials types or kits. Definitions with one part number are one part when they are
/// placements of one definition, are linked to one design file, are one size of one standard
/// part, or measure the same (with everything placed below them) with the same properties;
/// otherwise each part is a row. With `group_children`, the parts in each row's kit count too,
/// against each other and against the rows.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BomConflict {
    pub part_number: String,
    /// The items of the rows that have it, themselves or (with `group_children`) in their kit.
    pub rows: Vec<usize>,
    /// With `group_children`, the items of the kits' parts that have it, such as `2.1`; left out
    /// when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
    /// Those rows' and kit parts' components, by id (0: the design's own bodies).
    pub components: Vec<u64>,
    /// What differs between the parts, never nothing: `description`, `revision`, `material`,
    /// `finish`, `process`, `mass`, `properties`, `contents` (the part number, description,
    /// revision, finish, process or free properties of what is placed inside them), `geometry` or
    /// `bom_type`, in that order. `bom_type` is here because one part number on two rows is never
    /// silent: a part bought on one row and made on another, or kits whose parts differ in type,
    /// are a conflict too (a kit and a part alone differ in `contents`, not type). For one part on
    /// rows of its own, only what tells the rows apart is compared: `bom_type`, `material` (of the
    /// bodies its kits hold, when they hold as many), `contents` and `geometry` (kits whose
    /// contents differ in shape).
    pub differs: Vec<String>,
}

/// What a warning is about, as a fixed word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BomWarningCode {
    /// A part number names more than one thing (one warning per number, as in `conflicts`).
    PartNumberConflict,
    /// No body of the row has a material.
    MaterialNone,
    /// Every body has a material, and some materials have no grade: the bodies whose material
    /// has none.
    MaterialGeneric,
    /// Some bodies have a material and some do not.
    MaterialMixed,
    /// A body's material has a grade typed in by a person or an agent, not taken from the
    /// reviewed grade library. It does not stop a release.
    MaterialGradeUnreviewed,
    /// The free property `material` names another material than its bodies have (neither a
    /// material's name nor its grade, in any case), or they have none.
    MaterialPropertyMismatch,
    /// A body's material is a library grade made by some processes only (a laser-sintering
    /// powder), and the row's process is none of them.
    MaterialProcessMismatch,
    /// A made part without a finish.
    FinishMissing,
    /// A made part without a process.
    ProcessMissing,
    /// The part property `finish` and a free property `finish` differ; the part property counts.
    FinishPropertyMismatch,
    /// The part property `process` and a free property `process` differ; the part property counts.
    ProcessPropertyMismatch,
    /// A body has no material, so the row's mass is unknown.
    MassUnknown,
    /// A body has no material, so the row's mass is assumed at the default density.
    MassAssumed,
    /// A linked design declares a standard size at another value than this design, or another
    /// linked design it came through, does: the bodies it covers have no mass anyone can trust,
    /// so the row's mass is unknown. `details` names the size, both values and their designs.
    MassDeclaredMismatch,
    /// A definition keeps a declared mass but is made (not purchased): the value is not used.
    MassDeclaredOnMake,
    /// A declared mass inside a bought part that has one (`components` names the inner ones): only
    /// the outer value counts.
    MassDeclaredNested,
}

/// One problem and where it is.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BomWarning {
    pub code: BomWarningCode,
    /// The items of the rows it concerns.
    pub rows: Vec<usize>,
    /// Those rows' components, by id (0: the design's own bodies).
    pub components: Vec<u64>,
    /// The bodies concerned, by name (empty when it concerns the rows as a whole).
    pub bodies: Vec<String>,
    /// What a person needs to settle it, when the code alone does not say (the values that
    /// differ); left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
}

/// A part placed inside a row's component, with `group_children`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BomChild {
    /// Its number under its row, such as `2.1`.
    pub item: String,
    pub part_number: String,
    pub description: String,
    pub revision: String,
    pub bom_type: String,
    /// How many are in one of the row's component.
    pub each: u64,
    /// How many in all.
    pub count: u64,
    pub definition: String,
    /// `EA`.
    pub unit: String,
    pub make_or_buy: MakeOrBuy,
}

/// `component.material.set`: what a definition's bodies are made of unless a body has a
/// material of its own.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PartMaterialParams {
    /// The component, by id or name; 0 or `root`: the design's own bodies.
    #[serde(default, deserialize_with = "component")]
    #[schemars(schema_with = "component_schema")]
    pub component: Option<String>,
    /// The material's name: built-in, the design's own, or a grade of the grade library, looked up
    /// in that order; `null` (or `Default`) clears the part material.
    #[serde(default, deserialize_with = "material")]
    pub material: Option<String>,
    /// `true` adds a grade of the grade library the design does not have yet as a design
    /// material, as `material.assign` does; without it that first use is refused.
    #[serde(default, deserialize_with = "acknowledge_reference")]
    pub acknowledge_reference: Option<bool>,
}

/// `material.adopt_property`: a component's free property `material` made its part material.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AdoptPropertyParams {
    /// The component, by id or name.
    #[serde(default, deserialize_with = "component")]
    #[schemars(schema_with = "component_schema")]
    pub component: Option<String>,
    /// `true` when the property names a grade of the grade library the design does not have yet.
    #[serde(default, deserialize_with = "acknowledge_reference")]
    pub acknowledge_reference: Option<bool>,
}

/// What `component.material.set` says of a `material` it cannot read.
pub(crate) const PART_MATERIAL_TEXT: &str = "`material` must be a material name, or null to clear the part material";

/// What a command says of an `acknowledge_reference` it cannot read.
pub(crate) const ACKNOWLEDGE_TEXT: &str = "`acknowledge_reference` must be true or false";

/// A material's name, or `null`, with the handler's message.
fn material<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(m) => Ok(Some(m)),
        _ => Err(D::Error::custom(whole(PART_MATERIAL_TEXT))),
    }
}

/// `true` or `false`, with the handler's message; `null` is `false`.
fn acknowledge_reference<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(ACKNOWLEDGE_TEXT))),
    }
}

/// A definition's part material, as `component.material.set` and `material.adopt_property` leave
/// it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PartMaterial {
    /// The definition: a component's id, or 0 for the design's own bodies.
    pub component: u64,
    /// The component's name, or the design's.
    pub name: String,
    /// Its part material, as the library or the design spells it; `null` when it has none.
    pub material: Option<String>,
    /// That material's stock grade, when it has one.
    pub grade: Option<String>,
    /// Where the grade came from: `library` (the reviewed grade library) or `user` (typed in).
    pub grade_source: Option<String>,
    /// The material's density in g/cm³; `null` without a part material.
    pub density_g_cm3: Option<f64>,
    /// The material this added to the design (a grade of the grade library used for the first
    /// time), as `material.inspect` shows it; `null` when none.
    pub created: Option<Value>,
    /// The definition's bodies without a material of their own, which are made of the part
    /// material (of none without one).
    pub following: Vec<String>,
    /// The definition's bodies with a material of their own, which they keep.
    pub own_material: Vec<OwnMaterial>,
    /// `material.adopt_property`: the free property's text it took.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
    /// `material.adopt_property`: the free property it removed, in the same undo step (`material`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed_property: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A body with a material of its own.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OwnMaterial {
    pub body: String,
    pub material: String,
}

/// `component.mass.set`: what a bought part weighs as its supplier declares it, and where that
/// value came from.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DeclaredMassParams {
    /// The component, by id or name: a purchased component, or a standard part (the value is its
    /// size's); 0 or `root`: the design itself, used only where another design links it and buys it.
    #[serde(default, deserialize_with = "component")]
    #[schemars(schema_with = "component_schema")]
    pub component: Option<String>,
    /// Grams, above 0; `null` clears the value, and those the component's bodies kept when its link
    /// was broken.
    #[serde(default, deserialize_with = "declared_mass")]
    #[schemars(schema_with = "declared_mass_schema")]
    pub mass_g: Option<f64>,
    /// Where the value comes from (a datasheet, a catalogue, a weighing); required with a mass.
    #[serde(default, deserialize_with = "declared_source")]
    pub source: Option<String>,
}

/// What `component.mass.set` says of a `mass_g` it cannot take.
pub(crate) const DECLARED_MASS_TEXT: &str = "`mass_g` must be a number of grams above 0 and at most 1e9 (1000 t), or null to clear the declared mass";

/// What `component.mass.set` says without a usable `source`.
pub(crate) const DECLARED_SOURCE_TEXT: &str =
    "`source` is required with a mass: where the value comes from (a datasheet, a catalogue, a weighing), as text";

/// A mass in grams above 0 and at most
/// [`MAX_DECLARED_MASS_G`](solidcraft_doc::declared_mass::MAX_DECLARED_MASS_G), or `null`, with
/// the handler's message.
fn declared_mass<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Number(n) if n.as_f64().is_some_and(solidcraft_doc::declared_mass::usable_mass) => Ok(n.as_f64()),
        _ => Err(D::Error::custom(whole(DECLARED_MASS_TEXT))),
    }
}

fn declared_mass_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"]})
}

/// Text, or `null`, with the handler's message.
fn declared_source<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        _ => Err(D::Error::custom(whole(DECLARED_SOURCE_TEXT))),
    }
}

/// A definition, by id and name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Definition {
    pub component: u64,
    pub name: String,
}

/// A definition's declared mass, as `component.mass.set` leaves it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeclaredMassReply {
    /// The component asked about; 0 for the design itself.
    pub component: u64,
    /// Its name, or the design's.
    pub name: String,
    /// Its declared mass in grams; `null` when it has none.
    pub mass_g: Option<f64>,
    /// Where that value came from; `null` without one.
    pub source: Option<String>,
    /// The standard size the value belongs to (`{family, size, length?}`), for a standard part.
    pub part: Option<Value>,
    /// The definitions whose declared mass changed (every definition of a standard size); empty
    /// when the value was already so.
    pub changed: Vec<Definition>,
    /// Other definitions with this part number and no declared mass: the bill of materials lists
    /// them as different parts until they have the same value.
    pub undeclared: Vec<Definition>,
    /// What to know about the value (the design's own is used only where another design links it).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `file.export_release`: a release package, the folder a shop quotes every made part from
/// without opening the design. Any other key is refused at every check level, the default too: a
/// misspelt one would change what goes to the shop unseen.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ReleaseParams {
    /// The folder to write: made when it is missing (the folder above it must exist); an earlier
    /// package in it (its `manifest.json` and the files that lists) is replaced whole. A folder
    /// that holds anything else is refused, naming it.
    pub path: String,
}

/// What `file.export_release` wrote.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Release {
    /// The folder.
    pub path: String,
    /// Whether a shop can quote every made part from the package as it is: `not_ready` is empty.
    pub ready: bool,
    /// Why not, each reason once with the rows it concerns, in the order of its code. The files
    /// are written all the same.
    pub not_ready: Vec<ReleaseReason>,
    /// The files written, by name: each made part's STEP file and flat patterns in the order of
    /// its row, `bom.csv`, `bom.json`, then `manifest.json`.
    pub files: Vec<String>,
    /// The files of made parts that could not be written, each with why.
    pub not_written: Vec<ReleaseSkipped>,
    /// The design file the package was made from.
    pub design: ReleaseDesign,
    /// The files of the earlier package in the folder that it replaced, by name; empty when there
    /// was none.
    pub replaced: Vec<String>,
    /// The earlier package's folder, moved aside, when it could not be removed; left out when it
    /// was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_behind: Option<String>,
    /// Every warning of the bill of materials, as `assembly.bom` gives them; the manifest has them
    /// too.
    pub warnings: Vec<BomWarning>,
}

/// What keeps a release package from being ready, as a fixed word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseReasonCode {
    /// A part number names more than one part (`details`: those part numbers).
    PartNumberConflict,
    /// A made part's `material_status` is not `grade`: a body without a material, or with one
    /// that has no grade (a row without bodies does not count).
    MaterialNotGraded,
    /// A made part with a mesh body, which a STEP file can't hold, has no STEP file (see
    /// `not_written`).
    StepNotWritten,
    /// A made part with a body that is not closed (an open surface), so it has no volume to make,
    /// has no STEP file (see `not_written`). A part without any body does not count.
    BodyNotClosed,
    /// A sheet metal body's flat pattern could not be written (see `not_written`; `details` says
    /// why, naming the feature that changed the body, or the linked design it comes from).
    FlatPatternNotWritten,
    /// A made part without a finish (a row without bodies does not count).
    FinishMissing,
    /// A made part without a process (a row without bodies does not count).
    ProcessMissing,
    /// Features that fail, so parts may lack what they make (`details`: their names).
    FeatureFailed,
    /// The timeline is rolled back, so the parts lack the features after it (`details`: the first
    /// of them).
    TimelineRolledBack,
    /// The design has changes its file does not have (hiding or showing bodies counts): the
    /// package is the design as it is, the digest the file's.
    UnsavedChanges,
    /// The design has no file: the package has no design digest.
    NeverSaved,
    /// The design's file could not be read back: the package has no design digest.
    DesignFileUnreadable,
    /// The design's file was written again since the design packaged was read from it or saved to
    /// it, by another program or by a save while the package was made: the digest is the file's,
    /// and the package may not be what it holds.
    DesignFileChanged,
}

/// One reason a release package is not ready.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReleaseReason {
    pub code: ReleaseReasonCode,
    /// The items of the rows it concerns; empty for the design's own reasons, and without those of
    /// open bodies no row lists (see `not_written`).
    pub rows: Vec<usize>,
    /// The bodies concerned, by name; empty when it concerns the rows as a whole.
    pub bodies: Vec<String>,
    /// What a person needs to settle it; left out when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
}

/// A file of a release package as its manifest lists it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReleaseFile {
    pub name: String,
    /// Its SHA-256, as lowercase hex.
    pub sha256: String,
    pub bytes: u64,
    /// The item of the row it belongs to; `null` for `bom.csv` and `bom.json`.
    pub row: Option<usize>,
}

/// A made part's file that a release package could not write.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReleaseSkipped {
    /// `step_not_written`, `body_not_closed` or `flat_pattern_not_written`.
    pub code: ReleaseReasonCode,
    /// The name it would have had.
    pub file: String,
    /// The item of its row; `null` for a part without one: the design itself, a subassembly or a
    /// phantom whose own bodies are all open.
    pub row: Option<usize>,
    /// The sheet metal body, or the first mesh body or open surface.
    pub body: String,
    /// The feature that is not sheet metal and changed the body (such as a fillet), when that is
    /// why.
    pub feature: Option<String>,
    /// The file of the linked design the body comes from, when that is why.
    pub design: Option<String>,
    /// Why, in words.
    pub reason: String,
}

/// The design file a release package was made from.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReleaseDesign {
    /// Its name, without its folder; `null` when the design was never saved.
    pub file: Option<String>,
    /// The SHA-256 of the file as saved, read back from it, as lowercase hex; `null` when there
    /// is no file or it could not be read.
    pub sha256: Option<String>,
}

#[cfg(test)]
#[path = "bom_tests.rs"]
mod tests;
