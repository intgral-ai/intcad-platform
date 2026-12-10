//! Declared masses: what a bought part weighs as its supplier says, with where that value came
//! from. A bought definition (a component whose bill of materials type is `purchased`, or a
//! standard part) can carry one; a standard part's belongs to its size and the design keeps it
//! ([`StandardMass`]). The design itself can carry one too, used only where another design links
//! this one and buys it ([`crate::DesignLink::declared_mass`]); and a linked design's own
//! declarations come with its bodies ([`CarriedMass`]).
//!
//! [`Declarations`] is how every mass reader resolves them: within what is measured, the outermost
//! declared bought definition on a body's path covers it, and its declared mass spreads over the
//! closed volume below it as one density, placements counted. An inner declaration under an outer
//! one is not used. A body no declaration here covers weighs by the declaration it carries from a
//! linked design, unless this design declares that standard size at another value: then its mass
//! is not known, here or in any design that links this one ([`Contradicted`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::{BomType, Document, IDENTITY, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, Mat, ModelBody, ModelState, StandardPart, mat_mul};

/// Longest declared source, in bytes.
pub const MAX_SOURCE_BYTES: usize = 1024;

/// A declared mass as saved: grams, and where the value came from (a datasheet, a catalogue).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeclaredMass {
    pub mass_g: f64,
    pub source: String,
}

impl DeclaredMass {
    /// A value a reader can use: a finite mass above zero and at most [`MAX_DECLARED_MASS_G`]. A
    /// damaged file's other values are none.
    pub fn usable(&self) -> bool {
        usable_mass(self.mass_g)
    }
}

/// The most a part can declare, in grams (1000 t): far above any bought part, and low enough that
/// spreading it over a closed volume, and summing it over many placements, stays a finite number.
pub const MAX_DECLARED_MASS_G: f64 = 1e9;

/// Whether `mass_g` is a mass a part can declare: finite, above zero and at most
/// [`MAX_DECLARED_MASS_G`].
pub fn usable_mass(mass_g: f64) -> bool {
    mass_g.is_finite() && mass_g > 0.0 && mass_g <= MAX_DECLARED_MASS_G
}

/// One standard part size's declared mass, kept by the design whether or not a part of that size
/// is placed: every definition of that size has it, those inserted later too.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StandardMass {
    pub part: StandardPart,
    pub mass_g: f64,
    pub source: String,
}

/// A linked design's declaration, as one linked body carries it: which definition of the source
/// design declared it (and its standard size, when it is one), the value and its source, and which
/// linked bodies share it (`share`: the same number for the bodies of one placement of the
/// declaring definition in the source).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CarriedMass {
    /// The declaring definition's name in the source design.
    pub component: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<StandardPart>,
    pub mass_g: f64,
    pub source: String,
    pub share: u64,
    /// The design that declares it, by its file's name, however many links it came through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The other value a design between the source design and this one met: the mass is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contradicted: Option<Contradicted>,
}

/// What a linked design that declares a standard size at another value than a design it links
/// itself says of it, so the designs above still know.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Contradicted {
    /// The design that declares the size at `mass_g`, by its file's name.
    pub by: String,
    pub mass_g: f64,
}

/// A declaration in use: a bought definition of this design and what it is declared to weigh.
#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub component: u64,
    pub mass_g: f64,
    pub source: String,
    /// The standard size the value belongs to, for a standard part.
    pub part: Option<StandardPart>,
    /// The source design, when the value is a linked design's own.
    pub file: Option<String>,
}

/// How a declared mass covers one body where it is measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cover<'a> {
    /// No declaration covers it: it weighs by its material.
    None,
    /// The outermost declared definition on its path covers it, at `density` (g/cm³: the
    /// declared mass over the closed volume below that definition; `None` when there is none).
    Declared { by: &'a Declaration, density: Option<f64> },
    /// It carries a linked design's declaration (`link`: the linked component), shared with the
    /// linked bodies that carry the same one, at `density` as above.
    Carried { link: u64, carried: &'a CarriedMass, density: Option<f64> },
    /// It carries a linked design's declaration for a standard size that this design, or a
    /// linked design it came through, declares at another value (`other`): its mass is not known.
    Mismatch { link: u64, carried: &'a CarriedMass, other: f64 },
}

impl Document {
    /// Whether a definition is bought: a component whose bill of materials type is `purchased`,
    /// or a standard part. The design itself is not.
    pub fn bought(&self, component: u64) -> bool {
        component != 0
            && (self.parts.contains_key(&component)
                || self.components.iter().any(|c| c.id == component && c.metadata.bom_type() == BomType::Purchased))
    }

    /// The declared mass saved for a definition, used or not: a standard part's size's, a linked
    /// component's source design's, the design's own (0), else the component's.
    pub fn saved_declared_mass(&self, component: u64) -> Option<DeclaredMass> {
        if component == 0 {
            return self.declared_mass.clone();
        }
        if let Some(part) = self.parts.get(&component) {
            return self.standard_mass(part).map(|m| DeclaredMass { mass_g: m.mass_g, source: m.source.clone() });
        }
        if let Some(link) = self.links.get(&component) {
            return link.declared_mass.clone();
        }
        self.components.iter().find(|c| c.id == component).and_then(|c| c.declared_mass.clone())
    }

    /// A standard size's declared mass, as the design keeps it.
    pub fn standard_mass(&self, part: &StandardPart) -> Option<&StandardMass> {
        self.standard_masses.iter().find(|m| m.part == *part)
    }

    /// The declaration a definition weighs by in this design: a bought definition's usable
    /// declared mass. The design's own is used only where another design links it.
    pub fn declaration(&self, component: u64) -> Option<Declaration> {
        if !self.bought(component) {
            return None;
        }
        let saved = self.saved_declared_mass(component).filter(DeclaredMass::usable)?;
        Some(Declaration {
            component,
            mass_g: saved.mass_g,
            source: saved.source,
            part: self.parts.get(&component).cloned(),
            file: self.links.get(&component).map(|l| l.path.clone()),
        })
    }

    /// The definitions whose own declared mass is kept but not used, as they are made: neither
    /// purchased nor a standard part.
    pub fn declared_on_make(&self) -> BTreeSet<u64> {
        self.components.iter().filter(|c| c.declared_mass.is_some() && !self.bought(c.id)).map(|c| c.id).collect()
    }
}

/// A body's own closed volume in mm³ (a perforated sheet's holes taken out); 0 for an open body
/// or one that cannot be measured.
fn volume(st: &ModelState, b: &ModelBody) -> f64 {
    // An open body encloses nothing, so weighs nothing.
    if !b.is_closed() {
        return 0.0;
    }
    let Ok(mut m) = b.measure() else { return 0.0 };
    if let Some(sheet) = st.sheets.iter().find(|s| s.body == b.definition_name() && !s.perforations.is_empty())
        && sheet.correct_perforation_properties(&mut m, &IDENTITY).is_err()
    {
        return 0.0;
    }
    if m.volume.is_finite() && m.volume > 0.0 { m.volume } else { 0.0 }
}

/// The absolute determinant of a placement's 3 × 3 part: how it scales a volume.
fn volume_scale(m: &Mat) -> f64 {
    let a = |i: usize, j: usize| m[j][i];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if det.is_finite() { det.abs() } else { 0.0 }
}

/// g/cm³ from grams over mm³; `None` without a volume.
fn density(mass_g: f64, volume_mm3: f64) -> Option<f64> {
    let d = mass_g * 1000.0 / volume_mm3;
    (volume_mm3 > 0.0 && d.is_finite()).then_some(d)
}

/// Every declared mass of a design and its evaluated state, resolved once for a reader.
#[derive(Debug, Default)]
pub struct Declarations {
    /// The declarations in use, by definition.
    used: BTreeMap<u64, Declaration>,
    /// The closed volume below each declared definition, in its own frame, placements counted.
    volumes: BTreeMap<u64, f64>,
    /// The declarations linked bodies carry, by body name, with their linked component.
    carried: HashMap<String, (u64, CarriedMass)>,
    /// The volume of the linked bodies that share one carried declaration.
    shares: HashMap<(u64, u64), f64>,
    /// Standard sizes' declared masses here.
    standard: Vec<StandardMass>,
    /// Definitions whose kept value is not used: they are made.
    on_make: BTreeSet<u64>,
    /// The definition each occurrence places, by occurrence id (only when something is declared).
    placed: HashMap<u64, u64>,
}

impl Declarations {
    pub fn new(doc: &Document, st: &ModelState) -> Declarations {
        // Only a definition that keeps a value can have one in use: the others are not looked up.
        let keeps = |c: &&crate::Component| {
            c.declared_mass.is_some()
                || (!doc.standard_masses.is_empty() && doc.parts.contains_key(&c.id))
                || doc.links.get(&c.id).is_some_and(|l| l.declared_mass.is_some())
        };
        let used: BTreeMap<u64, Declaration> =
            doc.components.iter().filter(keeps).filter_map(|c| doc.declaration(c.id)).map(|d| (d.component, d)).collect();
        let mut carried = HashMap::new();
        for (component, link) in &doc.links {
            for (name, slot) in doc.linked_body_slots(link, st) {
                if let Some(c) = link.inherited.get(slot).and_then(|p| p.declared.clone()).filter(|c| usable_mass(c.mass_g)) {
                    carried.insert(name.to_string(), (*component, c));
                }
            }
        }
        let mut out = Declarations {
            used,
            volumes: BTreeMap::new(),
            carried,
            shares: HashMap::new(),
            standard: doc.standard_masses.iter().filter(|m| usable_mass(m.mass_g)).cloned().collect(),
            on_make: doc.declared_on_make(),
            placed: HashMap::new(),
        };
        if out.used.is_empty() && out.carried.is_empty() && out.on_make.is_empty() {
            return out;
        }
        out.placed = doc.occurrences.iter().map(|o| (o.id, o.component)).collect();
        if out.used.is_empty() && out.carried.is_empty() {
            return out;
        }
        let owners = doc.model_body_components(st);
        let mut bodies: HashMap<u64, Vec<(f64, Option<&Mat>)>> = HashMap::new();
        for (b, owner) in st.bodies.iter().zip(&owners) {
            let v = volume(st, b);
            if let Some((link, c)) = out.carried.get(&b.name)
                && b.feature == doc.links.get(link).map_or(u64::MAX, |l| l.feature)
            {
                *out.shares.entry((*link, c.share)).or_default() += v;
            }
            bodies.entry(*owner).or_default().push((v, doc.model_body_offset(b)));
        }
        let mut children: HashMap<u64, Vec<(u64, Mat)>> = HashMap::new();
        for o in &doc.occurrences {
            children.entry(o.parent).or_default().push((o.component, o.transform));
        }
        for d in out.used.keys() {
            let mut total = 0.0;
            let mut placed = 0usize;
            let mut stack: Vec<(u64, Mat, usize)> = vec![(*d, IDENTITY, 0)];
            while let Some((c, at, depth)) = stack.pop() {
                for (v, offset) in bodies.get(&c).into_iter().flatten() {
                    let at = offset.map_or(at, |o| mat_mul(&at, o));
                    total += v * volume_scale(&at);
                }
                if depth >= MAX_PLACEMENT_DEPTH {
                    continue;
                }
                for (child, place) in children.get(&c).into_iter().flatten() {
                    placed += 1;
                    if placed > MAX_PLACEMENTS {
                        break;
                    }
                    stack.push((*child, mat_mul(&at, place), depth + 1));
                }
            }
            out.volumes.insert(*d, if total.is_finite() { total } else { 0.0 });
        }
        out
    }

    /// The declaration a definition weighs by, when it has one in use.
    pub fn of(&self, component: u64) -> Option<&Declaration> {
        self.used.get(&component)
    }

    /// The closed volume below a declared definition (mm³, in its own frame).
    pub fn volume_below(&self, component: u64) -> f64 {
        self.volumes.get(&component).copied().unwrap_or_default()
    }

    /// The density a declared definition spreads its mass at (g/cm³), when it has a closed volume.
    pub fn density(&self, component: u64) -> Option<f64> {
        self.used.get(&component).and_then(|d| density(d.mass_g, self.volume_below(component)))
    }

    /// The definitions whose kept value is not used, as they are made.
    pub fn on_make(&self) -> &BTreeSet<u64> {
        &self.on_make
    }

    /// Whether nothing is declared: every body weighs by its material.
    pub fn is_empty(&self) -> bool {
        self.used.is_empty() && self.carried.is_empty()
    }

    /// The outermost declared definition of `chain` (the definitions from what is measured down to
    /// a placement, outermost first).
    pub fn outermost(&self, chain: &[u64]) -> Option<&Declaration> {
        chain.iter().find_map(|c| self.used.get(c))
    }

    /// The definitions from `root` down through the occurrences of `path` (ids, each placed in the
    /// last), outermost first: what [`Declarations::cover`] reads. Just `root` when no definition
    /// has a declared mass.
    pub fn chain(&self, root: u64, path: &[u64]) -> Vec<u64> {
        let mut chain = vec![root];
        chain.extend(path.iter().filter_map(|o| self.placed.get(o)));
        chain
    }

    /// The declared definitions of `chain` under its outermost one: their values are not used.
    pub fn nested(&self, chain: &[u64]) -> Vec<u64> {
        chain.iter().filter(|c| self.used.contains_key(*c)).skip(1).copied().collect()
    }

    /// The linked design's declaration a body carries, with its linked component.
    pub fn carried(&self, body: &ModelBody) -> Option<(u64, &CarriedMass)> {
        self.carried.get(body.definition_name()).map(|(link, c)| (*link, c))
    }

    /// How `body`, placed below `chain` (the definitions from what is measured down to the body's
    /// own, outermost first), is covered by a declared mass.
    pub fn cover(&self, chain: &[u64], body: &ModelBody) -> Cover<'_> {
        if let Some(by) = self.outermost(chain) {
            return Cover::Declared { by, density: self.density(by.component) };
        }
        let Some((link, carried)) = self.carried(body) else { return Cover::None };
        let here = || carried.part.as_ref().and_then(|p| self.standard.iter().find(|m| m.part == *p)).map(|m| m.mass_g);
        if let Some(other) = carried.contradicted.as_ref().map(|c| c.mass_g).or_else(|| here().filter(|here| *here != carried.mass_g)) {
            return Cover::Mismatch { link, carried, other };
        }
        let shared = self.shares.get(&(link, carried.share)).copied().unwrap_or_default();
        Cover::Carried { link, carried, density: density(carried.mass_g, shared) }
    }
}

/// What a mismatch says: the standard size and both values, each with the design it is from
/// (`file`: the linked design the body comes from here, for a link that does not keep which design
/// declares it).
pub fn mismatch_text(carried: &CarriedMass, other: f64, file: Option<&str>) -> String {
    let part = carried.part.as_ref().map_or_else(
        || carried.component.clone(),
        |p| match p.length {
            Some(l) => format!("{} {} x {l}", p.family, p.size),
            None => format!("{} {}", p.family, p.size),
        },
    );
    let from = carried.file.as_deref().or(file).map_or_else(String::new, |f| format!(" in `{f}`"));
    let by = carried.contradicted.as_ref().map_or_else(|| "here".to_string(), |c| format!("in `{}`", c.by));
    format!("{part} is declared at {} g{from} and at {other} g {by}", carried.mass_g)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a finite mass above zero and at most 1e9 g is one a part can declare.
    #[test]
    fn a_declared_mass_is_finite_and_above_zero() {
        let cases =
            [(3.1, true), (1e9, true), (0.0, false), (-1.0, false), (f64::NAN, false), (f64::INFINITY, false), (1.000_001e9, false), (1e308, false)];
        for (mass, usable) in cases {
            assert_eq!(DeclaredMass { mass_g: mass, source: "x".into() }.usable(), usable, "{mass}");
        }
    }

    /// A design without declarations resolves to none, and a placement's scale scales a volume.
    #[test]
    fn nothing_declared_covers_nothing() {
        let doc = Document::new("Empty");
        let d = Declarations::new(&doc, &ModelState::default());
        assert!(d.is_empty());
        assert_eq!(d.outermost(&[0, 1, 2]), None);
        let mut m = IDENTITY;
        m[0][0] = 2.0;
        assert!((volume_scale(&m) - 2.0).abs() < 1e-12);
    }
}
