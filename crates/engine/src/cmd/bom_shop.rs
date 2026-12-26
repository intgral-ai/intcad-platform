//! What a shop needs to quote a row of `assembly.bom` (Intcad #19, #22, #23), read from the rows
//! `solidcraft_doc::bom` lists: whether it is bought or made, its materials as assigned to its
//! bodies and whether every body has one, its sheet thickness, its process, and what one weighs
//! and how that is known. A closed body without a material has an unknown mass, never a guessed
//! one, so a row with one has none and neither has the total. The totals add each top row's mass
//! times its count.
//!
//! `conflicts` lists the part numbers that name more than one thing with what differs (never
//! nothing): different parts share it (each a row of its own, as `solidcraft_doc::bom` splits
//! them), or one part is on rows of different bill of materials types or kits. `warnings` lists
//! what to settle first, each problem once with its rows. The CSV writes every column, the six
//! oldest first, after a UTF-8 byte order mark; its `conflict` column names the other rows.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::bom::{Bom, Row, Static, Tree, item_text};
use solidcraft_doc::metadata::{FINISH, Metadata, PROCESS};
use solidcraft_doc::{BomType, ModelBody, ModelState};

use crate::cmd::inspect::encloses_volume;
use crate::cmd::mass_properties::{has_material, weigh};
use crate::params::bad;
use crate::schema::bom::{BomConflict, BomWarning, BomWarningCode, MakeOrBuy, MaterialStatus};
use crate::schema::mass_properties::MassStatus;
use crate::{Result, Session};

/// Every row counts pieces.
pub(super) const UNIT: &str = "EA";

/// Pairs compared between two looks at the watch over a bill of materials ([`conflicts`]).
const PAIRS_PER_LOOK: usize = 256;

/// Refuses to go on when a window that watches this bill of materials (as Properties watches its
/// measuring) no longer wants it.
pub(super) fn stopped(cmd: &str) -> Result<()> {
    if solidcraft_kernel::watch::cancelled() { Err(bad(cmd, "cancelled")) } else { Ok(()) }
}

/// One body as a row reads it.
#[derive(Clone)]
struct BodyFacts {
    name: String,
    /// Its material as the design spells it; `None` without one.
    material: Option<String>,
    /// A sheet metal body's thickness in mm.
    thickness: Option<f64>,
    /// Whether it encloses a volume: an open body (a construction surface) is not made.
    closed: bool,
    /// How its mass is known (`not_applicable`: an open body, or a list that weighs nothing) and,
    /// when it is, the mass in grams.
    status: MassStatus,
    mass: Option<f64>,
}

/// `body` as a row reads it: weighed, when `weighed`, as `component.properties` weighs it (the
/// volume the bill of materials measures, a perforated sheet's holes taken out, at its material's
/// density, or without a material as the session says). A closed body that cannot be measured has
/// an unknown mass; one left out of the mass (`body.mass`) weighs nothing.
fn body_facts(s: &Session, state: &ModelState, tree: &Tree, body: &ModelBody, weighed: bool) -> BodyFacts {
    let doc = &s.doc;
    let material = has_material(doc, &body.name).then(|| doc.body_material(&body.name));
    let thickness =
        state.surface_sheets.iter().find(|sheet| sheet.body == body.name || sheet.body == body.definition_name()).map(|sheet| sheet.sheet.thickness);
    let closed = encloses_volume(&body.body);
    let mut facts = BodyFacts { name: body.name.clone(), material, thickness, closed, status: MassStatus::NotApplicable, mass: None };
    if !closed || !weighed {
        return facts;
    }
    if !doc.adds_mass(&body.name) {
        (facts.status, facts.mass) = (MassStatus::Measured, Some(0.0));
        return facts;
    }
    let weighing = weigh(doc, &body.name, s.unassigned_material_mass);
    facts.mass = weighing.density.zip(tree.volume_of(body)).map(|(density, volume)| volume * density / 1000.0).filter(|m| m.is_finite());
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
}

impl Made {
    /// The different materials, sorted, `; ` between them.
    fn material(&self) -> String {
        let names: BTreeSet<&str> = self.bodies.iter().filter_map(|b| b.material.as_deref()).collect();
        names.into_iter().collect::<Vec<_>>().join("; ")
    }

    fn material_status(&self) -> MaterialStatus {
        let with = self.bodies.iter().filter(|b| b.material.is_some()).count();
        match (with, self.bodies.len()) {
            (_, 0) => MaterialStatus::NotApplicable,
            (0, _) => MaterialStatus::NoMaterial,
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

/// A row's shop columns.
pub(super) struct Columns {
    pub make_or_buy: MakeOrBuy,
    pub process: String,
    pub material: String,
    pub material_status: MaterialStatus,
    pub thickness_mm: String,
    pub finish: String,
    /// `None` in a list that weighs nothing, or when unknown (see `mass_status`).
    pub mass_g: Option<f64>,
    pub mass_status: MassStatus,
}

/// What `assembly.bom` adds to the rows of a list.
pub(super) struct Shop {
    /// Each row's columns, by the row's address in the list they were read from.
    columns: HashMap<usize, Columns>,
    pub conflicts: Vec<BomConflict>,
    pub warnings: Vec<BomWarning>,
    /// Each top row's mass times its count, where known.
    pub known_mass_g: f64,
    pub unknown_mass_rows: Vec<u32>,
}

impl Shop {
    /// `row`'s columns: a row of the list this was read from.
    pub fn of(&self, row: &Row) -> Option<&Columns> {
        self.columns.get(&address(row))
    }

    /// The mass of everything listed: `None` when a row's mass is unknown, never a partial sum.
    pub fn total_mass_g(&self) -> Option<f64> {
        self.unknown_mass_rows.is_empty().then_some(self.known_mass_g)
    }
}

fn address(row: &Row) -> usize {
    std::ptr::from_ref(row) as usize
}

/// `buy` for a purchased row or one of library standard parts only, else `make`.
fn make_or_buy(s: &Session, bom_type: BomType, components: &[u64]) -> MakeOrBuy {
    let standard = !components.is_empty() && components.iter().all(|c| s.doc.parts.contains_key(c));
    if bom_type == BomType::Purchased || standard { MakeOrBuy::Buy } else { MakeOrBuy::Make }
}

/// Whether two texts say the same, but for case and surrounding spaces.
fn same_text(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// The first of `components`' part properties `read` gives (0: the design's).
fn part_property(s: &Session, components: &[u64], read: fn(&Metadata) -> Option<&str>) -> String {
    components
        .iter()
        .filter_map(|id| match id {
            0 => Some(&s.doc.metadata),
            id => s.doc.components.iter().find(|c| c.id == *id).map(|c| &c.metadata),
        })
        .find_map(|m| read(m).filter(|v| !v.is_empty()))
        .unwrap_or_default()
        .to_string()
}

/// Reads the rows of one list.
struct Reader<'a, 't> {
    s: &'a Session,
    state: Arc<ModelState>,
    tree: &'a Tree<'t>,
    weighed: bool,
    /// Each definition's own bodies as a row reads them, each worked out once.
    own: HashMap<u64, Vec<BodyFacts>>,
    /// Each problem once, with every row it concerns, in the order of its code (and the bodies it
    /// names so far).
    found: BTreeMap<BomWarningCode, (BomWarning, HashSet<String>)>,
    columns: HashMap<usize, Columns>,
}

impl Reader<'_, '_> {
    fn own(&mut self, id: u64) -> &[BodyFacts] {
        if !self.own.contains_key(&id) {
            let facts: Vec<BodyFacts> = self.tree.bodies_of(id).iter().map(|b| body_facts(self.s, &self.state, self.tree, b, self.weighed)).collect();
            self.own.insert(id, facts);
        }
        self.own.get(&id).map(Vec::as_slice).unwrap_or_default()
    }

    /// What `row` is made of and weighs. One of it weighs what the first of its definitions stands
    /// for (they are one part), known as the least known body of any of them.
    fn made(&mut self, row: &Row, cmd: &str) -> Result<Made> {
        let mut made = Made { mass: None, status: MassStatus::NotApplicable, bodies: Vec::new() };
        let mut seen: HashSet<String> = HashSet::new();
        for (i, id) in row.components.iter().enumerate() {
            let mut mass = 0.0;
            for (definition, n) in self.tree.stood_for(row, *id).map_err(|e| bad(cmd, e.to_string()))? {
                for b in self.own(definition) {
                    made.status = made.status.max(b.status);
                    mass += b.mass.unwrap_or_default() * n as f64;
                    if b.closed && seen.insert(b.name.clone()) {
                        made.bodies.push(b.clone());
                    }
                }
            }
            if i == 0 {
                made.mass = Some(mass);
            }
        }
        if !matches!(made.status, MassStatus::Measured | MassStatus::Assumed) {
            made.mass = None;
        }
        if made.mass.is_some_and(|m| !m.is_finite()) {
            return Err(bad(cmd, "a row's mass exceeds the supported numeric range"));
        }
        Ok(made)
    }

    /// Notes a problem of a top row (`top`: its item); a row listed under another is its top row's
    /// to settle, which stands for it, so it notes nothing.
    fn note(&mut self, code: BomWarningCode, top: Option<u32>, components: &[u64], bodies: Vec<String>) {
        let Some(top) = top else { return };
        let (w, named) = self
            .found
            .entry(code)
            .or_insert_with(|| (BomWarning { code, rows: Vec::new(), components: Vec::new(), bodies: Vec::new(), message: None }, HashSet::new()));
        if !w.rows.contains(&top) {
            w.rows.push(top);
        }
        for c in components {
            if !w.components.contains(c) {
                w.components.push(*c);
            }
        }
        for b in bodies {
            if named.insert(b.clone()) {
                w.bodies.push(b);
            }
        }
    }

    /// Reads `rows` and the rows under them (`top`: the item of the top row they are listed under;
    /// none at the top).
    fn read(&mut self, rows: &[Row], top: Option<u32>, cmd: &str) -> Result<()> {
        for row in rows {
            stopped(cmd)?;
            let top_item = top.is_none().then_some(row.item);
            let made = self.made(row, cmd)?;
            let make_or_buy = make_or_buy(self.s, row.bom_type, &row.components);
            let typed_in = row.statics.contains(&Static::Material);
            // A static material is what the row says it is made of; it has no grade and no mass.
            let (material, material_status) =
                if typed_in { (row.materials.join("; "), MaterialStatus::Generic) } else { (made.material(), made.material_status()) };
            match material_status {
                MaterialStatus::NoMaterial => {
                    self.note(BomWarningCode::MaterialNone, top_item, &row.components, made.names(|b| b.material.is_none()))
                }
                MaterialStatus::Generic => {
                    self.note(BomWarningCode::MaterialGeneric, top_item, &row.components, made.names(|b| !typed_in && b.material.is_some()))
                }
                MaterialStatus::Mixed => self.note(BomWarningCode::MaterialMixed, top_item, &row.components, made.names(|b| b.material.is_none())),
                MaterialStatus::NotApplicable => {}
            }
            // A free property's value, when it has one.
            let free = |key: &str| row.properties.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()).map(str::to_string);
            // The free property `material` names what the part should be made of: its bodies must be.
            if let Some(named) = free("material")
                && !same_text(&named, &material)
            {
                let bodies = made.names(|b| b.material.as_deref().is_none_or(|m| !same_text(m, &named)));
                self.note(BomWarningCode::MaterialPropertyMismatch, top_item, &row.components, bodies);
            }
            // The part property counts; a free property of that name fills it when it is empty.
            let mut filled = Vec::with_capacity(2);
            type Read = fn(&Metadata) -> Option<&str>;
            let keys: [(&str, Read, BomWarningCode, BomWarningCode); 2] = [
                (FINISH, Metadata::finish, BomWarningCode::FinishMissing, BomWarningCode::FinishPropertyMismatch),
                (PROCESS, Metadata::process, BomWarningCode::ProcessMissing, BomWarningCode::ProcessPropertyMismatch),
            ];
            for (key, read, missing, mismatch) in keys {
                let fixed = part_property(self.s, &row.components, read);
                let loose = free(key);
                let value = if fixed.trim().is_empty() { loose.clone().unwrap_or_default() } else { fixed.clone() };
                if make_or_buy == MakeOrBuy::Make && value.trim().is_empty() {
                    self.note(missing, top_item, &row.components, Vec::new());
                }
                if !fixed.trim().is_empty() && loose.is_some_and(|f| !same_text(&f, &fixed)) {
                    self.note(mismatch, top_item, &row.components, Vec::new());
                }
                filled.push(value);
            }
            let process = filled.pop().unwrap_or_default();
            let finish = filled.pop().unwrap_or_default();
            match made.status {
                MassStatus::Unknown => {
                    self.note(BomWarningCode::MassUnknown, top_item, &row.components, made.names(|b| b.status == MassStatus::Unknown))
                }
                MassStatus::Assumed => {
                    self.note(BomWarningCode::MassAssumed, top_item, &row.components, made.names(|b| b.status == MassStatus::Assumed))
                }
                MassStatus::Measured | MassStatus::NotApplicable => {}
            }
            self.columns.insert(
                address(row),
                Columns {
                    make_or_buy,
                    process,
                    material,
                    material_status,
                    thickness_mm: made.thickness(),
                    finish,
                    mass_g: made.mass,
                    mass_status: made.status,
                },
            );
            self.read(&row.children, Some(top.unwrap_or(row.item)), cmd)?;
        }
        Ok(())
    }
}

/// The shop columns of every row of `list` (made from `tree`), its conflicts, warnings and
/// totals; with `weighed`, each row's mass too (else no body is measured, and no mass compared).
pub(super) fn read(s: &Session, tree: &mut Tree, list: &Bom, weighed: bool, cmd: &str) -> Result<Shop> {
    let mut reader =
        Reader { s, state: s.model.state(), tree: &*tree, weighed, own: HashMap::new(), found: BTreeMap::new(), columns: HashMap::new() };
    reader.read(&list.rows, None, cmd)?;
    let (columns, found) = (reader.columns, reader.found);
    stopped(cmd)?;
    let conflicts = conflicts(tree, list, cmd)?;
    stopped(cmd)?;
    let mut warnings: Vec<BomWarning> = conflicts
        .iter()
        .map(|c| BomWarning {
            code: BomWarningCode::PartNumberConflict,
            rows: c.rows.clone(),
            components: c.components.clone(),
            bodies: Vec::new(),
            message: None,
        })
        .collect();
    warnings.extend(found.into_values().map(|(w, _)| w));
    // Each top row's mass times its count: a total only when every row's mass is known.
    let (mut known, mut unknown_mass_rows) = (0.0, Vec::new());
    for row in &list.rows {
        let Some(c) = columns.get(&address(row)) else { continue };
        if c.mass_status == MassStatus::Unknown {
            unknown_mass_rows.push(row.item);
        } else if let Some(mass) = c.mass_g {
            known += mass * row.count as f64;
        }
    }
    if !known.is_finite() {
        return Err(bad(cmd, "the total mass exceeds the supported numeric range"));
    }
    Ok(Shop { columns, conflicts, warnings, known_mass_g: known, unknown_mass_rows })
}

/// The part numbers among the rows of `list`, at any level, that name more than one thing:
/// different parts share it, or one part is a top row or a row under one of different bill of
/// materials types, or on top rows of different kits. Each with its rows, the rows under them,
/// their definitions and what differs.
fn conflicts(tree: &mut Tree, list: &Bom, cmd: &str) -> Result<Vec<BomConflict>> {
    /// A row: its top row's item, its own item when it is listed under another, and for a top row
    /// its place among them (two top rows of one part and type differ in what they hold).
    struct Line<'a> {
        top: u32,
        child: Option<String>,
        row: &'a Row,
        kit: Option<usize>,
    }
    let mut by_number: BTreeMap<&str, Vec<Line<'_>>> = BTreeMap::new();
    let mut tops: HashMap<u32, usize> = HashMap::new();
    for (item, row) in list.rows_deep() {
        let top = item.first().copied().unwrap_or(row.item);
        let place = tops.len();
        let kit = (item.len() <= 1).then(|| *tops.entry(top).or_insert(place));
        if row.part_number.is_empty() {
            continue;
        }
        let child = (item.len() > 1).then(|| item_text(&item));
        by_number.entry(row.part_number.as_str()).or_default().push(Line { top, child, row, kit });
    }
    // The numbers to compare, each with its lines, definitions, types and the definitions to
    // compare, so that the pairs are counted before any is compared.
    let mut numbers = Vec::new();
    for (number, shared) in by_number {
        // Each definition once, in the order of its lines.
        let mut listed: HashSet<u64> = HashSet::new();
        let components: Vec<u64> = shared.iter().flat_map(|l| l.row.components.iter().copied()).filter(|c| listed.insert(*c)).collect();
        let named: BTreeSet<u64> = shared.iter().map(|l| l.row.part).collect();
        let types: BTreeSet<&str> = shared.iter().map(|l| l.row.bom_type.as_str()).collect();
        let kits: BTreeSet<usize> = shared.iter().filter_map(|l| l.kit).collect();
        if named.len() < 2 && types.len() < 2 && kits.len() < 2 {
            continue;
        }
        // Each line by its first definition (a line's definitions are one part), once per part,
        // type and kit: lines alike in all three add nothing to compare. For one part on two
        // lines, only what tells them apart.
        let mut seen: BTreeSet<(u64, &str, Option<usize>)> = BTreeSet::new();
        let mut firsts: Vec<(u64, u64)> = shared
            .iter()
            .filter_map(|l| l.row.components.first().filter(|_| seen.insert((l.row.part, l.row.bom_type.as_str(), l.kit))).map(|c| (*c, l.row.part)))
            .collect();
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
        let order = ["description", "revision", "material", "finish", "process", "mass", "properties", "contents", "geometry", "bom_type"];
        let mut found: Vec<&'static str> = Vec::new();
        for (i, (a, part_a)) in firsts.iter().enumerate() {
            for (b, part_b) in firsts.iter().skip(i + 1) {
                if done % PAIRS_PER_LOOK == 0 {
                    look(done)?;
                }
                done += 1;
                for field in tree.differs(*a, *b, part_a == part_b) {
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
        let mut rows: Vec<u32> = shared.iter().map(|l| l.top).collect();
        rows.sort_unstable();
        rows.dedup();
        let mut items: HashSet<&str> = HashSet::new();
        let children: Vec<String> = shared.iter().filter_map(|l| l.child.as_deref()).filter(|c| items.insert(*c)).map(str::to_string).collect();
        out.push(BomConflict { part_number: number.to_string(), rows, children, components, differs });
    }
    look(done)?;
    // In the order of their first rows.
    out.sort_by_key(|c| c.rows.first().copied().unwrap_or_default());
    Ok(out)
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

/// The CSV's columns, the six oldest first so readers that go by position still find them; then
/// `prop:<name>` per free property, and `quantity` when a row has one.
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

/// The bill of materials as CSV, from the rows as `assembly.bom` gives them: a UTF-8 byte order
/// mark (so a spreadsheet reads the text as UTF-8), [`CSV_COLUMNS`], then a `prop:<name>` column
/// per free property by name, then `quantity` if a row has one (`2500 mm`; a count of pieces as a
/// number); every field quoted, a data field that starts like a formula after a `'` ([`cell`]),
/// lines ending in LF. Each row is followed by the rows listed under it; the parts a folded row
/// keeps (`kits`: `children` in the rows) say what they are and how many, and leave what their
/// row answers for (process, material, thickness, finish, mass) empty. `conflict` names, for a
/// line whose part number other parts use too, the other lines with that number (`; ` between
/// them).
pub(super) fn csv(rows: &[Value], conflicts: &[BomConflict]) -> String {
    /// What a kit's part leaves to its row.
    const ROWS_OWN: [&str; 9] =
        ["process", "material", "grade_source", "material_status", "thickness_mm", "finish", "mass_g", "mass_status", "files"];
    let mut lines: Vec<&Value> = Vec::new();
    let mut kit_parts: HashSet<usize> = HashSet::new();
    let mut stack: Vec<(&Value, bool)> = rows.iter().rev().map(|r| (r, false)).collect();
    while let Some((row, in_kit)) = stack.pop() {
        if in_kit {
            kit_parts.insert(lines.len());
        }
        lines.push(row);
        stack.extend(row["children"].as_array().into_iter().flatten().rev().map(|r| (r, true)));
    }
    let properties: BTreeSet<&str> = lines.iter().filter_map(|r| r["properties"].as_object()).flat_map(|p| p.keys()).map(String::as_str).collect();
    let quantities = lines.iter().any(|r| r.get("quantity").is_some());
    let mut out = String::from('\u{feff}');
    let mut header: Vec<String> = CSV_COLUMNS.into_iter().map(quote).chain(properties.iter().map(|p| quote(&format!("prop:{p}")))).collect();
    if quantities {
        header.push(quote("quantity"));
    }
    out.push_str(&header.join(","));
    out.push('\n');
    // Each line of a conflict, by its item as text (`2`, `2.1`): every line with the number is one.
    let mut others: BTreeMap<String, String> = BTreeMap::new();
    for c in conflicts {
        let items: Vec<String> = lines.iter().filter(|l| l["part_number"] == c.part_number.as_str()).map(|l| field_text(&l["item"])).collect();
        for item in &items {
            let rest: Vec<&str> = items.iter().filter(|i| *i != item).map(String::as_str).collect();
            others.insert(item.clone(), rest.join("; "));
        }
    }
    for (i, r) in lines.into_iter().enumerate() {
        let in_kit = kit_parts.contains(&i);
        let mut fields: Vec<String> = Vec::with_capacity(header.len());
        for c in CSV_COLUMNS {
            fields.push(match c {
                "conflict" => cell(others.get(&field_text(&r["item"])).map_or("", String::as_str)),
                c if in_kit && ROWS_OWN.contains(&c) => cell(""),
                c => cell(&field_text(&r[c])),
            });
        }
        fields.extend(properties.iter().map(|p| cell(&field_text(&r["properties"][*p]))));
        if quantities {
            let quantity = match (&r["quantity"], r["quantity_unit"].as_str()) {
                (Value::Null, _) => String::new(),
                (n, Some("mm")) => format!("{} mm", field_text(n)),
                (n, _) => field_text(n),
            };
            fields.push(cell(&quantity));
        }
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}
