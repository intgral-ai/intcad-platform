//! Contracts and result types for the commands in `cmd/mass_properties.rs`.
//!
//! The reply types are also the Rust API a dynamics solver reads (`Session::mass_properties`):
//! units are kg, mm and kg·mm² throughout.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Mass, centre of mass and inertia tensor of every occurrence of the design and of every rigid
/// group (occurrences joined by rigid joints, which move as one body), from each body's material
/// density. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct AssemblyMassParams {}

/// How a mass is known. The order matters: several masses taken together are known as well as
/// the least certain of them (`max`), so a total with one unknown body is unknown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MassStatus {
    /// Nothing to weigh: an open body, or a placement or group without a closed body.
    #[default]
    NotApplicable,
    /// From each body's volume and the density of the material assigned to it.
    Measured,
    /// A bought part's mass as its supplier declares it, spread over its closed bodies by their
    /// volume.
    Declared,
    /// A body has no material, so it was weighed at the default material's density.
    Assumed,
    /// A body has no material and no density was assumed for it: the mass is not known.
    Unknown,
}

/// What a body without a material weighs in `component.properties`, `occurrence.properties` and
/// `inspect.measure`. It belongs to the session (`Session::unassigned_material_mass`): the host
/// sets it when the session starts, and no command changes it. `assembly.mass_properties` and
/// URDF export always weigh such a body at the default material's density, since a dynamics
/// model needs a number, and list it as assumed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnassignedMaterialMass {
    /// Its mass is unknown (`null`, `mass_status: unknown`), and so is every total that
    /// includes it.
    #[default]
    Unknown,
    /// As before this setting: at the default material's density, `mass_status: assumed`.
    DefaultDensity,
}

impl UnassignedMaterialMass {
    pub const ALL: [Self; 2] = [Self::Unknown, Self::DefaultDensity];

    /// Its name, as hosts and options spell it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::DefaultDensity => "default_density",
        }
    }

    /// The setting `word` names (exactly, as `name` spells it).
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == word)
    }

    /// How the mass of a body without a material is known under this setting.
    pub fn status(self) -> MassStatus {
        match self {
            Self::Unknown => MassStatus::Unknown,
            Self::DefaultDensity => MassStatus::Assumed,
        }
    }
}

/// A placed coordinate frame in world coordinates (mm): its origin and its unit axes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MassFrame {
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub z: [f64; 3],
}

/// Mass, centre of mass and inertia tensor of one rigid body (or of several taken as one).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RigidMass {
    /// Mass in kg.
    pub mass_kg: f64,
    /// Centre of mass in world coordinates, mm.
    pub center_of_mass_mm: [f64; 3],
    /// Centre of mass in the frame's coordinates, mm.
    pub center_of_mass_local_mm: [f64; 3],
    /// Inertia tensor about the centre of mass, world axes, kg·mm², row by row: the moments on
    /// the diagonal (Ixx = ∫ (y² + z²) dm …), the negated products of inertia off it
    /// (−∫ x y dm …), as URDF and most dynamics libraries take it. `null` when a closed body's
    /// mesh does not close (a warning names it).
    pub inertia_world_kg_mm2: Option<[[f64; 3]; 3]>,
    /// The same tensor in the frame's axes, kg·mm². `null` as above, or when the frame is
    /// scaled (its axes are not a rotation).
    pub inertia_local_kg_mm2: Option<[[f64; 3]; 3]>,
}

/// One body of an occurrence.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BodyMassEntry {
    pub name: String,
    /// Its physical material (the default material when none is assigned).
    pub material: String,
    /// The density it is weighed at; for a body whose mass is unknown (a declared mass that
    /// cannot be spread over it or that linked designs disagree on), its material's, which it is
    /// not weighed at.
    pub density_g_cm3: f64,
    /// A closed solid: an open body (a surface) has no volume and adds no mass.
    pub closed: bool,
    /// Volume in mm³ and mass in kg, for a closed body only.
    pub volume_mm3: Option<f64>,
    pub mass_kg: Option<f64>,
    /// `measured` with a material, `assumed` without one (weighed at the default material's
    /// density), `declared` under a declared mass, `unknown` (no mass) under a declared mass that
    /// cannot be spread over it or that linked designs disagree on, `not_applicable` for an open
    /// body.
    #[serde(default)]
    pub mass_status: MassStatus,
}

/// One occurrence (0: the design's own bodies, which never move).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OccurrenceMass {
    pub occurrence: u64,
    pub name: String,
    /// The component it places.
    pub component: u64,
    /// Occurrence ids from the top of the assembly down (empty for 0).
    pub path: Vec<u64>,
    /// Index of its rigid group in `groups`.
    pub group: usize,
    /// Grounded, or the design itself.
    pub fixed: bool,
    /// The occurrence's frame (its component's origin and axes as placed).
    pub frame: MassFrame,
    pub bodies: Vec<BodyMassEntry>,
    /// Bodies left out because they are not closed solids.
    pub open_bodies_skipped: usize,
    /// Its own bodies' totals in its frame; `null` when it holds no closed body.
    pub mass: Option<RigidMass>,
    /// How its mass is known: `assumed` when one of its closed bodies has no material, else
    /// `measured`; `not_applicable` when it holds no closed body.
    #[serde(default)]
    pub mass_status: MassStatus,
}

/// Occurrences that move as one body.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RigidGroupMass {
    /// Its index in `groups`.
    pub group: usize,
    /// The occurrences it holds, ascending (0: the design's own bodies).
    pub occurrences: Vec<u64>,
    /// Holds the design itself or a grounded occurrence: it does not move.
    pub fixed: bool,
    /// The occurrence whose frame `frame` is: 0 (world) for a fixed group holding the design,
    /// else the group's lowest occurrence id.
    pub frame_occurrence: u64,
    pub frame: MassFrame,
    /// Totals of all its occurrences in `frame` (parallel-axis theorem); `null` when massless.
    pub mass: Option<RigidMass>,
    /// How its mass is known, as its least certain occurrence's (`assumed` before `measured`);
    /// `not_applicable` when none of them holds a closed body.
    #[serde(default)]
    pub mass_status: MassStatus,
}

/// What `assembly.mass_properties` returns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssemblyMassResult {
    /// Every occurrence, the design's own bodies (0) first, then by occurrence id.
    pub occurrences: Vec<OccurrenceMass>,
    /// The rigid groups, in order of their lowest occurrence id.
    pub groups: Vec<RigidGroupMass>,
    /// Closed bodies without a material, weighed at the default material's density because a
    /// dynamics model needs a mass (each listed once, in `occurrences` order). A warning names them too.
    #[serde(default)]
    pub assumed_material: Vec<String>,
    /// Bought parts with a declared mass and no closed body to carry it, by name: left out of the
    /// dynamics model (a warning names them too), though the design's properties count them.
    #[serde(default)]
    pub not_in_dynamics: Vec<String>,
    /// Approximations made (open bodies, repeated subassemblies, scaled frames, assumed
    /// materials).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[cfg(test)]
#[path = "mass_properties_tests.rs"]
mod tests;
