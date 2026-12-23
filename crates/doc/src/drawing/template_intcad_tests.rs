use solidcraft_geom::drawing_sheet::SheetSize;

use super::*;
use crate::drawing::template;

fn made(name: &str) -> Drawing {
    built_in(name).unwrap_or_else(|| panic!("no built-in {name}")).unwrap()
}

/// Every one of Intcad's built-ins is a template on its paper, in first angle, the same bytes
/// each time. A GB one is in Chinese with the GB block, upright on A4 and with 20 mm margins on A1
/// and A0; a sheet metal one of upstream's sheet has upstream's part note and the block with a
/// Thickness cell. No two are the same sheet for the same kind of design. Upstream's lookups find
/// them, upstream's own names are none of them, and a name of neither is none.
#[test]
fn every_built_in_is_a_template_in_first_angle() {
    let mut seen = BTreeSet::new();
    assert_eq!(BUILT_INS.len(), 20);
    for &name in BUILT_INS {
        let d = made(name);
        check(&d).unwrap();
        assert_eq!((d.sheets.len(), d.projection), (1, Projection::First), "{name}");
        let (standard, rest) = name.split_once('-').unwrap();
        let (size, kind) = rest.split_once('-').unwrap();
        let gb = standard == "gb";
        let sheet = &d.sheets[0];
        let SheetSize::Standard(paper) = sheet.sheet.size else { panic!("{name}: a standard size") };
        assert_eq!(serde_json::to_value(paper).unwrap(), serde_json::json!(size), "{name}");
        let upright = gb && size == "a4";
        assert_eq!(sheet.sheet.orientation, if upright { Orientation::Portrait } else { Orientation::Landscape }, "{name}");
        let margin = if gb && matches!(size, "a1" | "a0") { 20.0 } else { 10.0 };
        let margins = Margins { left_mm: margin, right_mm: margin, top_mm: margin, bottom_mm: margin };
        assert_eq!(sheet.border, Some(DrawingBorderProfile { margins, ..DrawingBorderProfile::iso() }), "{name}");
        assert_eq!(d.language, if gb { "zh-CN" } else { "en" }, "{name}");
        let block = if gb { gb_block(kind == "sheet-metal") } else { iso_sheet_metal_block() };
        assert_eq!(sheet.title_block, Some(block), "{name}");
        let typed = |cell: &str| sheet.title_block_overrides.get(cell).map(String::as_str);
        let want = if gb { (None, None) } else { (Some(PART_NOTE), Some(PART_TYPE)) };
        assert_eq!((typed("general_tolerances"), typed("document_type")), want, "{name}");
        assert_eq!(assembly(name), Some(kind == "assembly"), "{name}");
        let (standard, size) = (standard.to_uppercase(), size.to_uppercase());
        let want = if kind == "sheet-metal" { format!("{standard} {size}, sheet metal") } else { format!("{standard} {size}") };
        assert_eq!((d.name.as_str(), title(name)), (want.as_str(), Some(want.clone())), "{name}");
        // Upstream's lookups find it, and it is none of upstream's own.
        assert!(!template::BUILT_INS.contains(&name), "{name}");
        assert_eq!(template::built_in(name).unwrap().unwrap().to_json().unwrap(), d.to_json().unwrap(), "{name}");
        assert_eq!((template::title(name), template::assembly(name)), (title(name), assembly(name)), "{name}");
        assert_eq!(d.to_json().unwrap(), made(name).to_json().unwrap(), "{name}: the same bytes");
        // A part's GB template and an assembly's of one size are the same sheet: GB/T 10609.1 has
        // one title block for both, and what tells them apart is whose template it is.
        assert!(seen.insert((d.to_json().unwrap(), assembly(name))), "{name}: a built-in of its own");
    }
    for &name in template::BUILT_INS {
        assert!(built_in(name).is_none() && title(name).is_none() && assembly(name).is_none(), "{name}");
    }
    for name in
        ["gb-a5-part", "gb-a4", "gb-A4-part", "gb-a4-parts", "gb-", "iso-a4-sheet", "iso-a4-sheet-metal-x", "a4-sheet-metal", "jis-a4-part", ""]
    {
        assert!(built_in(name).is_none() && title(name).is_none() && assembly(name).is_none(), "{name}");
        assert!(template::built_in(name).is_none() && template::title(name).is_none(), "{name}");
    }
}

/// The GB block is the one appendix A of GB/T 10609.1-2008 draws: 180 x 56 mm, its 63 cells
/// covering it without a gap or an overlap, each heading and each value where the figure's
/// measures put it.
#[test]
fn the_gb_block_is_the_one_appendix_a_draws() {
    let block = gb_block(false);
    block.validate().unwrap();
    assert_eq!((block.size_mm.x, block.size_mm.y, block.cells.len()), (180.0, 56.0, 63));
    assert_eq!((block.outline_line_mm, block.cell_line_mm), (0.7, 0.35), "a wide outline and narrow lines within (3.4)");
    // No two cells overlap (`validate`), so cells of the block's area in all cover it.
    let area: f64 = block.cells.iter().map(|cell| (cell.rect_mm[2] - cell.rect_mm[0]) * (cell.rect_mm[3] - cell.rect_mm[1])).sum();
    assert!((area - 180.0 * 56.0).abs() < 1e-9, "{area}");
    // Where the figure puts a cell: x from the block's left edge, y from its bottom edge.
    let at = |name: &str| {
        let cell = block.cells.iter().find(|cell| cell.name == name).unwrap_or_else(|| panic!("no cell {name}"));
        let [x0, y0, x1, y1] = cell.rect_mm;
        [x0 + 180.0, y0, x1 + 180.0, y1]
    };
    let shows = |name: &str| {
        let cell = block.cells.iter().find(|cell| cell.name == name).unwrap_or_else(|| panic!("no cell {name}"));
        assert!(cell.label.is_none(), "{name}: a heading is a cell of its own");
        match &cell.kind {
            CellKind::Text(text) => text
                .content
                .0
                .iter()
                .map(|part| match part {
                    Part::Text(text) => text.clone(),
                    Part::Field { source, key, .. } => format!("<{source:?}.{key}>"),
                })
                .collect::<String>(),
            CellKind::ProjectionSymbol => "<projection symbol>".to_string(),
        }
    };
    for (name, rect, content) in [
        // The changes, x 0 to 80: columns of 10, 10, 16, 16, 12 and 16 mm, rows of 7 mm, the
        // headings in the lowest of the four.
        ("change_mark_label", [0.0, 28.0, 10.0, 35.0], "标记"),
        ("change_count_label", [10.0, 28.0, 20.0, 35.0], "处数"),
        ("change_zone_label", [20.0, 28.0, 36.0, 35.0], "分区"),
        ("change_document_label", [36.0, 28.0, 52.0, 35.0], "更改文件号"),
        ("change_signature_label", [52.0, 28.0, 64.0, 35.0], "签名"),
        ("change_date_label", [64.0, 28.0, 80.0, 35.0], "年、月、日"),
        ("change_1_date", [64.0, 35.0, 80.0, 42.0], ""),
        ("change_2_zone", [20.0, 42.0, 36.0, 49.0], ""),
        ("change_3_mark", [0.0, 49.0, 10.0, 56.0], ""),
        // The signatures, x 0 to 80: columns of 12, 12, 16, 12, 12 and 16 mm, rows of 7 mm.
        ("design_label", [0.0, 21.0, 12.0, 28.0], "设计"),
        ("design_signature", [12.0, 21.0, 24.0, 28.0], "<Revision.designer>"),
        ("design_date", [24.0, 21.0, 40.0, 28.0], "<Revision.date>"),
        ("standardization_label", [40.0, 21.0, 52.0, 28.0], "标准化"),
        ("standardization_signature", [52.0, 21.0, 64.0, 28.0], ""),
        ("standardization_date", [64.0, 21.0, 80.0, 28.0], ""),
        ("signature_row_2_1", [0.0, 14.0, 12.0, 21.0], ""),
        ("signature_row_2_6", [64.0, 14.0, 80.0, 21.0], ""),
        ("review_label", [0.0, 7.0, 12.0, 14.0], "审核"),
        ("review_signature", [12.0, 7.0, 24.0, 14.0], "<Revision.checker>"),
        ("process_label", [0.0, 0.0, 12.0, 7.0], "工艺"),
        ("approval_label", [40.0, 0.0, 52.0, 7.0], "批准"),
        ("approval_date", [64.0, 0.0, 80.0, 7.0], ""),
        // The middle, x 80 to 130: 28, 10, 9 and 9 mm high; the stage marks 4 x 6.5 mm, the mass
        // and the scale 12 mm each.
        ("material", [80.0, 28.0, 130.0, 56.0], "<Component.material>"),
        ("stage_label", [80.0, 18.0, 106.0, 28.0], "阶段标记"),
        ("mass_label", [106.0, 18.0, 118.0, 28.0], "重量"),
        ("scale_label", [118.0, 18.0, 130.0, 28.0], "比例"),
        ("stage_1", [80.0, 9.0, 86.5, 18.0], ""),
        ("stage_2", [86.5, 9.0, 93.0, 18.0], ""),
        ("stage_3", [93.0, 9.0, 99.5, 18.0], ""),
        ("stage_4", [99.5, 9.0, 106.0, 18.0], ""),
        ("mass", [106.0, 9.0, 118.0, 18.0], "<Component.mass>"),
        ("scale", [118.0, 9.0, 130.0, 18.0], "<Sheet.scale>"),
        ("sheets", [80.0, 0.0, 130.0, 9.0], "共 <Sheet.count> 张   第 <Sheet.number> 张"),
        // The right, x 130 to 180: 17, 18, 12 and 9 mm high, the projection symbol lowest (5.1).
        ("organization", [130.0, 39.0, 180.0, 56.0], "<Drawing.organization>"),
        ("title", [130.0, 21.0, 180.0, 39.0], "<Component.name>"),
        ("drawing_number", [130.0, 9.0, 180.0, 21.0], "<Drawing.number>"),
        ("projection", [130.0, 0.0, 180.0, 9.0], "<projection symbol>"),
    ] {
        assert_eq!((at(name), shows(name).as_str()), (rect, content), "{name}");
    }
    // Twelve cells of the changes' three empty rows and of the signatures were not named above:
    // all 48 cells of the left 80 mm are 7 mm high and lie in the six columns of their half.
    let left: Vec<[f64; 4]> = block.cells.iter().map(|cell| at(&cell.name)).filter(|rect| rect[2] <= 80.0).collect();
    assert_eq!(left.len(), 48);
    for [x0, y0, x1, y1] in left {
        let columns = if y0 >= 28.0 { [0.0, 10.0, 20.0, 36.0, 52.0, 64.0, 80.0] } else { [0.0, 12.0, 24.0, 40.0, 52.0, 64.0, 80.0] };
        let column = columns.iter().position(|x| *x == x0).unwrap_or_else(|| panic!("no column starts at {x0}"));
        assert_eq!((x1, y1 - y0, y0 % 7.0), (columns[column + 1], 7.0, 0.0), "{x0} {y0}");
    }
}

/// A sheet metal part's templates show its sheet's thickness: the GB block after the material in
/// its material mark, and upstream's block in a cell between Material and Finish that takes its
/// room from both and leaves every other cell as upstream has it.
#[test]
fn a_sheet_metal_block_shows_the_thickness() {
    let reads_thickness = |cell: &Cell| {
        let CellKind::Text(text) = &cell.kind else { return false };
        text.content.0.iter().any(|part| matches!(part, Part::Field { source: Source::Component, key, .. } if key == "thickness"))
    };
    let material = |block: &TitleBlock| block.cells.iter().find(|cell| cell.name == "material").cloned().unwrap();
    let (with, without) = (gb_block(true), gb_block(false));
    with.validate().unwrap();
    assert!(reads_thickness(&material(&with)) && !reads_thickness(&material(&without)));
    assert_eq!(with.cells.len(), without.cells.len());

    let (block, upstream) = (iso_sheet_metal_block(), title_block::default_block());
    block.validate().unwrap();
    assert_eq!((block.size_mm, block.cells.len()), (upstream.size_mm, upstream.cells.len() + 1));
    let rect = |name: &str| block.cells.iter().find(|cell| cell.name == name).map(|cell| cell.rect_mm);
    assert_eq!(
        [rect("material"), rect("thickness"), rect("finish")],
        [Some([-180.0, 24.0, -115.0, 34.0]), Some([-115.0, 24.0, -85.0, 34.0]), Some([-85.0, 24.0, -30.0, 34.0])]
    );
    let thickness = block.cells.iter().find(|cell| cell.name == "thickness").unwrap();
    assert!(reads_thickness(thickness));
    assert_eq!(thickness.label.as_ref().map(|label| label.text.as_str()), Some("Thickness"));
    for cell in &upstream.cells {
        if !matches!(cell.name.as_str(), "material" | "finish") {
            assert!(block.cells.contains(cell), "{}", cell.name);
        }
    }
}
