//! Mass, centre of mass and inertia tensor per occurrence and per rigid group (#9715): what a
//! multibody dynamics solver needs of each moving part.
//!
//! Bodies are measured as `component.properties` measures them (docs/assembly-properties.md):
//! volume and centre from the kernel's measurement, the inertia from how the welded export mesh
//! spreads that volume (`solidcraft_geom::inertia`), at the body's material density (the default
//! material's when none is assigned). Each body is measured once however often it is placed;
//! each placement moves its centre and turns its tensor, and an occurrence's bodies combine by
//! the parallel-axis theorem. An open body adds no mass and is counted.
//!
//! A body without a material is weighed at the default material's density here whatever the
//! session's `unassigned_material_mass` says, since a dynamics model needs a mass: the result
//! lists it in `assumed_material`, and each body, occurrence and group says how its mass is
//! known (`mass_status`). The properties and measure commands weigh it as the session says.
//!
//! A bought part with a declared mass weighs that mass, spread over the closed bodies below it at
//! one density (`declared`; see `solidcraft_doc::declared_mass`); one without a closed body is
//! listed in `not_in_dynamics` and left out. A body whose declared mass two linked designs
//! disagree on has no known mass and is left out too.
//!
//! Rigid groups are the occurrences that move as one body: those an unsuppressed rigid joint
//! ties together, and a nested occurrence that no joint places with the occurrence it sits in
//! (the joint solver leaves it where its parent puts it). A group holding the design itself or
//! a grounded occurrence is fixed. Occurrences are taken where the joint solver places them, so
//! an occurrence inside a subassembly placed more than once is listed at the subassembly's first
//! placement (a warning says so).

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;
use solidcore_record::Vec3;
use solidcraft_doc::declared_mass::{Cover, Declarations, mismatch_text};
use solidcraft_doc::joints::{self, JointKind, MAX_JOINTS};
use solidcraft_doc::{
    DEFAULT_DENSITY, DEFAULT_MATERIAL, Document, IDENTITY, MAX_PLACEMENTS, Mat, ModelBody, ModelState, apply_point, mat_inverse, mat_mul,
};
use solidcraft_geom::inertia::{self, Tensor3};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::mass_properties::{
    AssemblyMassParams, AssemblyMassResult, BodyMassEntry, MassFrame, MassStatus, OccurrenceMass, RigidGroupMass, RigidMass, UnassignedMaterialMass,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "assembly.mass_properties";
const CONTRACT: TypedContract<AssemblyMassParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Mass Properties", crate::checked!("assembly.mass_properties", run))
    .icon("measure")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<AssemblyMassResult>)
    .params(
        "no parameters → occurrences: [{occurrence (0: the design's own bodies), name, component, path, group, fixed, frame \
         {origin, x, y, z}, bodies: [{name, material, density_g_cm3, closed, volume_mm3, mass_kg, mass_status}], \
         open_bodies_skipped, mass, mass_status}], groups: [{group, occurrences, fixed, frame_occurrence, frame, mass, \
         mass_status}] (occurrences an unsuppressed rigid joint ties together, and a nested occurrence no joint places with \
         its parent; fixed: holds the design or a grounded occurrence), assumed_material, warnings. mass: {mass_kg, \
         center_of_mass_mm (world), center_of_mass_local_mm, inertia_world_kg_mm2, inertia_local_kg_mm2 (about the centre of \
         mass, in world and frame axes)} or null when massless. Read-only; pending moves count; each body at its material's \
         density. A closed body without a material is weighed at the default material's density, listed in \
         assumed_material and warned about; mass_status: measured, assumed (holds such a body), declared, not_applicable (no \
         closed body), or unknown (a declared mass that cannot be spread, below, or one that this design or a design it links \
         declares at another value for the same standard size: the body is left out and warned about). A bought part with a declared mass \
         (component.mass.set) weighs that: its bodies at the declared mass over the closed volume below it, mass_status \
         declared, not assumed; one without a closed body is listed in not_in_dynamics (with a warning) and left out, and one \
         whose declared mass cannot be spread over its closed bodies leaves their mass unknown (mass_kg null, mass_status \
         unknown, never at their material's density), is listed there too and left out",
    )];

/// One rigid body's mass properties: mass (kg), centre of mass (mm, world) and the inertia
/// tensor about it (kg·mm², world axes; `None` when a closed body's mesh did not close).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassBody {
    pub mass: f64,
    pub center: Vec3,
    pub inertia: Option<Tensor3>,
}

impl MassBody {
    pub fn is_finite(&self) -> bool {
        self.mass.is_finite() && self.center.is_finite() && self.inertia.is_none_or(|i| i.iter().flatten().all(|x| x.is_finite()))
    }

    /// Bodies taken as one: the masses add, the centre is mass-weighted, and each tensor moves to
    /// the common centre by the parallel-axis theorem. The tensor is `None` when any part's is.
    /// `None` when the total mass is not positive or a value is not finite.
    pub fn combine(parts: &[MassBody]) -> Option<MassBody> {
        let mass: f64 = parts.iter().map(|p| p.mass).sum();
        if !(mass > 0.0 && mass.is_finite()) {
            return None;
        }
        let center = parts.iter().fold(Vec3::ZERO, |acc, p| acc + p.center * p.mass) * (1.0 / mass);
        let inertia = parts.iter().try_fold([[0.0f64; 3]; 3], |sum, p| {
            let i = inertia::shifted(&p.inertia?, p.mass, p.center - center);
            Some([0, 1, 2].map(|r| [0, 1, 2].map(|k| sum[r][k] + i[r][k])))
        });
        let out = MassBody { mass, center, inertia };
        out.is_finite().then_some(out)
    }
}

/// The 3 × 3 linear part of a placement, row by row (`Mat` is column-major).
fn linear(m: &Mat) -> Tensor3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| m[j][i]))
}

fn transpose(a: &Tensor3) -> Tensor3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| a[j][i]))
}

fn det3(a: &Tensor3) -> f64 {
    a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
}

/// The rotation (or reflection) a placement's axes make, when they are orthonormal.
fn rotation(m: &Mat) -> Option<Tensor3> {
    let a = linear(m);
    let ata = inertia::transformed(&[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], &transpose(&a));
    let ok = (0..3).all(|i| (0..3).all(|j| (ata[i][j] - if i == j { 1.0 } else { 0.0 }).abs() <= 1e-9));
    ok.then_some(a)
}

fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn frame_of(m: &Mat) -> MassFrame {
    let axis = |k: usize| {
        let v = Vec3::new(m[k][0], m[k][1], m[k][2]);
        let len = v.len();
        xyz(if len > 0.0 && len.is_finite() { v * (1.0 / len) } else { v })
    };
    MassFrame { origin: [m[3][0], m[3][1], m[3][2]], x: axis(0), y: axis(1), z: axis(2) }
}

/// A world [`MassBody`] as the frame `m` sees it.
fn rigid_mass(b: &MassBody, m: &Mat) -> RigidMass {
    let local = mat_inverse(m).map(|inv| apply_point(&inv, b.center)).unwrap_or(b.center);
    RigidMass {
        mass_kg: b.mass,
        center_of_mass_mm: xyz(b.center),
        center_of_mass_local_mm: xyz(local),
        inertia_world_kg_mm2: b.inertia,
        // Rᵀ I R: the world tensor in the frame's axes.
        inertia_local_kg_mm2: b.inertia.zip(rotation(m)).map(|(i, r)| inertia::transformed(&i, &transpose(&r))),
    }
}

/// Union-find over occurrence indices; the lower index roots a group, so the design (index 0)
/// roots its own.
struct Groups(Vec<usize>);

impl Groups {
    fn root(&self, mut i: usize) -> usize {
        // Bounded: each step goes to a lower index.
        for _ in 0..self.0.len() {
            match self.0.get(i) {
                Some(&parent) if parent != i => i = parent,
                _ => break,
            }
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.root(a), self.root(b));
        if let Some(slot) = self.0.get_mut(ra.max(rb)) {
            *slot = ra.min(rb);
        }
    }
}

/// Occurrence ids from the top of the assembly down, as `joints::occurrence_world` walks them.
fn canonical_path(doc: &Document, occ: u64) -> Vec<u64> {
    let mut path = Vec::new();
    let mut cur = doc.occurrences.iter().find(|o| o.id == occ);
    for _ in 0..1000 {
        let Some(o) = cur else { break };
        path.push(o.id);
        if o.parent == 0 {
            break;
        }
        cur = doc.occurrence_of(o.parent);
    }
    path.reverse();
    path
}

fn out_of_range() -> EngineError {
    bad(CMD, "mass properties exceed supported numeric range")
}

impl Session {
    /// Mass, centre of mass and inertia of every occurrence and rigid group of the design, as
    /// `assembly.mass_properties` returns them (kg, mm, kg·mm²), pending moves included.
    pub fn mass_properties(&self) -> Result<AssemblyMassResult> {
        let mut doc = (*self.doc).clone();
        for occurrence in &mut doc.occurrences {
            if let Some(transform) = self.pending_moves.get(&occurrence.id) {
                occurrence.transform = *transform;
            }
        }
        let state = self.model.state();
        assembly(&doc, &state)
    }

    /// The closed bodies that have no material, by name in model order: their mass is unknown
    /// unless the session weighs them at the default density (`unassigned_material_mass`).
    pub fn bodies_without_material(&self) -> Vec<String> {
        let state = self.model.state();
        let mut names: Vec<String> = Vec::new();
        for body in &state.bodies {
            if !has_material(&self.doc, body) && !names.contains(&body.name) && crate::cmd::inspect::encloses_volume(&body.body) {
                names.push(body.name.clone());
            }
        }
        names
    }
}

/// How one body is weighed: its material and density, and how its mass is known.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Weighing {
    /// The material it is weighed as; `None` when it has none and its mass is unknown.
    pub material: Option<String>,
    /// g/cm³; `None` as above.
    pub density: Option<f64>,
    pub status: MassStatus,
    /// For a body a declared mass covers: the density of its own material (g/cm³), what it would
    /// weigh by; `None` without one, or for a body weighed by its material.
    pub modelled: Option<f64>,
}

/// Whether `body` has a material ([`Document::model_body_material`]): its own, else its
/// definition's part material, naming a usable material other than the default one. The
/// library's default material counts as none, since linking a part once wrote it for a body that
/// had no material.
pub(crate) fn has_material(doc: &Document, body: &ModelBody) -> bool {
    doc.model_body_material(body).is_some()
}

/// How `body` is weighed when a body without a material weighs as `unassigned` says: by its
/// material, its own or its part's (`measured`), at the default material's density (`assumed`),
/// or not at all (`unknown`).
pub(crate) fn weigh(doc: &Document, body: &ModelBody, unassigned: UnassignedMaterialMass) -> Weighing {
    if let Some(material) = doc.model_body_material(body) {
        let density = doc.material_density(&material);
        return Weighing { material: Some(material), density, status: MassStatus::Measured, modelled: None };
    }
    let status = unassigned.status();
    if status == MassStatus::Unknown {
        return Weighing { material: None, density: None, status, modelled: None };
    }
    Weighing {
        material: Some(DEFAULT_MATERIAL.into()),
        density: Some(doc.material_density(DEFAULT_MATERIAL).unwrap_or(DEFAULT_DENSITY)),
        status,
        modelled: None,
    }
}

/// How `body` is weighed where `cover` says a declared mass covers it
/// ([`Declarations::cover`]): at the declared density (`declared`), with what its own material
/// would make it weigh; not at all (`unknown`) when the declared mass has no density to spread at
/// (no closed volume it knows of) or two of the designs it comes through declare its standard size
/// at different values, never at its material's density instead; else by its material, as [`weigh`].
pub(crate) fn weigh_covered(doc: &Document, cover: &Cover<'_>, body: &ModelBody, unassigned: UnassignedMaterialMass) -> Weighing {
    match cover {
        Cover::None => weigh(doc, body, unassigned),
        Cover::Declared { density, .. } | Cover::Carried { density, .. } => {
            let own = weigh(doc, body, UnassignedMaterialMass::Unknown);
            let status = if density.is_some() { MassStatus::Declared } else { MassStatus::Unknown };
            Weighing { material: own.material, density: *density, status, modelled: own.density }
        }
        Cover::Mismatch { .. } => {
            let own = weigh(doc, body, UnassignedMaterialMass::Unknown);
            Weighing { material: own.material, density: None, status: MassStatus::Unknown, modelled: own.density }
        }
    }
}

/// What a reader says of the declared masses it met: inner declarations not used, linked
/// declarations that are contradicted, and kept values not used as their parts are made (each a
/// line starting with its code).
#[derive(Default)]
pub(crate) struct DeclaredNotes {
    nested: std::collections::BTreeSet<u64>,
    mismatch: Vec<String>,
    on_make: std::collections::BTreeSet<u64>,
}

impl DeclaredNotes {
    /// Note what `chain` (a placement's definitions, outermost first) says.
    pub(crate) fn placement(&mut self, declared: &Declarations, chain: &[u64]) {
        self.nested.extend(declared.nested(chain));
        if let Some(last) = chain.last()
            && declared.on_make().contains(last)
        {
            self.on_make.insert(*last);
        }
    }

    /// Note what `cover` says of `body`.
    pub(crate) fn body(&mut self, doc: &Document, cover: &Cover<'_>, body: &ModelBody) {
        if let Cover::Mismatch { link, carried, other } = cover {
            let text = format!("body `{}`: {}", body.name, mismatch_text(carried, *other, doc.links.get(link).map(|l| l.path.as_str())));
            if !self.mismatch.contains(&text) {
                self.mismatch.push(text);
            }
        }
    }

    pub(crate) fn warnings(&self, doc: &Document) -> Vec<String> {
        let names = |ids: &std::collections::BTreeSet<u64>| -> String {
            ids.iter()
                .map(|id| format!("`{}`", doc.components.iter().find(|c| c.id == *id).map_or("", |c| c.name.as_str())))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut out = Vec::new();
        if !self.nested.is_empty() {
            out.push(format!(
                "mass_declared_nested: {} {} a declared mass inside a bought part that has one: only the outer value counts",
                names(&self.nested),
                if self.nested.len() == 1 { "has" } else { "have" }
            ));
        }
        for m in &self.mismatch {
            out.push(format!("mass_declared_mismatch: {m}, so its mass is unknown"));
        }
        if !self.on_make.is_empty() {
            out.push(format!(
                "mass_declared_on_make: {} {} a declared mass but {} made, so it is not used (mark it purchased to use it)",
                names(&self.on_make),
                if self.on_make.len() == 1 { "keeps" } else { "keep" },
                if self.on_make.len() == 1 { "is" } else { "are" }
            ));
        }
        out
    }
}

/// For tests that read a total mass, centre of mass or inertia of bodies they give no material:
/// the session weighs such a body at the default density, as sessions did before
/// `unassigned_material_mass`.
#[cfg(test)]
pub(crate) fn weigh_unassigned_as_before(s: &mut Session) {
    s.unassigned_material_mass = UnassignedMaterialMass::DefaultDensity;
}

/// The warning naming the closed bodies without a material (the first 20) and what they weigh:
/// `None` when there are none, or for a status that is neither unknown nor assumed.
pub(crate) fn unassigned_warning(status: MassStatus, names: &[String]) -> Option<String> {
    const NAMED: usize = 20;
    if names.is_empty() {
        return None;
    }
    let what = match status {
        MassStatus::Unknown => "the mass is unknown".to_string(),
        MassStatus::Assumed => format!("the mass is assumed at the default density ({DEFAULT_DENSITY} g/cm³)"),
        MassStatus::NotApplicable | MassStatus::Measured | MassStatus::Declared => return None,
    };
    let mut listed: Vec<String> = names.iter().take(NAMED).map(|b| format!("`{b}`")).collect();
    if names.len() > NAMED {
        listed.push(format!("and {} more", names.len() - NAMED));
    }
    Some(format!("no material assigned, so {what}: {}", listed.join(", ")))
}

/// A body measured once: closed, and if so its volume (mm³), centre (mm) and spread, all in its
/// component's frame before its offset.
struct Shape {
    closed: bool,
    volume: f64,
    centroid: Vec3,
    gyration: Option<Tensor3>,
}

/// [`Session::mass_properties`] of a document and its evaluated state.
pub fn assembly(doc: &Document, state: &ModelState) -> Result<AssemblyMassResult> {
    if doc.occurrences.len() >= MAX_PLACEMENTS {
        return Err(bad(CMD, format!("assembly exceeds {MAX_PLACEMENTS} occurrences")));
    }
    let mut warnings = Vec::new();
    // Index 0 is the design itself; then the occurrences by id.
    let mut ids: Vec<u64> = doc.occurrences.iter().map(|o| o.id).filter(|id| *id != 0).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.insert(0, 0);
    let index: HashMap<u64, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();

    let mut groups = Groups((0..ids.len()).collect());
    let live: Vec<_> = doc.assembly.joints.iter().filter(|j| !j.suppressed).take(MAX_JOINTS).collect();
    let jointed: HashSet<u64> = live.iter().flat_map(|j| [j.a.occurrence, j.b.occurrence]).collect();
    for j in live.iter().filter(|j| j.kind == JointKind::Rigid) {
        if let (Some(&a), Some(&b)) = (index.get(&j.a.occurrence), index.get(&j.b.occurrence)) {
            groups.join(a, b);
        }
    }
    for o in doc.occurrences.iter().filter(|o| o.parent != 0 && !jointed.contains(&o.id)) {
        if let (Some(&child), Some(&parent)) = (index.get(&o.id), doc.occurrence_of(o.parent).and_then(|p| index.get(&p.id))) {
            groups.join(child, parent);
        }
    }
    for c in doc.components.iter().filter(|c| doc.occurrences.iter().any(|o| o.parent == c.id)) {
        let copies = doc.occurrences.iter().filter(|o| o.component == c.id).count();
        if copies > 1 {
            warnings.push(format!(
                "`{}` is placed {copies} times: the occurrences inside it are listed at its first placement only, where joints place them",
                c.name
            ));
        }
    }

    // Each placed body measured once, on worker threads.
    let owners = doc.model_body_components(state);
    let placed: HashSet<u64> =
        ids.iter().map(|id| if *id == 0 { 0 } else { doc.occurrences.iter().find(|o| o.id == *id).map_or(u64::MAX, |o| o.component) }).collect();
    let measured: Vec<usize> = (0..state.bodies.len()).filter(|i| owners.get(*i).is_some_and(|c| placed.contains(c))).collect();
    let shapes = solidcraft_kernel::map_on_threads(&measured, 16, |&i| -> Result<Shape> {
        let body = state.bodies.get(i).ok_or_else(|| EngineError::Other("body index out of range".into()))?;
        let closed = crate::cmd::inspect::encloses_volume(&body.body);
        if !closed {
            return Ok(Shape { closed, volume: 0.0, centroid: Vec3::ZERO, gyration: None });
        }
        let sheet = state.sheets.iter().find(|sheet| sheet.body == body.definition_name() && !sheet.perforations.is_empty());
        let (volume, centroid) = if sheet.is_some() {
            let measured = super::inspect::measure_body(body, Some(state))?;
            (measured.volume, measured.centroid)
        } else {
            let measured = solidcraft_kernel::measure_mass(&body.body)?;
            (measured.volume, measured.centroid)
        };
        let mut moments = solidcraft_io::mass_properties(&body.body)?;
        if let (Some(sheet), Some(moments)) = (sheet, moments.as_mut()) {
            sheet.correct_perforation_mass_properties(moments, &IDENTITY)?;
        }
        let gyration = moments.and_then(|p| p.gyration());
        Ok(Shape { closed, volume, centroid, gyration })
    });
    let mut shape: BTreeMap<usize, Shape> = BTreeMap::new();
    for (i, s) in measured.into_iter().zip(shapes) {
        shape.insert(i, s.ok_or_else(|| bad(CMD, "measuring a body failed"))??);
    }

    let mut occurrences = Vec::with_capacity(ids.len());
    let mut totals: Vec<Option<MassBody>> = Vec::with_capacity(ids.len());
    let mut assumed_material: Vec<String> = Vec::new();
    let declared = Declarations::new(doc, state);
    let mut notes = DeclaredNotes::default();
    let mut not_in_dynamics: Vec<String> = Vec::new();
    let mut unspread: Vec<String> = Vec::new();
    for (i, &id) in ids.iter().enumerate() {
        let (component, name, world, path, fixed) = if id == 0 {
            (0, doc.name.clone(), IDENTITY, Vec::new(), true)
        } else {
            // Every id came from `doc.occurrences`, so the occurrence is there.
            let o = doc.occurrences.iter().find(|o| o.id == id);
            let (component, name, grounded) = o.map_or((u64::MAX, String::new(), false), |o| (o.component, o.name.clone(), o.grounded));
            (component, name, joints::occurrence_world(doc, id), canonical_path(doc, id), grounded)
        };
        if world.iter().flatten().any(|x| !x.is_finite()) {
            return Err(out_of_range());
        }
        let (mut bodies, mut parts, mut skipped, mut status) = (Vec::new(), Vec::new(), 0, MassStatus::NotApplicable);
        let chain = declared.chain(0, &path);
        notes.placement(&declared, &chain);
        // A bought part declared without a closed body: no body to carry its mass. One with closed
        // bodies it cannot spread its mass over leaves their mass unknown.
        if declared.outermost(&chain).is_some_and(|d| d.component == component)
            && declared.density(component).is_none()
            && let Some(c) = doc.components.iter().find(|c| c.id == component)
            && !not_in_dynamics.contains(&c.name)
        {
            not_in_dynamics.push(c.name.clone());
            if declared.volume_below(component) > 0.0 {
                unspread.push(c.name.clone());
            }
        }
        for (k, body) in state.bodies.iter().enumerate().filter(|(k, _)| owners.get(*k) == Some(&component)) {
            let Some(s) = shape.get(&k) else { continue };
            let cover = declared.cover(&chain, body);
            notes.body(doc, &cover, body);
            // A dynamics model needs a mass: without a material, the default material's density.
            // A declared mass that cannot be spread, or that linked designs disagree on, leaves the
            // body's mass unknown: it is left out, never weighed at its material's density instead.
            let weighing = weigh_covered(doc, &cover, body, UnassignedMaterialMass::DefaultDensity);
            let weighs_at = if weighing.status == MassStatus::Unknown { None } else { Some(weighing.density.unwrap_or(DEFAULT_DENSITY)) };
            let mut entry = BodyMassEntry {
                name: body.name.clone(),
                material: weighing.material.unwrap_or_else(|| DEFAULT_MATERIAL.to_string()),
                density_g_cm3: weighs_at.or(weighing.modelled).unwrap_or(DEFAULT_DENSITY),
                closed: s.closed,
                ..BodyMassEntry::default()
            };
            if s.closed {
                entry.mass_status = weighing.status;
                status = status.max(weighing.status);
                if weighing.status == MassStatus::Assumed && !assumed_material.contains(&body.name) {
                    assumed_material.push(body.name.clone());
                }
                let at = doc.model_body_offset(body).map_or(world, |offset| mat_mul(&world, offset));
                let l = linear(&at);
                let volume = s.volume * det3(&l).abs();
                if !volume.is_finite() {
                    return Err(out_of_range());
                }
                entry.volume_mm3 = Some(volume);
                if let Some(density) = weighs_at {
                    // g/cm³ × mm³ is mg; kg is 1e-6 of that.
                    let mass = volume * density * 1e-6;
                    let inertia = s.gyration.map(|g| inertia::from_gyration(&inertia::transformed(&g, &l), mass));
                    let part = MassBody { mass, center: apply_point(&at, s.centroid), inertia };
                    if !part.is_finite() {
                        return Err(out_of_range());
                    }
                    if inertia.is_none() {
                        warnings.push(format!("body `{}`: its mesh does not close, so its inertia is unknown", body.name));
                    }
                    parts.push(part);
                    entry.mass_kg = Some(mass);
                } else if !matches!(cover, Cover::Mismatch { .. }) {
                    // A contradicted one's own warning says why.
                    warnings.push(format!(
                        "body `{}`: the declared mass that covers it cannot be spread over it, so its mass is unknown: it is left out",
                        body.name
                    ));
                }
            } else {
                skipped += 1;
                warnings.push(format!("body `{}` is not a closed solid: it adds no mass", body.name));
            }
            bodies.push(entry);
        }
        let total = MassBody::combine(&parts);
        if total.is_none() && parts.iter().map(|p| p.mass).sum::<f64>() > 0.0 {
            return Err(out_of_range());
        }
        if total.is_some() && rotation(&world).is_none() {
            warnings.push(format!("`{name}` is scaled: its inertia in its own axes is left out"));
        }
        totals.push(total);
        occurrences.push(OccurrenceMass {
            occurrence: id,
            name,
            component,
            path,
            group: i,
            fixed,
            frame: frame_of(&world),
            bodies,
            open_bodies_skipped: skipped,
            mass: total.map(|t| rigid_mass(&t, &world)),
            mass_status: status,
        });
    }

    // Groups in order of their lowest occurrence id (their union-find root).
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..occurrences.len() {
        by_root.entry(groups.root(i)).or_default().push(i);
    }
    let mut out_groups = Vec::with_capacity(by_root.len());
    for (g, members) in by_root.values().enumerate() {
        let fixed = members.iter().any(|&m| occurrences.get(m).is_some_and(|o| o.fixed));
        let frame_occurrence = members.first().and_then(|&m| ids.get(m)).copied().unwrap_or(0);
        let world = if frame_occurrence == 0 { IDENTITY } else { joints::occurrence_world(doc, frame_occurrence) };
        let parts: Vec<MassBody> = members.iter().filter_map(|&m| totals.get(m).copied().flatten()).collect();
        let status = members.iter().filter_map(|&m| occurrences.get(m)).map(|o| o.mass_status).max().unwrap_or_default();
        let total = MassBody::combine(&parts);
        if total.is_none() && !parts.is_empty() {
            return Err(out_of_range());
        }
        for &m in members {
            if let Some(o) = occurrences.get_mut(m) {
                o.group = g;
            }
        }
        out_groups.push(RigidGroupMass {
            group: g,
            occurrences: members.iter().filter_map(|&m| ids.get(m).copied()).collect(),
            fixed,
            frame_occurrence,
            frame: frame_of(&world),
            mass: total.map(|t| rigid_mass(&t, &world)),
            mass_status: status,
        });
    }
    warnings.extend(unassigned_warning(MassStatus::Assumed, &assumed_material));
    warnings.extend(notes.warnings(doc));
    for name in &not_in_dynamics {
        if unspread.contains(name) {
            warnings.push(format!(
                "`{name}` is bought with a declared mass that cannot be spread over its closed bodies: their mass is unknown and it is left out"
            ));
        } else {
            warnings.push(format!("`{name}` is bought with a declared mass but has no closed body to carry it: it is left out"));
        }
    }
    Ok(AssemblyMassResult { occurrences, groups: out_groups, assumed_material, not_in_dynamics, warnings, param_warnings: Vec::new() })
}

fn run(s: &mut Session, _p: &Value) -> Result<Value> {
    let r = s.mass_properties()?;
    serde_json::to_value(r).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(test)]
#[path = "mass_properties_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
