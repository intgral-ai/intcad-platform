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

/// Whether every body of a row has a material.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaterialStatus {
    /// Every body has a material, and at least one material has no grade (no material has a
    /// grade yet).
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
    /// Its bodies' materials as assigned, `; ` between different ones (a subassembly row: every
    /// body in it); empty when none has one.
    pub material: String,
    /// Where a grade came from; empty, as no material has a grade yet.
    pub grade_source: String,
    /// `generic`, `none`, `mixed` or `not_applicable` (no bodies).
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
    /// How `mass_g` is known, as its least known body: `measured`, `assumed` (weighed at the
    /// default density), `unknown`, or `not_applicable` (no closed body).
    pub mass_status: MassStatus,
    /// `normal`, `purchased` or `inseparable`.
    pub bom_type: String,
    /// Its files in a release package; empty, as there is none yet.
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
    /// Every body has a material without a grade.
    MaterialGeneric,
    /// Some bodies have a material and some do not.
    MaterialMixed,
    /// The free property `material` names another material than its bodies have (or they have
    /// none).
    MaterialPropertyMismatch,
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

#[cfg(test)]
#[path = "bom_tests.rs"]
mod tests;
