//! The grade library: stock grades a shop can buy (`6061-T6`, `304`, `PA12`), each with its short
//! grade, a designation in words, a density in g/cm³ and the public sources that density was read
//! from, most with a reviewed engineering card, and for a grade made by one process only (a
//! laser-sintering powder) the names of that process. It is reference data, not certified design
//! values. A design uses a grade by copying it into a design material named by the short grade
//! (`material.assign` with `acknowledge_reference`); names are looked up after the built-in
//! materials and the design's own.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::physical_material::{Family, PropertyData, ValidatedCard};
use crate::{DocError, MATERIALS, Result, valid_density};

/// One stock grade of the grade library.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryGrade {
    /// Its short grade, as shops and drawings name it (`6061-T6`): no other grade, and no built-in
    /// material, has it in any case.
    pub grade: String,
    /// What it is, in words, and whose data it is.
    pub designation: String,
    pub family: Family,
    /// Density (g/cm³).
    pub density_g_cm3: f64,
    /// Where its density, and its card's values, were read.
    pub sources: Vec<GradeReference>,
    /// The only processes it is made by, by their names (a laser-sintering powder: `SLS`, …);
    /// empty when it is not tied to one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub processes: Vec<String>,
    /// Its reviewed engineering card, when it has one; the card's density is the grade's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<ValidatedCard>,
}

/// A public source of a grade's values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GradeReference {
    pub id: String,
    pub title: String,
    /// Where it is published. Information only: never fetched.
    pub reference: String,
    /// The figure it gives, as it gives it, for a value read from a datasheet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figure: Option<String>,
}

/// The library file: a note for its readers and the grades.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GradeFile {
    #[serde(rename = "about")]
    _about: String,
    grades: Vec<LibraryGrade>,
}

/// The library as shipped.
const LIBRARY: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/materials/grades.json"));

fn invalid(message: impl Into<String>) -> DocError {
    DocError::Invalid(format!("grade library: {}", message.into()))
}

/// Text a grade library holds: 1 to `max` characters, without surrounding spaces or control
/// characters.
fn text(value: &str, max: usize) -> bool {
    !value.is_empty() && value == value.trim() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

/// Read and check a grade library: each grade has a name no other grade and no built-in material
/// has (in any case), a designation, a usable density, at least one source and named processes;
/// a card, where there is one, gives the grade's density.
pub fn parse(json: &str) -> Result<Vec<LibraryGrade>> {
    let file: GradeFile = serde_json::from_str(json).map_err(|e| invalid(e.to_string()))?;
    let mut seen = BTreeSet::new();
    for g in &file.grades {
        let name = &g.grade;
        if !text(name, 128) {
            return Err(invalid(format!("grade `{name}` needs 1 to 128 characters, without surrounding spaces or control characters")));
        }
        if !seen.insert(name.to_lowercase()) {
            return Err(invalid(format!("grade `{name}` is listed twice")));
        }
        if MATERIALS.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Err(invalid(format!("grade `{name}` has a built-in material's name")));
        }
        if !text(&g.designation, 256) {
            return Err(invalid(format!("grade `{name}` needs a designation")));
        }
        if !valid_density(g.density_g_cm3) {
            return Err(invalid(format!("grade `{name}` needs a density above 0 and at most 1000 g/cm³")));
        }
        if g.sources.is_empty() || g.sources.iter().any(|s| s.id.trim().is_empty() || s.title.trim().is_empty() || s.reference.trim().is_empty()) {
            return Err(invalid(format!("grade `{name}` needs sources, each with an id, a title and a reference")));
        }
        if g.processes.iter().any(|p| !text(p, 128)) {
            return Err(invalid(format!("grade `{name}` has a process without a name")));
        }
        if let Some(card) = &g.card {
            let card = card.card();
            let density = card.properties.iter().find_map(|p| match p.data {
                PropertyData::Density { kg_m3 } => Some(kg_m3 / 1000.0),
                _ => None,
            });
            if density.is_some_and(|d| !same_density(d, g.density_g_cm3)) || card.family != g.family {
                return Err(invalid(format!("grade `{name}`: its card gives another density or family")));
            }
        }
    }
    Ok(file.grades)
}

/// Whether two densities are one: equal to within a relative 1e-9.
pub fn same_density(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

/// The shipped grade library, read once. A damaged library is an error, never a panic.
pub fn grades() -> Result<&'static [LibraryGrade]> {
    static GRADES: OnceLock<std::result::Result<Vec<LibraryGrade>, String>> = OnceLock::new();
    match GRADES.get_or_init(|| parse(LIBRARY).map_err(|e| e.to_string())) {
        Ok(grades) => Ok(grades),
        Err(e) => Err(DocError::Invalid(e.clone())),
    }
}

/// The library's grade `name` names (in any case, surrounding spaces aside), if it has one.
pub fn grade(name: &str) -> Result<Option<&'static LibraryGrade>> {
    let name = name.trim();
    Ok(grades()?.iter().find(|g| g.grade.eq_ignore_ascii_case(name)))
}
