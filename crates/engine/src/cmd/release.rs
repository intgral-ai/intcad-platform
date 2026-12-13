//! `file.export_release`: the release package, a folder a shop quotes every made part from
//! without opening the design. It holds one STEP file per made part with the part in its own
//! frame, wherever it is placed; one flat pattern DXF per sheet metal body of a made part, as
//! `sheet.export_dxf` writes it; the bill of materials as `bom.csv` and `bom.json`, each row's
//! files in its `files`; and `manifest.json`: each file's SHA-256, size and row, the SHA-256 of
//! the design file as saved (read back from it), every warning of the bill of materials, and
//! whether the package is ready to send and why not. A bought part has no files. A package that
//! is not ready is written all the same, less the files that can't be: a part with a mesh body or
//! an open surface has no STEP file, and a sheet metal body no flat pattern when another feature
//! changed it or when it comes from another design, linked here or once linked here.
//!
//! The folder changes all at once or not at all: every file is made first, then written into a
//! new folder beside it, which takes its place in one rename ([`vfs::replace_folder`]). Refused,
//! stopped by a window that watches it, or failing part way, the package leaves the folder as it
//! was. Only a package replaces a package: a folder that holds anything but an earlier package
//! (its `manifest.json` and the files that lists) is refused, naming what.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Value, json};
use solidcraft_doc::{BomType, DesignLink, Mat, ModelState, is_identity, mat_mul};
use solidcraft_io::vfs::{self, FolderEntry};
use solidcraft_kernel::ExportBody;

use super::{BodyScope, Index, Options, Parts, build, definition, encloses_volume, file_text, options, reach, stopped};
use crate::cmd::sheet::{DxfOptions, flat_dxf};
use crate::params::bad;
use crate::schema::bom::{
    BomConflict, BomRow, MakeOrBuy, MaterialStatus, Release, ReleaseDesign, ReleaseFile, ReleaseReason, ReleaseReasonCode, ReleaseSkipped,
};
use crate::schema::mass_properties::MassStatus;
use crate::{EngineError, Result, Session};

const CMD: &str = "file.export_release";
/// The manifest's name; it lists every other file of the package.
const MANIFEST: &str = "manifest.json";
/// What a package's manifest says it is: a folder's `manifest.json` that does not is not one.
const FORMAT: &str = "release_package";
/// The longest stem a file is named with, in bytes: with `_item<n>`, a flat pattern's number and
/// the extension, a name stays well within the 255 bytes every common file system takes.
pub(super) const MAX_STEM: usize = 150;
/// The most of it a flat pattern's body gets.
const MAX_BODY: usize = 60;
/// The longest path taken, in bytes.
const MAX_PATH_BYTES: usize = 4096;
/// The largest earlier manifest read.
const MAX_MANIFEST_BYTES: usize = 64 << 20;

/// One file of the package: its name, its bytes and its row (`None`: the lists and the manifest).
struct PackageFile {
    name: String,
    bytes: Vec<u8>,
    row: Option<usize>,
}

/// A made row's part before its files are named: the closed bodies it is made of, each by its
/// index in the model with where it sits in the part's own frame, its mesh bodies by name (the
/// open ones too), its other bodies that are not closed by name, and its flat patterns.
struct Plan {
    item: usize,
    /// Its files' stem before any `_item<n>`.
    base: String,
    bodies: Vec<(usize, Mat)>,
    meshes: Vec<String>,
    surfaces: Vec<String>,
    flats: Vec<Flat>,
}

/// The flat pattern of one of a part's sheet metal bodies.
struct Flat {
    body: String,
    from: FlatFrom,
}

#[derive(PartialEq)]
enum FlatFrom {
    /// The model's sheet at this index.
    Sheet(usize),
    /// In none: the body, or the one it is a copy of, is linked from the design at this path.
    Linked(String),
}

/// A part's file names: its STEP file's and its flat patterns', in their order.
struct Named {
    step: String,
    dxfs: Vec<String>,
}

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    // A misspelt key would change what goes to the shop unseen, so an unknown key is refused at
    // every check level, the default too, as `component.create` does.
    if let Some(issue) = crate::schema::issues(CMD, p).first() {
        return Err(bad(CMD, issue.message.clone()));
    }
    let path = folder(p)?;
    stopped(CMD)?;
    vet(path)?;
    let s = &*s;
    let ix = Index::new(s);
    // The rows `assembly.bom` gives without options: every part at any depth, by part number.
    let o = options(&Value::Null, CMD)?;
    let (mut out, mut parts) = build(s, &ix, 0, o, CMD)?;
    let state = parts.state.clone();
    let linked = s.doc.linked_sheet_bodies(&s.model);
    let mut plans = Vec::new();
    for row in &out.rows {
        if let Some(plan) = plan(s, &ix, o, &mut parts, &state, &linked, row)? {
            plans.push(plan);
        }
    }
    let names = name_files(&plans)?;
    let mut files: Vec<PackageFile> = Vec::new();
    let mut skipped: Vec<ReleaseSkipped> = Vec::new();
    // A window watching the package sees how far making the files is, and can stop it.
    let watch = solidcraft_kernel::watch::current();
    for (i, (plan, named)) in plans.iter().zip(&names).enumerate() {
        stopped(CMD)?;
        make(s, &state, plan, named, &mut files, &mut skipped)?;
        if let Some(w) = &watch {
            w.progress("release_files", i + 1, plans.len());
        }
    }
    skipped.extend(unlisted(s, &ix, &state, &out.rows, &files));
    stopped(CMD)?;
    let mut by_row: HashMap<usize, Vec<String>> = HashMap::new();
    for f in &files {
        if let Some(item) = f.row {
            by_row.entry(item).or_default().push(f.name.clone());
        }
    }
    for row in &mut out.rows {
        row.files = by_row.remove(&row.item).unwrap_or_default();
    }
    for (name, format) in [("bom.csv", "csv"), ("bom.json", "json")] {
        files.push(PackageFile { name: name.to_string(), bytes: file_text(&out, format, CMD)?.into_bytes(), row: None });
    }
    let (design, design_reasons) = design(s);
    let not_ready = reasons(&out.rows, &out.conflicts, &skipped, incomplete(s).into_iter().chain(design_reasons));
    let ready = not_ready.is_empty();
    let listed: Vec<ReleaseFile> = files
        .iter()
        .map(|f| ReleaseFile { name: f.name.clone(), sha256: DesignLink::file_digest(&f.bytes), bytes: f.bytes.len() as u64, row: f.row })
        .collect();
    let manifest = json!({"format": FORMAT, "version": 1, "ready": ready, "not_ready": not_ready, "design": design, "files": listed,
        "not_written": skipped, "warnings": out.warnings});
    let manifest = serde_json::to_string_pretty(&manifest).map_err(|e| bad(CMD, e.to_string()))?;
    files.push(PackageFile { name: MANIFEST.to_string(), bytes: manifest.into_bytes(), row: None });
    let written: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
    let files: Vec<(String, Vec<u8>)> = files.into_iter().map(|f| (f.name, f.bytes)).collect();
    let replaced = write(path, &files)?;
    let reply = Release {
        path: path.to_string(),
        ready,
        not_ready,
        files: written,
        not_written: skipped,
        design,
        replaced: replaced.names,
        left_behind: replaced.left_behind,
        warnings: out.warnings,
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// The folder `path` names: refused when missing, blank, longer than [`MAX_PATH_BYTES`] or
/// holding a NUL.
fn folder(p: &Value) -> Result<&str> {
    let path = match p.get("path") {
        None | Some(Value::Null) => return Err(bad(CMD, "`path` is required: the folder to write the release package in")),
        Some(Value::String(path)) => path.as_str(),
        Some(_) => return Err(bad(CMD, "`path` must be a folder's path")),
    };
    if path.trim().is_empty() {
        return Err(bad(CMD, "`path` is empty: give the folder to write the release package in"));
    }
    if path.len() > MAX_PATH_BYTES {
        return Err(bad(CMD, format!("`path` is longer than {MAX_PATH_BYTES} bytes")));
    }
    if path.contains('\0') {
        return Err(bad(CMD, "`path` holds a NUL character"));
    }
    Ok(path)
}

/// Refuse, before any work, a folder the package can't be written in: a path that ends in no name
/// (`.`, a drive), one that is a file or whose folder is missing, a folder that holds anything but
/// an earlier package, and one whose own folder can't be reached (an agent's only folder), as a
/// package replaces its folder whole.
fn vet(path: &str) -> Result<()> {
    if Path::new(path).file_name().is_none() {
        return Err(bad(CMD, format!("{path}: a package replaces its folder whole; give the folder by its name")));
    }
    let entries = vfs::list_folder(path).map_err(|e| bad(CMD, format!("{path}: {e}")))?;
    if let Some(entries) = &entries {
        earlier_package(path, entries).map_err(|why| bad(CMD, format!("{path}: {why}")))?;
    }
    let above = Path::new(path).parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p });
    if above.is_some_and(|above| vfs::is_folder(&above.to_string_lossy())) {
        return Ok(());
    }
    let why = if entries.is_some() {
        "the folder it is in can't be reached, and a package replaces its folder whole; give a folder inside it"
    } else {
        "its folder does not exist; create the folder first"
    };
    Err(bad(CMD, format!("{path}: {why}")))
}

/// Whether a folder's `entries` are an earlier package and nothing else: its `manifest.json` and
/// the files that lists, each a file. `Err` names the first entry that is not, a hidden one (an
/// open design's lock file) only when nothing else is there.
fn earlier_package(folder: &str, entries: &[FolderEntry]) -> std::result::Result<(), String> {
    let listed = if entries.iter().any(|e| e.name == MANIFEST) {
        earlier_files(folder)
            .ok_or_else(|| format!("its `{MANIFEST}` is not a release package's manifest; choose an empty or a new folder, or move it out"))?
    } else {
        BTreeSet::new()
    };
    let others: Vec<&FolderEntry> = entries.iter().filter(|e| !e.regular || !(e.name == MANIFEST || listed.contains(&e.name))).collect();
    match others.iter().find(|e| !e.name.starts_with('.')).or_else(|| others.first()) {
        Some(e) => Err(format!("it holds `{}`, which no release package wrote; choose an empty or a new folder, or move it out", e.name)),
        None => Ok(()),
    }
}

/// The files an earlier package's manifest in `folder` lists; `None` when it is not one.
fn earlier_files(folder: &str) -> Option<BTreeSet<String>> {
    let bytes = vfs::read(&inside(folder, MANIFEST), MAX_MANIFEST_BYTES).ok()?;
    let manifest: Value = serde_json::from_slice(&bytes).ok()?;
    if manifest.get("format")?.as_str()? != FORMAT {
        return None;
    }
    manifest.get("files")?.as_array()?.iter().map(|f| f.get("name")?.as_str().map(str::to_string)).collect()
}

fn inside(folder: &str, name: &str) -> String {
    Path::new(folder).join(name).to_string_lossy().into_owned()
}

/// What a made row's part is made of: the closed bodies its first component stands for (the
/// bodies `assembly.bom` weighs the row by), each with where it sits in that component's own
/// frame, its own offset into the component taken in; and the sheet metal bodies among them,
/// the `linked` ones too. `None` for a bought row and for one with no body to make.
fn plan(
    s: &Session,
    ix: &Index,
    o: Options,
    parts: &mut Parts<'_>,
    state: &ModelState,
    linked: &HashMap<String, &str>,
    row: &BomRow,
) -> Result<Option<Plan>> {
    let Some(&id) = row.components.first().filter(|_| row.make_or_buy == MakeOrBuy::Make) else { return Ok(None) };
    let (whole, apart) = reach(ix, o, id);
    let contents = parts.contents(id).ok_or_else(|| bad(CMD, "a part is placed deeper or more often than a bill of materials follows"))?;
    let (mut bodies, mut meshes, mut surfaces, mut flats) = (Vec::new(), Vec::new(), Vec::new(), Vec::<Flat>::new());
    for (i, at, scope) in &contents.bodies {
        let counted = match scope {
            BodyScope::Own => true,
            BodyScope::Nested => whole,
            BodyScope::Purchased => whole && !apart,
        };
        let Some(b) = state.bodies.get(*i).filter(|_| counted) else { continue };
        let closed = encloses_volume(&b.body);
        if b.body.is_mesh() {
            meshes.push(b.name.clone());
        } else if !closed {
            surfaces.push(b.name.clone());
        }
        if !closed {
            continue;
        }
        bodies.push((*i, s.doc.model_body_offset(b).map_or(*at, |offset| mat_mul(at, offset))));
        let body = b.definition_name();
        let from = match state.sheets.iter().position(|sheet| sheet.body == body) {
            Some(k) => Some(FlatFrom::Sheet(k)),
            None => linked.get(body).map(|design| FlatFrom::Linked((*design).to_string())),
        };
        if let Some(from) = from.filter(|from| !flats.iter().any(|f| f.body == body && f.from == *from)) {
            flats.push(Flat { body: body.to_string(), from });
        }
    }
    if bodies.is_empty() && meshes.is_empty() && surfaces.is_empty() {
        return Ok(None);
    }
    Ok(Some(Plan { item: row.item, base: base(row), bodies, meshes, surfaces, flats }))
}

/// A part's files' stem: its part number, else its definition's name, then `_` and its revision
/// when it has one, each made safe ([`clean`], [`tidy`]).
fn base(row: &BomRow) -> String {
    stem(&row.part_number, &row.definition, &row.revision)
}

/// [`base`] from the part's own words.
fn stem(part_number: &str, definition: &str, revision: &str) -> String {
    let base =
        [part_number, definition].into_iter().map(|text| tidy(clean(text))).find(|stem| !stem.is_empty()).unwrap_or_else(|| "part".to_string());
    let revision = tidy(clean(revision));
    if revision.is_empty() { base } else { tidy(format!("{base}_{revision}")) }
}

/// `text`, trimmed, with what a file name may not hold on some system made `_`: `/ \ : * ? " <
/// > |`, `;`, `~` (`PN~1` reads as a Windows short name), white space and control characters.
pub(super) fn clean(text: &str) -> String {
    text.trim()
        .chars()
        .map(|c| {
            if c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | ';' | '~') { '_' } else { c }
        })
        .collect()
}

/// A stem every file system takes: cut to [`MAX_STEM`] bytes at a character, without a trailing
/// dot (Windows drops it) or a leading one (a hidden file).
pub(super) fn tidy(stem: String) -> String {
    tidy_to(stem, MAX_STEM)
}

/// [`tidy`], cut to `max` bytes.
fn tidy_to(mut stem: String, max: usize) -> String {
    if stem.len() > max {
        let mut end = max;
        while !stem.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        stem.truncate(end);
    }
    let kept = stem.trim_end_matches('.').len();
    stem.truncate(kept);
    if stem.starts_with('.') {
        stem.replace_range(..1, "_");
    }
    stem
}

/// `stem.extension`, with a `_` after the part before its first dot when Windows keeps that for a
/// device (`CON.step` becomes `CON_.step`, `nul.v2.step` `nul_.v2.step`).
pub(super) fn file_name(stem: &str, extension: &str) -> String {
    let mut name = format!("{stem}.{extension}");
    if vfs::device_name(&name) {
        name.insert(name.find('.').unwrap_or(name.len()), '_');
    }
    name
}

/// Each planned part's file names, no two alike in any case (Windows and macOS do not tell them
/// apart): `<base>.step` and `<base>_<body>.dxf`, where two flat patterns of one part that would
/// have one name each get their number `_<n>`, and every part with a name another part has gets
/// `_item<item>` after its base, which a long name never loses.
fn name_files(plans: &[Plan]) -> Result<Vec<Named>> {
    let mut items = vec![String::new(); plans.len()];
    // Each round gives the parts that still share a name their item; one is enough unless a part
    // number itself ends in `_item<n>`.
    for _ in 0..4 {
        let named: Vec<Named> = plans.iter().zip(&items).map(|(plan, item)| names_of(plan, item)).collect();
        let mut owners: HashMap<String, BTreeSet<usize>> = HashMap::new();
        for (k, n) in named.iter().enumerate() {
            for name in std::iter::once(&n.step).chain(&n.dxfs) {
                owners.entry(name.to_lowercase()).or_default().insert(k);
            }
        }
        let shared: BTreeSet<usize> = owners.into_values().filter(|o| o.len() > 1).flatten().collect();
        if shared.is_empty() {
            return Ok(named);
        }
        for k in shared {
            if let (Some(item), Some(plan)) = (items.get_mut(k), plans.get(k)) {
                item.push_str(&format!("_item{}", plan.item));
            }
        }
    }
    Err(bad(CMD, "two parts' files would have one name; give them part numbers that differ"))
}

/// One part's file names from its base and its `item` (`_item<n>`, or nothing), its flat
/// patterns' names never two alike in any case. A long base is cut to leave room for the body.
fn names_of(plan: &Plan, item: &str) -> Named {
    let stem = |body: &str| {
        let body = tidy_to(clean(body), MAX_BODY);
        format!("{}{item}_{body}", tidy_to(plan.base.clone(), MAX_STEM - 1 - body.len()))
    };
    let stems: Vec<String> = plan.flats.iter().map(|f| stem(&f.body)).collect();
    let mut alike: HashMap<String, usize> = HashMap::new();
    for stem in &stems {
        *alike.entry(stem.to_lowercase()).or_default() += 1;
    }
    let step = file_name(&format!("{}{item}", plan.base), "step");
    let mut taken: HashSet<String> = HashSet::from([step.to_lowercase()]);
    let mut numbered: HashMap<String, usize> = HashMap::new();
    let mut dxfs = Vec::with_capacity(stems.len());
    for stem in stems {
        let key = stem.to_lowercase();
        let mut name = if alike.get(&key).is_some_and(|n| *n > 1) {
            let n = numbered.entry(key).or_default();
            *n += 1;
            file_name(&format!("{stem}_{n}"), "dxf")
        } else {
            file_name(&stem, "dxf")
        };
        // A body named like another's number (`Tab_1` beside `Tab` and `tab`) is numbered again.
        let mut again = 1usize;
        while taken.contains(&name.to_lowercase()) {
            again += 1;
            name = file_name(&format!("{stem}_{again}"), "dxf");
        }
        taken.insert(name.to_lowercase());
        dxfs.push(name);
    }
    Named { step, dxfs }
}

/// Why a part with mesh bodies (`meshes`) or open surfaces has no STEP file `file`; `None` when it
/// has neither. A surface left from drawing or thickening the part is one too.
fn no_step(file: &str, row: Option<usize>, meshes: &[String], surfaces: &[String]) -> Option<ReleaseSkipped> {
    let (code, body, reason) = match (meshes.first(), surfaces.first()) {
        (None, None) => return None,
        (Some(first), _) => {
            (ReleaseReasonCode::StepNotWritten, first, format!("a STEP file holds solid bodies only; mesh bodies of the part: {}", meshes.len()))
        }
        (None, Some(first)) => (
            ReleaseReasonCode::BodyNotClosed,
            first,
            format!("a part is made from closed bodies; open surfaces in it: {} (remove one that only helped to draw it)", surfaces.len()),
        ),
    };
    Some(ReleaseSkipped { code, file: file.to_string(), row, body: body.clone(), feature: None, design: None, reason })
}

/// The open bodies that would be made but that no row lists: the bill of materials gives the
/// design itself, a subassembly or a phantom a row for closed bodies only. Each such part is one
/// without a STEP file, whose reason names it as no row does, under a name none of `files` has.
/// What a part with a row holds is read with the row ([`plan`]), and nothing in a bought or
/// reference part is made.
fn unlisted(s: &Session, ix: &Index, state: &ModelState, rows: &[BomRow], files: &[PackageFile]) -> Vec<ReleaseSkipped> {
    let listed: BTreeSet<u64> = rows.iter().flat_map(|r| r.components.iter().copied()).collect();
    // Each definition reached, with whether a row holds its own bodies: a phantom's are those of
    // the part it is placed in.
    let mut reached: BTreeSet<(u64, bool)> = BTreeSet::new();
    let mut stack = vec![(0, listed.contains(&0))];
    while let Some((id, held)) = stack.pop() {
        if !reached.insert((id, held)) {
            continue;
        }
        for child in ix.children.get(&id).into_iter().flatten() {
            match ix.bom_type(*child) {
                BomType::Phantom => stack.push((*child, held)),
                BomType::Normal => stack.push((*child, listed.contains(child) || s.doc.parts.contains_key(child))),
                // An inseparable part has a row, for all it holds that is made.
                BomType::Purchased | BomType::Reference | BomType::Inseparable => {}
            }
        }
    }
    let mut open: BTreeMap<u64, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for (b, owner) in state.bodies.iter().zip(s.doc.model_body_components(state)) {
        if reached.contains(&(owner, false)) && !encloses_volume(&b.body) {
            let (meshes, surfaces) = open.entry(owner).or_default();
            if b.body.is_mesh() { meshes.push(b.name.clone()) } else { surfaces.push(b.name.clone()) }
        }
    }
    open.iter()
        .filter_map(|(id, (meshes, surfaces))| {
            let (name, metadata, _) = definition(s, *id)?;
            let stem = stem(metadata.part_number().unwrap_or_default(), name, metadata.revision().unwrap_or_default());
            let mut file = file_name(&stem, "step");
            let mut again = 1usize;
            while files.iter().any(|f| f.name.to_lowercase() == file.to_lowercase()) {
                again += 1;
                file = file_name(&format!("{stem}_{again}"), "step");
            }
            let why = no_step(&file, None, meshes, surfaces)?;
            Some(ReleaseSkipped { reason: format!("`{name}`: {}", why.reason), ..why })
        })
        .collect()
}

/// A planned part's files: its STEP file, and the DXF of each sheet metal body whose flat
/// pattern is here and still describes it. What can't be written goes to `skipped` with why: the
/// STEP file of a part with a mesh body or a surface (without that body it would be another
/// part), the flat pattern of a body another feature changed, and that of a body
/// that comes from another design, linked here or once linked here.
fn make(s: &Session, state: &ModelState, plan: &Plan, named: &Named, files: &mut Vec<PackageFile>, skipped: &mut Vec<ReleaseSkipped>) -> Result<()> {
    match no_step(&named.step, Some(plan.item), &plan.meshes, &plan.surfaces) {
        None => files.push(step_file(s, state, plan, named)?),
        Some(why) => skipped.push(why),
    }
    for (flat, name) in plan.flats.iter().zip(&named.dxfs) {
        let skip = |feature: Option<String>, design: Option<String>, reason: String| ReleaseSkipped {
            code: ReleaseReasonCode::FlatPatternNotWritten,
            file: name.clone(),
            row: Some(plan.item),
            body: flat.body.clone(),
            feature,
            design,
            reason,
        };
        match &flat.from {
            FlatFrom::Linked(path) => {
                let design = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
                let reason = format!("the body comes from the design {design}; its flat pattern is not in this package");
                skipped.push(skip(None, Some(design), reason));
            }
            FlatFrom::Sheet(k) => {
                let Some(sheet) = state.sheets.get(*k) else { continue };
                let dxf = match sheet.flat_matches_body() {
                    Ok(()) => flat_dxf(sheet, &DxfOptions::default()).map_err(|e| e.to_string()),
                    Err(e) => Err(e.to_string()),
                };
                match dxf {
                    Ok(text) => files.push(PackageFile { name: name.clone(), bytes: text.into_bytes(), row: Some(plan.item) }),
                    Err(reason) => skipped.push(skip(sheet.altered_by.clone(), None, reason)),
                }
            }
        }
    }
    Ok(())
}

/// A planned part's STEP file: its bodies in its own frame.
fn step_file(s: &Session, state: &ModelState, plan: &Plan, named: &Named) -> Result<PackageFile> {
    let mut placed = Vec::with_capacity(plan.bodies.len());
    for (i, at) in &plan.bodies {
        let Some(b) = state.bodies.get(*i) else { continue };
        let moved = if is_identity(at) {
            None
        } else {
            Some(solidcraft_kernel::transform_matrix(&b.body, *at).map_err(|e| EngineError::Other(format!("{}: {e}", b.name)))?)
        };
        placed.push((b, moved));
    }
    let bodies: Vec<ExportBody> =
        placed.iter().map(|(b, moved)| ExportBody { name: b.name.clone(), body: moved.as_ref().unwrap_or(&b.body), color: b.body.color() }).collect();
    let stem = named.step.strip_suffix(".step").unwrap_or(&named.step);
    let step = solidcraft_io::step_part(&bodies, stem, &s.doc.metadata).map_err(|e| EngineError::Other(format!("{}: {e}", named.step)))?;
    Ok(PackageFile { name: named.step.clone(), bytes: step, row: Some(plan.item) })
}

/// What of the design's timeline keeps the package from being ready: features that fail, and
/// features after the marker, which the model is made without. Either way the parts may lack
/// what those features make, however the design was saved.
fn incomplete(s: &Session) -> Vec<ReleaseReason> {
    let reason = |code, details| ReleaseReason { code, rows: Vec::new(), bodies: Vec::new(), details };
    let mut found = Vec::new();
    let failed: Vec<String> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect();
    if !failed.is_empty() {
        found.push(reason(ReleaseReasonCode::FeatureFailed, failed));
    }
    if let Some(next) = s.doc.marker.and_then(|marker| s.doc.features.get(marker)) {
        found.push(reason(ReleaseReasonCode::TimelineRolledBack, vec![next.name.clone()]));
    }
    found
}

/// The design file the package comes from, by its name, with its SHA-256 as saved (read back
/// from the file); and what of it keeps the package from being ready: never saved, changes not
/// saved, a file that can't be read back, or one written again since this design was read from it
/// or saved to it (by another program, or by the window while a copy of it was packaged).
fn design(s: &Session) -> (ReleaseDesign, Vec<ReleaseReason>) {
    let reason = |code| ReleaseReason { code, rows: Vec::new(), bodies: Vec::new(), details: Vec::new() };
    let Some(path) = s.path.as_deref() else {
        return (ReleaseDesign { file: None, sha256: None }, vec![reason(ReleaseReasonCode::NeverSaved)]);
    };
    let file = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned());
    let mut codes = Vec::new();
    if s.is_dirty() {
        codes.push(reason(ReleaseReasonCode::UnsavedChanges));
    }
    let sha256 = match vfs::read(path, solidcraft_io::limits::max_design_bytes()) {
        Ok(bytes) => Some(DesignLink::file_digest(&bytes)),
        Err(_) => {
            codes.push(reason(ReleaseReasonCode::DesignFileUnreadable));
            None
        }
    };
    // Asked after the file is read, so a change before that is never missed.
    if sha256.is_some() && s.disk_changed() {
        codes.push(reason(ReleaseReasonCode::DesignFileChanged));
    }
    (ReleaseDesign { file, sha256 }, codes)
}

/// Why the package is not ready, each reason once with its rows, in the order of its code: a
/// part number on different parts; a made part whose material is not every body's grade (a part
/// without bodies does not count), a STEP file or a flat pattern not written (for a mesh body, an
/// open surface, a changed or linked sheet metal body), a made part without a finish or a process
/// (nor does one without bodies count here); and the design's own (`design`).
fn reasons(
    rows: &[BomRow],
    conflicts: &[BomConflict],
    skipped: &[ReleaseSkipped],
    design: impl Iterator<Item = ReleaseReason>,
) -> Vec<ReleaseReason> {
    let made = || rows.iter().filter(|r| r.make_or_buy == MakeOrBuy::Make);
    let reason = |code, rows: BTreeSet<usize>, bodies: Vec<String>, details: Vec<String>| ReleaseReason {
        code,
        rows: rows.into_iter().collect(),
        bodies,
        details,
    };
    let mut found = Vec::new();
    let conflicted: BTreeSet<usize> = conflicts.iter().flat_map(|c| c.rows.iter().copied()).collect();
    if !conflicted.is_empty() {
        let numbers = conflicts.iter().map(|c| c.part_number.clone()).collect();
        found.push(reason(ReleaseReasonCode::PartNumberConflict, conflicted, Vec::new(), numbers));
    }
    let ungraded: BTreeSet<usize> =
        made().filter(|r| !matches!(r.material_status, MaterialStatus::Grade | MaterialStatus::NotApplicable)).map(|r| r.item).collect();
    if !ungraded.is_empty() {
        found.push(reason(ReleaseReasonCode::MaterialNotGraded, ungraded, Vec::new(), Vec::new()));
    }
    for code in [ReleaseReasonCode::StepNotWritten, ReleaseReasonCode::BodyNotClosed, ReleaseReasonCode::FlatPatternNotWritten] {
        let missing: Vec<&ReleaseSkipped> = skipped.iter().filter(|k| k.code == code).collect();
        if !missing.is_empty() {
            let rows = missing.iter().filter_map(|k| k.row).collect();
            let bodies = missing.iter().map(|k| k.body.clone()).collect();
            let details = missing.iter().map(|k| k.reason.clone()).collect();
            found.push(reason(code, rows, bodies, details));
        }
    }
    // A line without any body is only listed: nothing is made for it.
    let has_body = |r: &&BomRow| r.mass_status != MassStatus::NotApplicable || skipped.iter().any(|k| k.row == Some(r.item));
    let unfinished: BTreeSet<usize> = made().filter(has_body).filter(|r| r.finish.trim().is_empty()).map(|r| r.item).collect();
    let unprocessed: BTreeSet<usize> = made().filter(has_body).filter(|r| r.process.trim().is_empty()).map(|r| r.item).collect();
    for (code, missing) in [(ReleaseReasonCode::FinishMissing, unfinished), (ReleaseReasonCode::ProcessMissing, unprocessed)] {
        if !missing.is_empty() {
            found.push(reason(code, missing, Vec::new(), Vec::new()));
        }
    }
    found.extend(design);
    found
}

/// Write the package into `path` all at once ([`vfs::replace_folder`]), telling a window that
/// watches it how far that is and stopping when it is cancelled. What it replaced.
fn write(path: &str, files: &[(String, Vec<u8>)]) -> Result<vfs::Replaced> {
    let watch = solidcraft_kernel::watch::current();
    let mut step = |done: usize, total: usize| match &watch {
        Some(w) => {
            w.progress("release_write", done, total);
            !w.cancelled()
        }
        None => true,
    };
    vfs::replace_folder(path, files, &|entries| earlier_package(path, entries), &mut step).map_err(|e| match e.kind() {
        ErrorKind::Interrupted => bad(CMD, "cancelled"),
        ErrorKind::AlreadyExists | ErrorKind::InvalidInput | ErrorKind::NotFound | ErrorKind::PermissionDenied => bad(CMD, format!("{path}: {e}")),
        _ => EngineError::Other(format!("{path}: {e}")),
    })
}
