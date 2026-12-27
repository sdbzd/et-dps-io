//! Worksheet print metadata. No printer queries or expansion of header commands.
use super::{string8, u16at, Biff, Sources};
use crate::pptx::{child, is};
use roxmltree::Node;
use serde_json::{json, Value};

const SIDES: [&str; 4] = ["left", "right", "top", "bottom"];
const SPECIAL: [&str; 4] = ["even_header", "even_footer", "first_header", "first_footer"];
const HEADER_FLAGS: [&str; 4] = [
    "different_odd_even",
    "different_first",
    "scale_with_doc",
    "align_with_margins",
];

#[derive(Default)]
pub(super) struct Settings {
    data: Value,
    custom_view: bool,
}

fn warn(p: &mut Value, field: &str) {
    p["partial"] = json!(true);
    p["warnings"][field] = json!(true);
}

fn margin(p: &mut Value, key: &str, b: &[u8]) {
    if let Ok(raw) = b.try_into() {
        let inches = f64::from_le_bytes(raw);
        if (0.0..49.0).contains(&inches) || (inches == 49.0 && SIDES.contains(&key)) {
            p["margins_inches"][key] = json!(inches);
            return;
        }
    }
    warn(p, key);
}

// MS-XLS 2.4 Setup. fNoPls makes some fields uninitialized, including the
// orientation bits. The margins and page fitting dimensions are still usable.
fn setup(p: &mut Value, b: &[u8]) {
    if b.len() != 34 {
        return warn(p, "setup");
    }
    let word = |i: usize| u16at(&b[i..]);
    let flags = word(10);
    p["page_order"] = json!(if flags & 1 != 0 {
        "overThenDown"
    } else {
        "downThenOver"
    });
    p["printer_defaults"] = json!(flags & 4 != 0);
    p["black_and_white"] = json!(flags & 8 != 0);
    p["draft"] = json!(flags & 16 != 0);
    p["cell_comments"] = json!(match flags & 0x220 {
        0x220 => "atEnd",
        0x20 => "asDisplayed",
        _ => "none",
    });
    p["errors"] = json!(["displayed", "blank", "dash", "NA"][((flags >> 10) & 3) as usize]);
    p["use_first_page_number"] = json!(flags & 128 != 0);
    if flags & 128 != 0 {
        p["first_page_number"] = json!(word(4) as i16);
    }
    for (i, key) in [(6, "fit_to_width"), (8, "fit_to_height")] {
        if word(i) <= 32767 {
            p[key] = json!(word(i));
        } else {
            warn(p, key);
        }
    }
    margin(p, "header", &b[16..24]);
    margin(p, "footer", &b[24..32]);
    if flags & 4 == 0 {
        p["orientation"] = json!(if flags & 0x42 != 0 {
            "portrait"
        } else {
            "landscape"
        });
        if flags & 64 != 0 {
            p["orientation_default"] = json!(true);
        }
        p["paper_size"] = json!(word(0));
        for (i, key) in [
            (2, "scale_percent"),
            (12, "horizontal_dpi"),
            (14, "vertical_dpi"),
            (32, "copies"),
        ] {
            if word(i) > 0 {
                p[key] = json!(word(i));
            }
        }
    }
}

fn header_footer(p: &mut Value, b: &[u8]) -> Option<()> {
    if b.len() < 38 || u16at(b) != 0x89c {
        return None;
    }
    if b[12..28].iter().any(|&v| v != 0) {
        return Some(()); // GUID of a different sheet view
    }
    let mut tail = &b[38..];
    for (i, key) in HEADER_FLAGS.into_iter().enumerate() {
        p[key] = json!(b[28] & (1 << i) != 0);
    }
    for (i, key) in SPECIAL.into_iter().enumerate() {
        let n = u16at(&b[30 + i * 2..]) as usize;
        if n != 0 {
            if n > 255 || tail.len() < 3 || u16at(tail) as usize != n {
                return None;
            }
            p[key] = json!(string8(&tail[2..], n).ok()?);
            tail = tail.get(3 + n * (1 + (tail[2] & 1) as usize)..)?;
        }
    }
    Some(())
}

fn breaks(p: &mut Value, b: &[u8], rows: bool) {
    let key = if rows { "row_breaks" } else { "column_breaks" };
    if b.len() < 2 || u16at(b) > 1026 || b.len() != 2 + 6 * u16at(b) as usize {
        return warn(p, key);
    }
    let mut list = vec![];
    for item in b[2..].chunks_exact(6) {
        let (id, min, max) = (u16at(item), u16at(&item[2..]), u16at(&item[4..]));
        // HorzBrk allows a 14-bit span, but VertBrk uses a BIFF8 ColU index.
        if min >= max || (rows && max > 16383) || (!rows && id > 255) {
            warn(p, key);
            continue;
        }
        list.push(json!({"id":id,"min":min,"max":max,"manual":true}));
    }
    p[key] = Value::Array(list);
}

impl Settings {
    pub(super) fn read(&mut self, tag: u16, b: &[u8]) {
        let p = &mut self.data;
        match tag {
            0x1aa => self.custom_view = true,
            0x1ab => self.custom_view = false,
            _ if self.custom_view => (),
            0xa1 => setup(p, b),
            0x26..=0x29 => margin(p, SIDES[(tag - 0x26) as usize], b),
            0x1a | 0x1b => breaks(p, b, tag == 0x1b),
            0x14 | 0x15 => {
                let key = if tag == 0x14 {
                    "odd_header"
                } else {
                    "odd_footer"
                };
                if b.is_empty() || (b.len() >= 2 && u16at(b) == 0) {
                    p[key] = json!("");
                } else if b.len() >= 3 && u16at(b) <= 255 {
                    match string8(&b[2..], u16at(b) as usize) {
                        Ok(text) => p[key] = json!(text),
                        Err(_) => warn(p, key),
                    }
                } else {
                    warn(p, key);
                }
            }
            0x89c => {
                if header_footer(p, b).is_none() {
                    warn(p, "header_footer");
                }
            }
            0x81 if b.len() == 2 => p["fit_to_page"] = json!(u16at(b) & 0x100 != 0),
            0x2a | 0x2b | 0x83 | 0x84 => {
                let key = match tag {
                    0x2a => "headings",
                    0x2b => "grid_lines",
                    0x83 => "horizontal_centered",
                    _ => "vertical_centered",
                };
                if b.len() == 2 && u16at(b) <= 1 {
                    p[key] = json!(u16at(b) == 1);
                } else {
                    warn(p, key);
                }
            }
            _ => (),
        }
    }

    pub(super) fn write(self, sheet: &mut Value) {
        if !self.data.is_null() {
            sheet["print_settings"] = self.data;
        }
    }
}

// Accept only complete unions of absolute, local BIFF8 references. The
// serialized operand order is also the print order. A union consumes two
// stack values but does not need to copy either list of ranges.
fn collect_ranges(
    mut data: &[u8],
    depth: u8,
    ranges: &mut Vec<String>,
    convert: &impl Fn(&[u8]) -> Option<String>,
) -> Option<()> {
    if depth > 16 {
        return None;
    }
    let mut stack = 0usize;
    while let Some(&op) = data.first() {
        match op {
            0x3a | 0x5a | 0x7a | 0x3b | 0x5b | 0x7b => {
                let size = if op & 1 == 0 { 7 } else { 11 };
                ranges.push(convert(data.get(..size)?)?);
                data = &data[size..];
                stack += 1;
            }
            // PtgMemFunc and PtgMemArea declare an exact subexpression size.
            0x29 | 0x49 | 0x69 | 0x26 | 0x46 | 0x66 => {
                let start = if op & 1 != 0 { 3 } else { 7 };
                let end = start + u16at(data.get(start - 2..start)?) as usize;
                collect_ranges(data.get(start..end)?, depth + 1, ranges, convert)?;
                data = &data[end..];
                stack += 1;
            }
            0x10 if stack >= 2 => {
                stack -= 1;
                data = &data[1..];
            }
            0x15 if stack > 0 => data = &data[1..],
            _ => return None,
        }
    }
    (stack == 1).then_some(())
}

fn area_formula(src: &Sources, id: usize, tokens: &[u8], titles: bool) -> Option<String> {
    let sheet = src.names.get(id)?.replace('\'', "''");
    let mut ranges = vec![];
    collect_ranges(tokens, 0, &mut ranges, &|t| {
        let area = src.area(t)?;
        if usize::from(src.xti.get(u16at(&t[1..]) as usize)?.1) != id {
            return None;
        }
        // BIFF8 expresses repeated rows/columns by covering the other axis
        // in full. Preserve ordinary print areas as cell addresses.
        let range = if titles {
            if t.len() != 11 {
                return None;
            }
            let (r1, r2) = (u16at(&t[3..]), u16at(&t[5..]));
            let (c1, c2) = (u16at(&t[7..]), u16at(&t[9..]));
            match (r1, r2, c1, c2) {
                (0, 65535, 0, 255) => return None,
                (_, _, 0, 255) => format!("${}:${}", u32::from(r1) + 1, u32::from(r2) + 1),
                (0, 65535, _, _) => {
                    let col = |c: u16| {
                        let mut name = super::addr((0, u32::from(c)));
                        name.pop();
                        name
                    };
                    format!("${}:${}", col(c1), col(c2))
                }
                _ => return None,
            }
        } else {
            let mut parts = vec![];
            for cell in area["range"].as_str()?.split(':') {
                let n = cell.find(|c: char| c.is_ascii_digit())?;
                parts.push(format!("${}${}", &cell[..n], &cell[n..]));
            }
            parts.join(":")
        };
        Some(format!("'{sheet}'!{range}"))
    })?;
    Some(ranges.join(","))
}

pub(super) fn name(b: &[u8], book: &mut Biff) {
    if b.len() < 16 || b[0] & 0x20 == 0 || b[3] == 0 {
        return;
    }
    let Some(id) = (u16at(&b[8..]) as usize).checked_sub(1) else {
        return;
    };
    if id >= book.sources.names.len() {
        return;
    }
    let Ok(label) = string8(&b[14..], b[3] as usize) else {
        return;
    };
    let key = match label.as_str() {
        "\u{6}" | "Print_Area" => "area_formula",
        "\u{7}" | "Print_Titles" => "titles_formula",
        _ => return,
    };
    let start = 15 + b[3] as usize * (1 + (b[14] & 1) as usize);
    let n = u16at(&b[4..]) as usize;
    let p = &mut book.tabs.entry(id).or_default().printing.data;
    if let Some(formula) = b
        .get(start..start + n)
        .and_then(|t| area_formula(&book.sources, id, t, key == "titles_formula"))
    {
        p[key] = json!(formula);
    } else {
        warn(p, key);
    }
}

pub(crate) fn areas(root: Node, sheets: &mut [Value]) {
    if let Some(names) = child(root, "definedNames") {
        for n in names.children().filter(|n| is(*n, "definedName")) {
            let key = match n.attribute("name") {
                Some("_xlnm.Print_Area") => "area_formula",
                Some("_xlnm.Print_Titles") => "titles_formula",
                _ => continue,
            };
            if let Some(sheet) = n
                .attribute("localSheetId")
                .and_then(|id| id.parse::<usize>().ok())
                .and_then(|id| sheets.get_mut(id))
            {
                if let Some(formula) = n.text() {
                    sheet["print_settings"][key] = json!(formula);
                } else {
                    warn(&mut sheet["print_settings"], key);
                }
            }
        }
    }
}

fn flags(p: &mut Value, n: Node, pairs: &[(&str, &str)]) {
    for &(attr, key) in pairs {
        match n.attribute(attr) {
            Some("1" | "true") => p[key] = json!(true),
            Some("0" | "false") => p[key] = json!(false),
            Some(_) => warn(p, key),
            None => (),
        }
    }
}

pub(crate) fn xml(root: Node, sheet: &mut Value) {
    let mut data = sheet
        .get_mut("print_settings")
        .map(Value::take)
        .unwrap_or_default();
    let p = &mut data;
    if let Some(n) = child(root, "sheetPr").and_then(|x| child(x, "pageSetUpPr")) {
        flags(p, n, &[("fitToPage", "fit_to_page")]);
    }
    if let Some(n) = child(root, "printOptions") {
        flags(
            p,
            n,
            &[
                ("horizontalCentered", "horizontal_centered"),
                ("verticalCentered", "vertical_centered"),
                ("headings", "headings"),
                ("gridLines", "grid_lines"),
                ("gridLinesSet", "grid_lines_set"),
            ],
        );
    }
    if let Some(n) = child(root, "pageMargins") {
        for key in SIDES.into_iter().chain(["header", "footer"]) {
            if let Some(s) = n.attribute(key) {
                match s.parse::<f64>() {
                    Ok(v) if v.is_finite() && v >= 0.0 => p["margins_inches"][key] = json!(v),
                    _ => warn(p, key),
                }
            }
        }
    }
    if let Some(n) = child(root, "pageSetup") {
        flags(
            p,
            n,
            &[
                ("usePrinterDefaults", "printer_defaults"),
                ("useFirstPageNumber", "use_first_page_number"),
                ("blackAndWhite", "black_and_white"),
                ("draft", "draft"),
            ],
        );
        for (attr, key) in [
            ("orientation", "orientation"),
            ("pageOrder", "page_order"),
            ("cellComments", "cell_comments"),
            ("errors", "errors"),
            ("paperWidth", "paper_width"),
            ("paperHeight", "paper_height"),
        ] {
            if let Some(v) = n.attribute(attr) {
                if attr == "orientation" && !matches!(v, "portrait" | "landscape" | "default") {
                    warn(p, key);
                } else {
                    p[key] = json!(v);
                }
            }
        }
        for (attr, key) in [
            ("paperSize", "paper_size"),
            ("scale", "scale_percent"),
            ("firstPageNumber", "first_page_number"),
            ("fitToWidth", "fit_to_width"),
            ("fitToHeight", "fit_to_height"),
            ("horizontalDpi", "horizontal_dpi"),
            ("verticalDpi", "vertical_dpi"),
            ("copies", "copies"),
        ] {
            if let Some(s) = n.attribute(attr) {
                match s.parse::<u32>() {
                    Ok(0)
                        if matches!(attr, "horizontalDpi" | "verticalDpi" | "copies" | "scale") =>
                    {
                        ()
                    }
                    Ok(v) => p[key] = json!(v),
                    _ => warn(p, key),
                }
            }
        }
    }
    if let Some(n) = child(root, "headerFooter") {
        let attrs = [
            "differentOddEven",
            "differentFirst",
            "scaleWithDoc",
            "alignWithMargins",
        ];
        for (attr, key) in attrs.into_iter().zip(HEADER_FLAGS) {
            flags(p, n, &[(attr, key)]);
        }
        for (attr, key) in [
            "oddHeader",
            "oddFooter",
            "evenHeader",
            "evenFooter",
            "firstHeader",
            "firstFooter",
        ]
        .into_iter()
        .zip(["odd_header", "odd_footer"].into_iter().chain(SPECIAL))
        {
            if let Some(h) = child(n, attr) {
                p[key] = json!(h.text().unwrap_or_default());
            }
        }
    }
    for (name, key) in [("rowBreaks", "row_breaks"), ("colBreaks", "column_breaks")] {
        if let Some(n) = child(root, name) {
            let mut list = vec![];
            for br in n.children().filter(|x| is(*x, "brk")) {
                if list.len() >= 1026 {
                    warn(p, key);
                    break;
                }
                let mut item = json!({});
                for a in ["id", "min", "max"] {
                    if let Some(s) = br.attribute(a) {
                        if let Ok(v) = s.parse::<u32>() {
                            item[a] = json!(v);
                        } else {
                            warn(p, key);
                        }
                    }
                }
                flags(&mut item, br, &[("man", "manual"), ("pt", "pivot")]);
                list.push(item);
            }
            p[key] = Value::Array(list);
        }
    }
    if !data.is_null() {
        sheet["print_settings"] = data;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources() -> Sources {
        Sources {
            names: vec!["A'B".into(), "Other".into()],
            books: vec![true, false],
            xti: vec![(0, 0, 0), (0, 1, 1), (1, 0, 0)],
            ..Default::default()
        }
    }

    #[test]
    fn repeat_columns_and_rows() {
        let src = sources();
        let cols = [0x3b, 0, 0, 0, 0, 255, 255, 25, 0, 26, 0];
        let rows = [0x3b, 0, 0, 1, 0, 3, 0, 0, 0, 255, 0];
        let mut t = vec![0x29, 23, 0];
        t.extend(cols);
        t.extend(rows);
        t.extend([0x10, 0x15]);
        assert_eq!(
            area_formula(&src, 0, &t, true).unwrap(),
            "'A''B'!$Z:$AA,'A''B'!$2:$4"
        );
        t[1] -= 1;
        assert!(area_formula(&src, 0, &t, true).is_none());
    }

    #[test]
    fn multi_area_union_is_all_or_nothing() {
        let src = sources();
        let mut t = vec![
            0x26, 0, 0, 0, 0, 19, 0, 0x3b, 0, 0, 0, 0, 4, 0, 0, 0, 2, 0, 0x3a, 0, 0, 7, 0, 25, 0,
            0x10,
        ];
        assert_eq!(
            area_formula(&src, 0, &t, false).unwrap(),
            "'A''B'!$A$1:$C$5,'A''B'!$Z$8"
        );
        assert!(area_formula(&src, 0, &t, true).is_none());
        for size in 0..t.len() {
            assert!(area_formula(&src, 0, &t[..size], false).is_none());
        }
        for xti in [1, 2, 3] {
            t[19] = xti;
            assert!(area_formula(&src, 0, &t, false).is_none());
        }
        t[19] = 0;
        t[25] = 0x03; // PtgAdd is not a union.
        assert!(area_formula(&src, 0, &t, false).is_none());
    }

    #[test]
    fn rejects_truncated_setup_and_ignores_custom_view() {
        let mut s = Settings::default();
        s.read(0x1aa, &[]);
        s.read(0x14, &[1, 0, 0, b'X']);
        s.read(0x1ab, &[]);
        s.read(0x26, &f64::NAN.to_le_bytes());
        s.read(0xa1, &[0; 33]);
        s.read(0x1a, &[2, 0, 1, 0]);
        assert!(s.data.get("odd_header").is_none());
        for key in ["left", "setup", "column_breaks"] {
            assert_eq!(s.data["warnings"][key], true);
        }
    }

    #[test]
    fn extended_horizontal_break_span() {
        let mut s = Settings::default();
        s.read(0x1b, &[1, 0, 9, 0, 0, 0, 255, 63]);
        assert_eq!(s.data["row_breaks"][0]["max"], 16383);
        assert!(s.data.get("partial").is_none());
    }

    #[test]
    fn separate_even_and_first_page_text() {
        let mut raw = vec![0; 38];
        raw[..2].copy_from_slice(&0x89cu16.to_le_bytes());
        raw[28] = 3;
        raw[30] = 1;
        raw[36] = 1;
        raw.extend_from_slice(&[1, 0, 0, b'X', 1, 0, 1, 0x2d, 0x4e]);
        let mut s = Settings::default();
        s.read(0x89c, &raw);
        assert_eq!(s.data["even_header"], "X");
        assert_eq!(s.data["first_footer"], "中");
        assert!(s.data.get("partial").is_none());
        raw[12] = 1;
        let mut other = Settings::default();
        other.read(0x89c, &raw);
        assert!(other.data.is_null());
    }

    #[test]
    fn ignores_nested_view_and_bad_xml_values() {
        let xml_text = r#"<worksheet><customSheetViews><customSheetView><pageSetup scale="55"/></customSheetView></customSheetViews><pageMargins left="-2" top="NaN" bottom="0.25"/><pageSetup orientation="wrong" fitToHeight="0"/></worksheet>"#;
        let doc = roxmltree::Document::parse(xml_text).unwrap();
        let mut s = json!({});
        xml(doc.root_element(), &mut s);
        let p = &s["print_settings"];
        assert_eq!(p["margins_inches"], json!({"bottom":0.25}));
        assert_eq!(p["fit_to_height"], 0);
        assert_eq!(p["warnings"]["orientation"], true);
        assert!(p.get("scale_percent").is_none());
    }
}
