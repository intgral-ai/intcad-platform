//! Which definitions are one part (Intcad #19). A part number names one part: definitions that
//! share one are one row only when they are one part, which is placements of one definition,
//! definitions linked to one design file, one size of one standard part, or definitions that
//! measure the same (each body of them and placed below them where it sits in the definition's own
//! frame, within [`same_measure`]'s tolerance) with the same description, revision, materials,
//! finish, process and free properties, and whose parts placed below them have the same part
//! properties. Any other definitions that share a number are rows of their own, and
//! [`Tree::differs`] says what tells two of them apart.
//!
//! Every list reads this (`list_with`), so `assembly.bom`, item numbers, parts lists and balloons
//! agree on the rows. A part number only one definition has is never measured.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use solidcraft_geom::prelude::*;
use solidcraft_kernel::BodyMeasure;

use super::{Entry, Group, Holds, Part, Row, Tree, too_big};
use crate::{BomType, DEFAULT_MATERIAL, IDENTITY, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, Mat, ModelBody, Result, apply_point, mat_mul};

/// A definition's part number, description, revision, finish, process, static material and free
/// properties.
type Named = (String, String, String, String, String, String, BTreeMap<String, String>);

/// What two definitions that share a part number are compared on besides their bodies.
#[derive(PartialEq, Debug)]
struct Facts {
    description: String,
    revision: String,
    /// The material of each body of it and placed below it ([`Contents`]), sorted. Empty is none,
    /// and so is the library's default material: a link writes it for a source body without one.
    materials: Vec<String>,
    /// The same, of the bodies placed below it only: what it holds.
    held: Vec<String>,
    /// The static material typed in for it.
    stated: String,
    finish: String,
    process: String,
    properties: BTreeMap<String, String>,
    /// What the definitions placed below it are called, each once, sorted: a subassembly whose
    /// screw has another part number or finish is another part.
    contents: Vec<Named>,
}

/// Where a body counts when the definition and what it holds are listed separately.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyScope {
    Own,
    Nested,
    Purchased,
}

/// What a definition is made of, to tell parts apart: every body of it and placed below it (not in
/// a reference), each with where it sits in the definition's own frame, so a subassembly is
/// compared on its contents and not only on its own bodies; its bill of materials type, then the
/// different types placed below it; and the definitions placed below it.
struct Contents<'a> {
    bodies: Vec<(&'a ModelBody, Mat, BodyScope)>,
    types: (BomType, BTreeSet<BomType>),
    placed: BTreeSet<u64>,
}

/// The facts and measured contents of the definitions asked about, each worked out once for the
/// [`Tree`].
#[derive(Default)]
pub(super) struct Cache<'a> {
    /// Where each occurrence puts its component in its parent's frame.
    transforms: Option<HashMap<u64, Mat>>,
    facts: BTreeMap<u64, Facts>,
    /// `None` past the walk's limits.
    contents: HashMap<u64, Option<Contents<'a>>>,
    /// Each definition's contents measured in its own frame; `None` when one could not be measured.
    shapes: BTreeMap<u64, Option<Vec<(BodyMeasure, BodyScope)>>>,
}

/// Two measured solids are the same: volume, area, centre of mass and bounding box agree within
/// about 1e-4 of their size, what a STEP round trip changes in the measure of a curved face.
pub fn same_measure(a: &BodyMeasure, b: &BodyMeasure) -> bool {
    let tolerance = 1e-4 * (1.0 + (a.bbox.max - a.bbox.min).len());
    (a.volume - b.volume).abs() <= 1e-4 * (1.0 + a.volume.abs())
        && (a.area - b.area).abs() <= 1e-4 * (1.0 + a.area.abs())
        && a.centroid.dist(b.centroid) <= tolerance
        && a.bbox.min.dist(b.bbox.min) <= tolerance
        && a.bbox.max.dist(b.bbox.max) <= tolerance
}

/// Text in natural order: a run of digits compares by its value (PN-2 before PN-10, however long
/// the run), anything else byte by byte; text that compares equal so (PN-040 and PN-40) is ordered
/// byte by byte, so different text is never equal.
pub fn natural(a: &str, b: &str) -> Ordering {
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

impl<'a> Cache<'a> {
    fn named(tree: &Tree<'a>, id: u64) -> Named {
        let (metadata, properties) = match id {
            0 => (&tree.doc.metadata, None),
            _ => match tree.components.get(&id) {
                Some(c) => (&c.metadata, Some(&c.properties)),
                None => return Named::default(),
            },
        };
        let text = |value: Option<&str>| value.unwrap_or_default().to_string();
        (
            text(metadata.part_number()),
            text(metadata.description()),
            text(metadata.revision()),
            text(metadata.finish()),
            text(metadata.process()),
            text(metadata.material()),
            properties.cloned().unwrap_or_default(),
        )
    }

    /// What a definition is made of, worked out once; `None` past the walk's limits.
    fn contents(&mut self, tree: &Tree<'a>, id: u64) -> Option<&Contents<'a>> {
        if !self.contents.contains_key(&id) {
            let found = self.walk(tree, id);
            self.contents.insert(id, found);
        }
        self.contents.get(&id).and_then(Option::as_ref)
    }

    fn walk(&mut self, tree: &Tree<'a>, id: u64) -> Option<Contents<'a>> {
        let transforms = self.transforms.get_or_insert_with(|| tree.doc.occurrences.iter().map(|o| (o.id, o.transform)).collect());
        let own_type = tree.components.get(&id).map(|c| c.metadata.bom_type()).unwrap_or_default();
        let mut contents = Contents { bodies: Vec::new(), types: (own_type, BTreeSet::new()), placed: BTreeSet::new() };
        let mut placements = 0usize;
        let mut stack = vec![(id, IDENTITY, 0usize, BodyScope::Own)];
        while let Some((component, at, depth, scope)) = stack.pop() {
            contents.bodies.extend(tree.own_bodies(component).iter().map(|body| (*body, at, scope)));
            for placed in tree.contents(component) {
                placements += 1;
                if depth >= MAX_PLACEMENT_DEPTH || placements > MAX_PLACEMENTS {
                    return None;
                }
                let bom_type = placed.member.bom_type;
                let child_scope = match (scope, bom_type) {
                    (_, BomType::Reference) => continue,
                    (BodyScope::Purchased, _) | (_, BomType::Purchased) => BodyScope::Purchased,
                    (_, BomType::Phantom) => scope,
                    _ => BodyScope::Nested,
                };
                contents.types.1.insert(bom_type);
                contents.placed.insert(placed.member.component);
                let place = transforms.get(&placed.occurrence).copied().unwrap_or(IDENTITY);
                stack.push((placed.member.component, mat_mul(&at, &place), depth + 1, child_scope));
            }
        }
        Some(contents)
    }

    fn facts(&mut self, tree: &Tree<'a>, id: u64) -> Option<&Facts> {
        if !self.facts.contains_key(&id) {
            let facts = self.facts_of(tree, id);
            self.facts.insert(id, facts);
        }
        self.facts.get(&id)
    }

    fn facts_of(&mut self, tree: &Tree<'a>, id: u64) -> Facts {
        let doc = tree.doc;
        let material = |body: &ModelBody| {
            let name = doc.body_material(&body.name);
            if name.eq_ignore_ascii_case(DEFAULT_MATERIAL) { String::new() } else { name }
        };
        let (mut materials, mut held, mut contents) = (Vec::new(), Vec::new(), Vec::new());
        if let Some(found) = self.contents(tree, id) {
            materials = found.bodies.iter().map(|(body, _, _)| material(body)).collect();
            held = found.bodies.iter().filter(|(_, _, scope)| *scope != BodyScope::Own).map(|(body, _, _)| material(body)).collect();
            contents = found.placed.iter().map(|c| Self::named(tree, *c)).collect();
        }
        materials.sort();
        held.sort();
        contents.sort();
        contents.dedup();
        let (_, description, revision, finish, process, stated, properties) = Self::named(tree, id);
        Facts { description, revision, materials, held, stated, finish, process, properties, contents }
    }

    /// A body measured where `at` puts it in a definition's own frame (after the body's own offset
    /// into its component's frame). A move without a turn moves the body's own measurement; any
    /// other placement is measured as placed.
    fn measure_at(tree: &Tree<'a>, body: &ModelBody, at: &Mat) -> Option<BodyMeasure> {
        let place = tree.doc.model_body_offset(body).map_or(*at, |offset| mat_mul(at, offset));
        // Only moved: its upper 3 × 3, the turn, is the identity's.
        let moved = place.iter().zip(IDENTITY).take(3).all(|(axis, unit)| axis.iter().zip(unit).take(3).all(|(x, y)| *x == y));
        if !moved {
            return solidcraft_kernel::transform_matrix(&body.body, place).and_then(|t| solidcraft_kernel::measure(&t)).ok();
        }
        let mut m = body.measure().ok()?;
        m.centroid = apply_point(&place, m.centroid);
        m.bbox.min = apply_point(&place, m.bbox.min);
        m.bbox.max = apply_point(&place, m.bbox.max);
        Some(m)
    }

    /// A definition's contents measured in its own frame, worked out once; `None` when one could
    /// not be measured.
    fn shape(&mut self, tree: &Tree<'a>, id: u64) -> Option<&[(BodyMeasure, BodyScope)]> {
        if !self.shapes.contains_key(&id) {
            let measured = self
                .contents(tree, id)
                .and_then(|c| c.bodies.iter().map(|(body, at, scope)| Self::measure_at(tree, body, at).map(|m| (m, *scope))).collect());
            self.shapes.insert(id, measured);
        }
        self.shapes.get(&id).and_then(Option::as_deref)
    }

    /// Whether the contents measure the same in their own frames, optionally checking which bodies
    /// count toward a row when what it holds is listed separately.
    fn same_shape(&mut self, tree: &Tree<'a>, a: u64, b: u64, match_scope: bool) -> bool {
        for id in [a, b] {
            self.shape(tree, id);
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

    /// The design file a definition is linked to, and the configuration of it.
    fn link(tree: &Tree<'a>, id: u64) -> Option<(&'a str, Option<u64>)> {
        tree.doc.links.get(&id).map(|l| (l.path.as_str(), l.configuration))
    }

    /// Whether two definitions are one part.
    fn same_part(&mut self, tree: &Tree<'a>, a: u64, b: u64) -> bool {
        if Self::link(tree, a).is_some_and(|l| Self::link(tree, b) == Some(l)) {
            return true;
        }
        let parts = &tree.doc.parts;
        if parts.get(&a).is_some_and(|p| parts.get(&b) == Some(p)) {
            return true;
        }
        for id in [a, b] {
            self.facts(tree, id);
        }
        let same_facts = self.facts.get(&a).is_some_and(|x| self.facts.get(&b) == Some(x));
        same_facts && self.same_shape(tree, a, b, true)
    }

    /// What differs between two definitions, in the order [`Tree::differs`] says.
    fn differs(&mut self, tree: &Tree<'a>, a: u64, b: u64, one: bool) -> Vec<&'static str> {
        let mut out = Vec::new();
        let same_geometry = self.same_shape(tree, a, b, false);
        for id in [a, b] {
            self.contents(tree, id);
        }
        let types = |id: u64| self.contents.get(&id).and_then(Option::as_ref).map(|c| &c.types);
        let other_types = match (types(a), types(b)) {
            (Some((x, xs)), Some((y, ys))) => x != y || (!xs.is_empty() && !ys.is_empty() && xs != ys),
            (x, y) => x.is_some() != y.is_some(),
        };
        if other_types || (same_geometry && !self.same_shape(tree, a, b, true)) {
            out.push("bom_type");
        }
        for id in [a, b] {
            self.facts(tree, id);
        }
        if let (Some(x), Some(y)) = (self.facts.get(&a), self.facts.get(&b)) {
            // One part's own description and the like are one row's; what it holds may differ. Held
            // bodies of their own count differ in contents or geometry, not material.
            let materials = if one { x.held.len() != y.held.len() || x.held == y.held } else { x.materials == y.materials && x.stated == y.stated };
            let fields = [
                ("description", one || x.description == y.description),
                ("revision", one || x.revision == y.revision),
                ("material", materials),
                ("finish", one || x.finish == y.finish),
                ("process", one || x.process == y.process),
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

    /// Each of `members` and the definition that stands for its part among them: the first (lowest
    /// id) of those it is one part with, directly or through others. Only definitions that could
    /// be one part are compared: those linked to a file or of a standard size with each other, and
    /// any two with equal facts, as many bodies and volumes that add up alike within what
    /// [`same_measure`] allows. So a kit of many different parts is not compared pair by pair.
    fn classes(&mut self, tree: &Tree<'a>, mut members: Vec<u64>) -> BTreeMap<u64, u64> {
        members.sort_unstable();
        members.dedup();
        // One definition is its own part: nothing to compare, so nothing is measured.
        if members.len() < 2 {
            return members.into_iter().map(|m| (m, m)).collect();
        }
        // Each member's class, as the index of a member with a lower index in it.
        let mut root: Vec<usize> = (0..members.len()).collect();
        // Joins the classes of the members at `i` and `j` (`i` lower) when they are one part.
        let join = |cache: &mut Self, root: &mut Vec<usize>, i: usize, j: usize| {
            let (ci, cj) = (class_of(root, i), class_of(root, j));
            if ci != cj
                && let (Some(a), Some(b)) = (members.get(i), members.get(j))
                && cache.same_part(tree, *a, *b)
                && let Some(r) = root.get_mut(ci.max(cj))
            {
                *r = ci.min(cj);
            }
        };
        let sourced: Vec<usize> = (0..members.len())
            .filter(|i| members.get(*i).is_some_and(|id| Self::link(tree, *id).is_some() || tree.doc.parts.contains_key(id)))
            .collect();
        for (k, i) in sourced.iter().enumerate() {
            for j in sourced.iter().skip(k + 1) {
                join(self, &mut root, *i, *j);
            }
        }
        // The others by their facts and number of bodies; in each, by the bodies' total volume.
        let mut groups: BTreeMap<(String, usize), Vec<(f64, f64, usize)>> = BTreeMap::new();
        for (i, id) in members.iter().enumerate() {
            let Some(facts) = self.facts(tree, *id).map(|f| format!("{f:?}")) else { continue };
            let Some(shape) = self.shape(tree, *id) else { continue };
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

impl<'a> Tree<'a> {
    /// Each of `ids` and the definition that stands for its part among them
    /// (the lowest id of those it is one part with).
    pub(super) fn classes(&mut self, ids: Vec<u64>) -> BTreeMap<u64, u64> {
        let mut cache = std::mem::take(&mut self.identity);
        let out = cache.classes(self, ids);
        self.identity = cache;
        out
    }

    /// Each definition among `entries` that shares its part number with another of them, and the
    /// definition that stands for its part. A definition that isn't here is its own part.
    pub(super) fn identify(&mut self, entries: &[Entry]) -> HashMap<u64, u64> {
        let mut by_number: BTreeMap<&'a str, Vec<u64>> = BTreeMap::new();
        for entry in entries {
            if let Some(Part::Number(number)) = self.part(entry.member, Group::PartNumber) {
                by_number.entry(number).or_default().push(entry.member.component);
            }
        }
        let mut out = HashMap::new();
        for mut members in by_number.into_values() {
            members.sort_unstable();
            members.dedup();
            if members.len() > 1 {
                out.extend(self.classes(members));
            }
        }
        out
    }

    /// The definitions without a part number held by rows that would be one (one part number, part
    /// and type) but for their kits: copies of one kit could make them one row. Elsewhere such a
    /// part stands for itself, so a kit alone is never compared part by part.
    pub(super) fn loose(&self, entries: &[Entry], kids: &[Vec<usize>], kits: &[u32], same: &HashMap<u64, u64>) -> Vec<u64> {
        let mut rows: BTreeMap<(&'a str, u64, BomType), Vec<usize>> = BTreeMap::new();
        for (i, entry) in entries.iter().enumerate() {
            if let Some(Part::Number(number)) = self.part(entry.member, Group::PartNumber) {
                let class = same.get(&entry.member.component).copied().unwrap_or_default();
                rows.entry((number, class, entry.member.bom_type)).or_default().push(i);
            }
        }
        let mut loose = Vec::new();
        for members in rows.values() {
            let different: BTreeSet<u32> = members.iter().filter_map(|i| kits.get(*i).copied()).collect();
            if different.len() < 2 {
                continue;
            }
            // Everything these hold, to any depth.
            let mut stack: Vec<usize> = members.iter().flat_map(|i| kids.get(*i).into_iter().flatten().copied()).collect();
            while let Some(k) = stack.pop() {
                let Some(held) = entries.get(k) else { continue };
                if matches!(self.part(held.member, Group::PartNumber), Some(Part::Definition(_))) {
                    loose.push(held.member.component);
                }
                stack.extend(kids.get(k).into_iter().flatten().copied());
            }
        }
        loose.sort_unstable();
        loose.dedup();
        loose
    }

    /// What differs between definitions `a` and `b`, of `description`, `revision`, `material`,
    /// `finish`, `process`, `properties`, `contents`, `geometry` and `bom_type`. For one part on
    /// rows of its own (`one`), only what tells those rows apart: what its contents are made of,
    /// their bill of materials types, what they are called and their geometry. Bill of materials
    /// types differ when the definitions' own do, or when both hold parts and the types of those
    /// differ (a kit and a part alone differ in contents, not type).
    pub fn differs(&mut self, a: u64, b: u64, one: bool) -> Vec<&'static str> {
        let mut cache = std::mem::take(&mut self.identity);
        let out = cache.differs(self, a, b, one);
        self.identity = cache;
        out
    }

    /// A component's own bodies, in body order (a part's copies counted with it are not among
    /// them).
    pub fn bodies_of(&self, component: u64) -> &[&'a ModelBody] {
        self.own_bodies(component)
    }

    /// The definitions one of `component` stands for in `row`, each with how many of it: itself
    /// once, and what is placed inside it that the row weighs with it. What a row's shop columns
    /// (materials, sheet thickness, mass and how it is known) read.
    pub fn stood_for(&self, row: &Row, component: u64) -> Result<Vec<(u64, u64)>> {
        let mut held: BTreeMap<u64, u64> = BTreeMap::from([(component, 1)]);
        if row.stands_for == Holds::Own {
            return Ok(held.into_iter().collect());
        }
        let mut placements = 0usize;
        let mut stack = vec![(component, 1u64, 0usize)];
        while let Some((id, n, depth)) = stack.pop() {
            for child in self.adding(id, row.stands_for) {
                placements += 1;
                if depth >= MAX_PLACEMENT_DEPTH || placements > MAX_PLACEMENTS {
                    return Err(too_big());
                }
                let times = n.saturating_mul(self.per_placement(child.component) as u64);
                let of = held.entry(child.component).or_default();
                *of = of.saturating_add(times);
                stack.push((child.component, times, depth + 1));
            }
        }
        Ok(held.into_iter().collect())
    }
}
