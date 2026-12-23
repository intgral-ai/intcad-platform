//! Intcad's built-in templates, beside upstream's ([`super::template`]): a title block to
//! GB/T 10609.1-2008, and blocks that say how thick a sheet metal part's sheet is.
//!
//! - `gb-<size>-part` and `gb-<size>-assembly`: one sheet with the title block that appendix A of
//!   GB/T 10609.1-2008 draws ([`gb_block`]), in simplified Chinese. A4 stands upright, so the
//!   180 mm block spans the sheet; A1 and A0 have the 20 mm margins GB/T 14689 gives a sheet
//!   without a binding edge, the smaller sizes its 10 mm.
//! - `gb-<size>-sheet-metal` and `iso-<size>-sheet-metal`: a part's template whose block also
//!   shows the thickness of the part's sheet: after the material in the GB block's material mark,
//!   and in a cell of its own between Material and Finish in upstream's block
//!   ([`iso_sheet_metal_block`]). A part that isn't sheet metal has no thickness to show, so these
//!   are templates of their own.
//!
//! Every one starts in first angle, the projection ISO and GB drawings use. Like upstream's, they
//! are made in code when asked for, never stored, the same bytes each time. Upstream's list
//! ([`super::template::BUILT_INS`]) and its names stay as they are: a name is looked up here when
//! it is none of upstream's.

use std::collections::BTreeSet;
use std::sync::Arc;

use cad_values::Vec2;
use solidcraft_geom::cell::{Content, Fit, Format, HAlign, Part, Projection, Source};
use solidcraft_geom::drawing_sheet::{self, DrawingBorderProfile, Margins, Orientation, PaperSize};
use solidcraft_geom::title_block::{self, Cell, CellKind, Label, TextCell, TitleBlock};

use super::Drawing;
use super::template::{PART_NOTE, PART_TYPE, check};
use crate::Result;
use crate::ids::IdSource;

/// Intcad's built-in templates, by name, in the order `drawing.template.list` gives them after
/// upstream's.
pub const BUILT_INS: &[&str] = &[
    "iso-a4-sheet-metal",
    "iso-a3-sheet-metal",
    "iso-a2-sheet-metal",
    "iso-a1-sheet-metal",
    "iso-a0-sheet-metal",
    "gb-a4-part",
    "gb-a4-assembly",
    "gb-a4-sheet-metal",
    "gb-a3-part",
    "gb-a3-assembly",
    "gb-a3-sheet-metal",
    "gb-a2-part",
    "gb-a2-assembly",
    "gb-a2-sheet-metal",
    "gb-a1-part",
    "gb-a1-assembly",
    "gb-a1-sheet-metal",
    "gb-a0-part",
    "gb-a0-assembly",
    "gb-a0-sheet-metal",
];
/// Where these built-ins' ids come from, so one built-in is always the same bytes.
const BUILT_IN_SEED: u64 = 1597;
/// The sizes the built-ins come in, as their names and titles write them: upstream's.
const SIZES: [(PaperSize, &str); 5] =
    [(PaperSize::A4, "A4"), (PaperSize::A3, "A3"), (PaperSize::A2, "A2"), (PaperSize::A1, "A1"), (PaperSize::A0, "A0")];

/// The GB block's width and height (GB/T 10609.1-2008, figures 2 and A.1).
const GB_SIZE_MM: [f64; 2] = [180.0, 56.0];
/// The cap height the GB block's headings and small entries are set at. A Chinese character is
/// then about 2.5 mm high, and the five of 更改文件号 fit their 16 mm column in a font whose
/// characters are as wide as they are high. A title block's entry is never set smaller than its
/// cell asks, and never below 2.5 mm otherwise, so a larger size would clip these headings.
const GB_SMALL_CAP_MM: f64 = 1.8;
/// The cap height of the GB block's material mark, names and number.
const GB_LARGE_CAP_MM: f64 = 3.5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Standard {
    Iso,
    Gb,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Part,
    Assembly,
    SheetMetal,
}

/// The built-in `name`'s standard, paper size, the size as a title writes it, and kind; none for
/// another name, upstream's `iso-<size>-part` and `iso-<size>-assembly` among them.
fn parse(name: &str) -> Option<(Standard, PaperSize, &'static str, Kind)> {
    let (standard, rest) = match name.split_once('-')? {
        ("iso", rest) => (Standard::Iso, rest),
        ("gb", rest) => (Standard::Gb, rest),
        _ => return None,
    };
    let (size, kind) = rest.split_once('-')?;
    let kind = match (standard, kind) {
        (_, "sheet-metal") => Kind::SheetMetal,
        (Standard::Gb, "part") => Kind::Part,
        (Standard::Gb, "assembly") => Kind::Assembly,
        _ => return None,
    };
    let (paper, label) = SIZES.into_iter().find(|(_, label)| label.to_ascii_lowercase() == size)?;
    Some((standard, paper, label, kind))
}

/// The title of the built-in template `name` ("GB A4", "ISO A3, sheet metal"), without making
/// it; none for another name.
pub fn title(name: &str) -> Option<String> {
    let (standard, _, size, kind) = parse(name)?;
    let standard = match standard {
        Standard::Iso => "ISO",
        Standard::Gb => "GB",
    };
    Some(if kind == Kind::SheetMetal { format!("{standard} {size}, sheet metal") } else { format!("{standard} {size}") })
}

/// Whether the built-in template `name` is an assembly's; none for another name.
pub fn assembly(name: &str) -> Option<bool> {
    parse(name).map(|(.., kind)| kind == Kind::Assembly)
}

/// The built-in template `name` ([`BUILT_INS`]), made now; none for another name.
pub fn built_in(name: &str) -> Option<Result<Drawing>> {
    let (standard, size, _, kind) = parse(name)?;
    Some(made(&title(name)?, standard, size, kind))
}

/// One sheet of `size` for `standard` and `kind`, in first angle.
fn made(title: &str, standard: Standard, size: PaperSize, kind: Kind) -> Result<Drawing> {
    let mut id_source = IdSource::seeded(BUILT_IN_SEED);
    let iso = DrawingBorderProfile::iso();
    let (language, orientation, border, block) = match standard {
        // Upstream's sheet: every size lies flat.
        Standard::Iso => ("en", Orientation::Landscape, iso, iso_sheet_metal_block()),
        Standard::Gb => {
            // GB/T 14689, a sheet without a binding edge: 20 mm on A0 and A1, 10 mm on the others.
            let border = if matches!(size, PaperSize::A0 | PaperSize::A1) {
                DrawingBorderProfile { margins: Margins { left_mm: 20.0, right_mm: 20.0, top_mm: 20.0, bottom_mm: 20.0 }, ..iso }
            } else {
                iso
            };
            let orientation = if size == PaperSize::A4 { Orientation::Portrait } else { Orientation::Landscape };
            ("zh-CN", orientation, border, gb_block(kind == Kind::SheetMetal))
        }
    };
    let paper = drawing_sheet::Sheet::standard(size, orientation);
    let mut d = Drawing::new(title, language, "Sheet 1", paper, Some(border), &BTreeSet::new(), &mut id_source)?;
    d.projection = Projection::First;
    if let Some(first) = d.sheets.first_mut() {
        let first = Arc::make_mut(first);
        first.title_block = Some(block);
        if standard == Standard::Iso {
            // As upstream's part templates: its general tolerances and its document type, typed over.
            first.title_block_overrides.insert("general_tolerances".into(), PART_NOTE.into());
            first.title_block_overrides.insert("document_type".into(), PART_TYPE.into());
        }
    }
    check(&d)?;
    Ok(d)
}

/// Upstream's built-in block with a Thickness cell between Material and Finish. It reads the
/// thickness the part's sheet metal bodies share (`component.thickness`), so it is empty, and
/// `drawing.check` says so, for a part that has none.
pub fn iso_sheet_metal_block() -> TitleBlock {
    let mut block = title_block::default_block();
    let mut thickness = None;
    for cell in &mut block.cells {
        match cell.name.as_str() {
            "material" => {
                cell.rect_mm = [-180.0, 24.0, -115.0, 34.0];
                let mut made = cell.clone();
                made.name = "thickness".into();
                made.rect_mm = [-115.0, 24.0, -85.0, 34.0];
                made.label = Some(Label { text: "Thickness".into(), cap_mm: 2.5 });
                if let CellKind::Text(text) = &mut made.kind {
                    text.content = Content(vec![Part::Field { source: Source::Component, key: "thickness".into(), format: Format::default() }]);
                }
                thickness = Some(made);
            }
            "finish" => cell.rect_mm = [-85.0, 24.0, -30.0, 34.0],
            _ => {}
        }
    }
    if let Some(cell) = thickness {
        let after = block.cells.iter().position(|cell| cell.name == "material").map_or(block.cells.len(), |at| at + 1);
        block.cells.insert(after, cell);
    }
    block
}

/// The title block of GB/T 10609.1-2008 as its appendix A draws it (figure A.1): 180 x 56 mm, in
/// the arrangement of the standard's figure 2. Left, the changes over the signatures, each six
/// columns and four rows of 7 mm; in the middle, 50 mm wide, the material mark over the stage
/// marks, the mass, the scale and the sheet count; right, 50 mm wide, the organization, the
/// drawing's name, its number and, lowest, the projection symbol (5.1).
///
/// A heading is a cell of its own, as the figure prints it; a cell the figure leaves empty, or
/// fills with a placeholder in brackets, holds a value or nothing. The values come from where
/// upstream's block takes them: the designer, the checker and the date from the newest revision,
/// the names and the number from the drawing and the component its sheet documents. The rows of
/// changes are left empty, to be typed over: the block has no fields for a history of changes.
/// `sheet_metal` adds the sheet's thickness to the material mark.
///
/// The figure gives every size but the height of the organization's cell: 17 mm, what the block's
/// 56 mm leave above the name's 18 mm and the 21 mm of the number and the projection symbol.
pub fn gb_block(sheet_metal: bool) -> TitleBlock {
    let [width, height] = GB_SIZE_MM;
    let field = |source: Source, key: &str| Part::Field { source, key: key.into(), format: Format::default() };
    let words = |text: &str| Part::Text(text.into());
    // A cell by the figure's own measures: x from the block's left edge, y from its bottom edge.
    let cell = |name: &str, [x0, y0, x1, y1]: [f64; 4], cap_mm: f64, content: Vec<Part>| Cell {
        name: name.into(),
        rect_mm: [x0 - width, y0, x1 - width, y1],
        label: None,
        kind: CellKind::Text(TextCell {
            content: Content(content),
            cap_mm,
            align: HAlign::Centre,
            fit: Fit::default(),
            image: None,
            mass_unit: None,
        }),
    };
    let small = GB_SMALL_CAP_MM;
    let mut cells = Vec::new();

    // The changes: columns of 10, 10, 16, 16, 12 and 16 mm. They are entered upwards from the
    // headings (4.2.1), so the headings are the lowest row.
    let columns = [
        ("mark", "标记", 0.0, 10.0),
        ("count", "处数", 10.0, 20.0),
        ("zone", "分区", 20.0, 36.0),
        ("document", "更改文件号", 36.0, 52.0),
        ("signature", "签名", 52.0, 64.0),
        ("date", "年、月、日", 64.0, 80.0),
    ];
    for (key, heading, x0, x1) in columns {
        cells.push(cell(&format!("change_{key}_label"), [x0, 28.0, x1, 35.0], small, vec![words(heading)]));
    }
    for (row, y0) in [(1, 35.0), (2, 42.0), (3, 49.0)] {
        for (key, _, x0, x1) in columns {
            cells.push(cell(&format!("change_{row}_{key}"), [x0, y0, x1, y0 + 7.0], small, Vec::new()));
        }
    }

    // The signatures: columns of 12, 12, 16, 12, 12 and 16 mm: who, the signature and its date,
    // twice across. The second row has no heading in the figure.
    let xs = [0.0, 12.0, 24.0, 40.0, 52.0, 64.0, 80.0];
    let revision = |key: &str| vec![field(Source::Revision, key)];
    let rows: [(f64, [(&str, Vec<Part>); 6]); 4] = [
        (
            21.0,
            [
                ("design_label", vec![words("设计")]),
                ("design_signature", revision("designer")),
                ("design_date", revision("date")),
                ("standardization_label", vec![words("标准化")]),
                ("standardization_signature", Vec::new()),
                ("standardization_date", Vec::new()),
            ],
        ),
        (
            14.0,
            [
                ("signature_row_2_1", Vec::new()),
                ("signature_row_2_2", Vec::new()),
                ("signature_row_2_3", Vec::new()),
                ("signature_row_2_4", Vec::new()),
                ("signature_row_2_5", Vec::new()),
                ("signature_row_2_6", Vec::new()),
            ],
        ),
        (
            7.0,
            [
                ("review_label", vec![words("审核")]),
                ("review_signature", revision("checker")),
                ("review_date", Vec::new()),
                ("signature_row_3_4", Vec::new()),
                ("signature_row_3_5", Vec::new()),
                ("signature_row_3_6", Vec::new()),
            ],
        ),
        (
            0.0,
            [
                ("process_label", vec![words("工艺")]),
                ("process_signature", Vec::new()),
                ("process_date", Vec::new()),
                ("approval_label", vec![words("批准")]),
                ("approval_signature", Vec::new()),
                ("approval_date", Vec::new()),
            ],
        ),
    ];
    for (y0, row) in rows {
        for (at, (name, content)) in row.into_iter().enumerate() {
            cells.push(cell(name, [xs[at], y0, xs[at + 1], y0 + 7.0], small, content));
        }
    }

    // The middle: the material mark, 28 mm high; the headings of the stage marks (four cells of
    // 6.5 mm), the mass and the scale, 10 mm; their values, 9 mm; the sheet count, 9 mm.
    let mut material = vec![field(Source::Component, "material")];
    if sheet_metal {
        material.extend([words("  δ "), field(Source::Component, "thickness")]);
    }
    cells.push(cell("material", [80.0, 28.0, 130.0, 56.0], GB_LARGE_CAP_MM, material));
    cells.push(cell("stage_label", [80.0, 18.0, 106.0, 28.0], small, vec![words("阶段标记")]));
    cells.push(cell("mass_label", [106.0, 18.0, 118.0, 28.0], small, vec![words("重量")]));
    cells.push(cell("scale_label", [118.0, 18.0, 130.0, 28.0], small, vec![words("比例")]));
    for stage in 0..4_u8 {
        let x0 = 80.0 + 6.5 * f64::from(stage);
        cells.push(cell(&format!("stage_{}", stage + 1), [x0, 9.0, x0 + 6.5, 18.0], small, Vec::new()));
    }
    cells.push(cell("mass", [106.0, 9.0, 118.0, 18.0], small, vec![field(Source::Component, "mass")]));
    cells.push(cell("scale", [118.0, 9.0, 130.0, 18.0], small, vec![field(Source::Sheet, "scale")]));
    let sheets = vec![words("共 "), field(Source::Sheet, "count"), words(" 张   第 "), field(Source::Sheet, "number"), words(" 张")];
    cells.push(cell("sheets", [80.0, 0.0, 130.0, 9.0], small, sheets));

    // The right: the organization, 17 mm; the drawing's name, 18 mm; its number, 12 mm; and the
    // projection symbol, 9 mm.
    cells.push(cell("organization", [130.0, 39.0, 180.0, 56.0], GB_LARGE_CAP_MM, vec![field(Source::Drawing, "organization")]));
    cells.push(cell("title", [130.0, 21.0, 180.0, 39.0], GB_LARGE_CAP_MM, vec![field(Source::Component, "name")]));
    cells.push(cell("drawing_number", [130.0, 9.0, 180.0, 21.0], GB_LARGE_CAP_MM, vec![field(Source::Drawing, "number")]));
    cells.push(Cell { name: "projection".into(), rect_mm: [130.0 - width, 0.0, 0.0, 9.0], label: None, kind: CellKind::ProjectionSymbol });

    TitleBlock { size_mm: Vec2::new(width, height), outline_line_mm: 0.7, cell_line_mm: 0.35, cells }
}

#[cfg(test)]
#[path = "template_intcad_tests.rs"]
mod tests;
