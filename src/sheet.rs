#[path = "arrays.rs"]
mod arrays;
#[path = "biff_links.rs"]
mod biff_links;
#[path = "comments.rs"]
mod comments;
#[path = "pivot.rs"]
pub(crate) mod pivot;
#[path = "printing.rs"]
pub(crate) mod printing;
#[path = "refs.rs"]
mod refs;
#[path = "rules.rs"]
mod rules;
#[path = "strings.rs"]
mod strings;
use anyhow::{ensure, Context, Result};
use calamine::{Data, Dimensions, Range, Reader, SheetVisible, Xls, Xlsx};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;

fn addr((r, mut c): (u32, u32)) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (c % 26) as u8) as char);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    format!("{s}{}", r as u64 + 1)
}

fn value(v: &Data) -> Value {
    match v {
        Data::Int(i) => json!(i),
        Data::Float(n) => json!(n),
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => json!(s),
        Data::Bool(b) => json!(b),
        Data::DateTime(d) => {
            json!({"serial":d.as_f64(),"datetime":d.as_datetime().map(|t|format!("{t:?}"))})
        }
        Data::Error(e) => json!({"error":e.to_string()}),
        Data::Empty => Value::Null,
    }
}

fn cells(values: Range<Data>, formulas: Range<String>) -> (BTreeMap<String, Value>, usize) {
    let mut out = BTreeMap::new();
    let (r, c) = values.start().unwrap_or_default();
    for (i, j, v) in values.used_cells() {
        out.insert(
            addr((r + i as u32, c + j as u32)),
            json!({"value":value(v)}),
        );
    }
    let mut unsupported = 0;
    let (r, c) = formulas.start().unwrap_or_default();
    for (i, j, f) in formulas.used_cells() {
        let item = out
            .entry(addr((r + i as u32, c + j as u32)))
            .or_insert_with(|| json!({}));
        if f.starts_with("Unrecognised formula") {
            item["formula_error"] = json!(f);
            unsupported += 1;
        } else {
            item["formula"] = json!(format!("={}", f.trim_start_matches('=')));
        }
    }
    (out, unsupported)
}

#[derive(Default)]
struct Tab {
    links: biff_links::Links,
    comments: comments::Notes,
    printing: printing::Settings,
    rich: Vec<(String, u32)>,
    pivots: pivot::Views,
    rules: rules::Rules,
    formulas: FormulaInfo,
    styles: BTreeMap<String, u16>,
    rows: Vec<Value>,
    columns: Vec<Value>,
    frozen: bool,
    split: Option<[u16; 4]>,
    standalone: bool,
    items: Vec<Value>,
}

// Some WPS presets advertise a worksheet in BoundSheet8 but use a chart BOF.
// Bind by offset, and keep all chart caches separate from worksheet cells.

#[derive(Default)]
struct Biff {
    rich: BTreeMap<u32, Value>,
    rich_warning: Option<String>,
    pivots: pivot::Sources,
    sources: Sources,
    tabs: HashMap<usize, Tab>,
    fonts: Vec<Value>,
    styles: Vec<Value>,
    formats: BTreeMap<u16, String>,
    palette: BTreeMap<u16, String>,
}

fn string8(b: &[u8], n: usize) -> Result<String> {
    let (&flags, data) = b.split_first().context("string flags")?;
    if flags & 1 == 0 {
        Ok(data
            .get(..n)
            .context("compressed string")?
            .iter()
            .map(|&v| char::from(v))
            .collect())
    } else {
        let utf16: Vec<_> = data
            .get(..2 * n)
            .context("unicode string")?
            .chunks_exact(2)
            .map(|x| u16::from_le_bytes([x[0], x[1]]))
            .collect();
        Ok(String::from_utf16(&utf16)?)
    }
}

fn u16at(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

impl Biff {
    fn global(&mut self, tag: u16, b: &[u8]) -> Result<()> {
        match tag {
            0x31 if b.len() >= 16 => {
                // BIFF8 reserves font index 4.
                if self.fonts.len() == 4 {
                    self.fonts.push(Value::Null);
                }
                let flags = u16at(&b[2..]);
                self.fonts
                    .push(json!({"name":string8(&b[15..],b[14] as usize)?,
                    "height_twips":u16at(b),"weight":u16at(&b[6..]),"italic":flags&2!=0,
                    "strike":flags&8!=0,"color_index":u16at(&b[4..]),"underline":b[10]}));
            }
            0x41e if b.len() >= 5 => {
                self.formats
                    .insert(u16at(b), string8(&b[4..], u16at(&b[2..]) as usize)?);
            }
            0x92 if b.len() >= 2 => {
                let n = u16at(b) as usize;
                ensure!(n <= 56 && b.len() >= 2 + n * 4, "invalid palette");
                for (k, c) in b[2..2 + 4 * n].chunks_exact(4).enumerate() {
                    self.palette.insert(
                        k as u16 + 8,
                        format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]),
                    );
                }
            }
            0xe0 if b.len() >= 20 => {
                let kind = u16at(&b[4..]);
                let lr = u16at(&b[12..]);
                let tb = u32::from_le_bytes(b[14..18].try_into()?);
                let flags = b[9] >> 2;
                let border = u16at(&b[10..]);
                let fill = u16at(&b[18..]);
                self.styles
                    .push(json!({"font":u16at(b),"number_format":u16at(&b[2..]),
                    "parent":kind>>4,"is_style":kind&4!=0,"locked":kind&1!=0,"hide_formula":kind&2!=0,
                    "attribute_mask":flags,"shrink_to_fit":b[8]&16!=0,"reading_order":b[8]>>6,
                    "border_colors":[lr&127,(lr>>7)&127,tb&127,(tb>>7)&127],
                    "diagonal":{"up":lr&0x8000!=0,"down":lr&0x4000!=0,"color":(tb>>14)&127,"style":(tb>>21)&15},
                    "horizontal":b[6]&7,"vertical":(b[6]>>4)&7,
                    "wrap":b[6]&8!=0,"rotation":b[7],"indent":b[8]&15,
                    "borders":[border&15,(border>>4)&15,(border>>8)&15,border>>12],
                    "pattern":b[17]>>2,"foreground":fill&127,"background":(fill>>7)&127}));
            }
            _ => (),
        }
        Ok(())
    }
}

impl Tab {
    fn layout(&mut self, tag: u16, b: &[u8]) -> Result<()> {
        match tag {
            0x208 if b.len() >= 16 => {
                self.rows.push(json!({"row":u16at(b),"height_twips":u16at(&b[6..])&0x7fff,"hidden":b[12]&32!=0}));
            }
            0x7d if b.len() >= 10 => {
                self.columns.push(
                    json!({"first":u16at(b),"last":u16at(&b[2..]),"width_256":u16at(&b[4..]),
                    "style":u16at(&b[6..]),"hidden":b[8]&1!=0}),
                );
            }
            0x23e if b.len() >= 2 => self.frozen = b[0] & 8 != 0,
            0x41 if b.len() >= 8 => {
                self.split = Some([u16at(b), u16at(&b[2..]), u16at(&b[4..]), u16at(&b[6..])])
            }
            6 | 0x201 | 0x203 | 0x204 | 0x205 | 0x27e | 0xfd | 0xd6 if b.len() >= 6 => {
                self.styles.insert(
                    addr((u16at(b) as u32, u16at(&b[2..]) as u32)),
                    u16at(&b[4..]),
                );
            }
            0xbd | 0xbe if b.len() >= 8 => {
                let stride = if tag == 0xbd { 6 } else { 2 };
                let first = u16at(&b[2..]) as usize;
                let last = u16at(&b[b.len() - 2..]) as usize;
                ensure!(
                    first <= last && last < 256 && (last - first + 1) * stride == b.len() - 6,
                    "bad packed cell run"
                );
                for (k, cell) in b[4..b.len() - 2].chunks_exact(stride).enumerate() {
                    self.styles
                        .insert(addr((u16at(b) as u32, (first + k) as u32)), u16at(cell));
                }
            }
            _ => (),
        }
        Ok(())
    }
}

fn biff(data: &[u8]) -> Result<Biff> {
    let mut offsets = HashMap::new();
    let mut result = Biff::default();
    let biff8 = data.get(4..6) == Some(&[0, 6]);
    let mut pos = 0;
    let mut depth = 0usize;
    let mut sheet = None;
    let mut active = None;
    let mut cache = 0u16;
    let mut state = ChartState::default();
    while pos + 4 <= data.len() {
        let tag = u16at(&data[pos..]);
        let size = u16at(&data[pos + 2..]) as usize;
        if tag == 0 && size == 0 && depth == 0 {
            break;
        }
        let b = data
            .get(pos + 4..pos + 4 + size)
            .context("truncated BIFF record")?;
        if biff8 && depth == 1 && active.is_none() {
            if let Some(id) = sheet {
                let tab = result.tabs.entry(id).or_default();
                if tag == 0xfd && b.len() >= 10 && !result.rich.is_empty() {
                    let index = u32::from_le_bytes(b[6..10].try_into()?);
                    if result.rich.contains_key(&index) {
                        tab.rich
                            .push((addr((u16at(b) as u32, u16at(&b[2..]) as u32)), index));
                    }
                }
                tab.layout(tag, b)?;
                tab.printing.read(tag, b);
                tab.comments.read(tag, b, &data[pos + 4 + size..]);
                tab.links.read(tag, b, &data[pos + 4 + size..]);
                tab.formulas.parse(tag, b)?;
                tab.rules.read(tag, b)?;
                tab.pivots.read(tag, b, &result.pivots)?;
            } else {
                if tag == 0xfc {
                    match strings::parse(b, &data[pos + 4 + size..]) {
                        Ok(t) => result.rich = t,
                        Err(e) => result.rich_warning = Some(e.to_string()),
                    }
                }
                result.sources.global(tag, b, &data[pos + 4 + size..])?;
                if tag == 0x18 {
                    printing::name(b, &mut result);
                }
                result.global(tag, b)?;
                result.pivots.read(tag, b)?;
            }
        }
        match tag {
            0x85 if depth == 1 && sheet.is_none() && b.len() >= 6 => {
                let id = offsets.len();
                offsets.insert(u32::from_le_bytes(b[..4].try_into()?) as usize, id);
            }
            0x809 | 0x409 | 0x209 | 9 if b.len() >= 4 => {
                if depth == 0 {
                    sheet = offsets.get(&pos).copied();
                }
                depth += 1;
                if let Some(id) = sheet.filter(|_| u16at(&b[2..]) == 0x20) {
                    let entry = result.tabs.entry(id).or_default();
                    entry.standalone |= depth == 1;
                    entry
                        .items
                        .push(json!({"types":[],"series":0,"numbers":[],"series_data":[]}));
                    state = ChartState::default();
                    active = Some((id, depth));
                    cache = 0;
                }
            }
            10 => {
                if active.is_some_and(|(_, d)| d == depth) {
                    active = None;
                }
                depth = depth.checked_sub(1).context("unexpected BIFF EOF")?;
                if depth == 0 {
                    sheet = None;
                }
            }
            _ => {
                if let Some((id, _)) = active {
                    let chart = result.tabs.get_mut(&id).unwrap().items.last_mut().unwrap();
                    if biff8 {
                        state.parse(tag, b, chart, &result.sources)?;
                    }
                    match tag {
                        0x1003 => chart["series"] = json!(chart["series"].as_u64().unwrap() + 1),
                        0x1017..=0x101b | 0x103e..=0x1040 => {
                            let kind = match tag {
                                0x1017 => "bar",
                                0x1018 => "line",
                                0x1019 => "pie",
                                0x101a => "area",
                                0x101b => "scatter",
                                0x103e => "radar",
                                0x103f => "surface",
                                _ => "radar_filled",
                            };
                            chart["types"].as_array_mut().unwrap().push(json!(kind));
                        }
                        0x1065 if b.len() >= 2 => cache = u16at(b),
                        0x203 if b.len() >= 14 => {
                            let number = f64::from_le_bytes(b[6..14].try_into()?);
                            chart["numbers"].as_array_mut().unwrap().push(json!([
                                cache,
                                u16at(b),
                                u16at(&b[2..]),
                                number
                            ]));
                        }
                        _ => (),
                    }
                }
            }
        }
        pos += 4 + size;
    }
    ensure!(depth == 0, "unterminated BIFF stream");
    Ok(result)
}

fn workbook<'a, R, M>(mut book: R, format: &str, mut info: Biff, mut merges: M) -> Result<Value>
where
    R: Reader<Cursor<&'a [u8]>>,
    R::Error: std::error::Error + Send + Sync + 'static,
    M: FnMut(&mut R, &str) -> Result<Vec<Dimensions>>,
{
    let mut sheets = vec![];
    for (id, meta) in book.sheets_metadata().to_vec().into_iter().enumerate() {
        let name = meta.name;
        let state = match meta.visible {
            SheetVisible::Visible => "visible",
            SheetVisible::Hidden => "hidden",
            SheetVisible::VeryHidden => "veryHidden",
        };
        let chart = info.tabs.remove(&id).unwrap_or_default();
        let mut page =
            json!({"name":name,"state":state,"charts":chart.items,"kind":format!("{:?}",meta.typ)});
        if chart.standalone {
            page["kind"] = json!("ChartSheet");
        } else {
            let (mut map, mut errors) =
                cells(book.worksheet_range(&name)?, book.worksheet_formula(&name)?);
            let ranges: Vec<_> = merges(&mut book, &name)?
                .iter()
                .map(|d| format!("{}:{}", addr(d.start), addr(d.end)))
                .collect();
            if format == "BIFF" {
                for (key, id) in chart.rich {
                    if let Some(cell) = map.get_mut(&key) {
                        cell["rich_string"] = json!(id);
                    }
                }
                chart.rules.write(&mut page);
                chart.printing.write(&mut page);
                chart.links.write(&mut page);
                chart.comments.write(&mut page);
                chart.pivots.write(&mut page);
                page["formula_groups"] = json!(chart.formulas.groups);
                for (key, meta) in chart.formulas.records {
                    let cell = map.entry(key.clone()).or_insert_with(|| json!({}));
                    if let Some(anchor) = meta["anchor"].as_str() {
                        if let Some(idx) = chart.formulas.arrays.get(anchor) {
                            cell["array_group"] = json!(idx);
                            let literal = &page["formula_groups"][*idx]["formula"];
                            if !literal.is_null() {
                                if !cell["formula_error"].is_null() {
                                    errors = errors.saturating_sub(1);
                                    cell.as_object_mut().unwrap().remove("formula_error");
                                }
                                if anchor == key {
                                    cell["formula"] = literal.clone();
                                } else {
                                    cell.as_object_mut().unwrap().remove("formula");
                                    cell["formula_anchor"] = json!(anchor);
                                }
                            }
                        }
                    }
                    let source = meta["anchor"].as_str().unwrap_or(&key);
                    let refs = chart.formulas.references.get(source);
                    cell["formula_info"] = meta;
                    if let Some(links) = refs {
                        refs::apply(cell, links, &info.sources);
                    }
                    if cell["formula"].is_null()
                        && cell["formula_error"].is_null()
                        && cell["formula_anchor"].is_null()
                    {
                        cell["formula_error"] = json!("missing expression");
                        errors += 1;
                    }
                }
                let mut blanks = BTreeMap::new();
                for (key, xf) in chart.styles {
                    if let Some(cell) = map.get_mut(&key) {
                        cell["style"] = json!(xf);
                    } else {
                        blanks.insert(key, xf);
                    }
                }
                page["blank_styles"] = json!(blanks);
                page["rows"] = json!(chart.rows);
                page["columns"] = json!(chart.columns);
                page["frozen"] = json!(chart.frozen);
                page["pane"] = json!(chart.split);
            }
            page["cells"] = json!(map);
            page["merges"] = json!(ranges);
            page["unsupported_formulas"] = json!(errors);
        }
        sheets.push(page);
    }
    ensure!(info.tabs.is_empty(), "unmapped chart sheets");
    let mut result = json!({"format":format,"sheets":sheets,"defined_names":book.defined_names()});
    if format == "BIFF" {
        // A cell XF already stores its formatting. Report linkage to the
        // parent separately to avoid replacing explicit saved values.
        let masks: Vec<_> = info
            .styles
            .iter()
            .map(|x| {
                if x["is_style"] == true {
                    x["attribute_mask"].as_u64()
                } else {
                    None
                }
            })
            .collect();
        for xf in &mut info.styles {
            if xf["is_style"] == false {
                let idx = xf["parent"].as_u64().unwrap_or_default() as usize;
                if let Some(Some(parent)) = masks.get(idx) {
                    let local = xf["attribute_mask"].as_u64().unwrap_or_default();
                    let linked: Vec<_> = [
                        "number_format",
                        "font",
                        "alignment",
                        "border",
                        "fill",
                        "protection",
                    ]
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, name)| ((local | *parent) & (1 << i) == 0).then_some(name))
                    .collect();
                    xf["linked_attributes"] = json!(linked);
                } else {
                    xf["unresolved_parent"] = json!(true);
                }
            }
        }
        result["rich_strings"] = json!(info.rich);
        if let Some(w) = info.rich_warning {
            result["rich_text_warning"] = json!(w);
        }
        result["palette"] = json!(info.palette);
        result["styles"] = json!(info.styles);
        result["fonts"] = json!(info.fonts);
        result["custom_formats"] = json!(info.formats);
    }
    Ok(result)
}

pub fn xls(data: &[u8], stream: &[u8]) -> Result<Value> {
    let charts = biff(stream)?;
    workbook(Xls::new(Cursor::new(data))?, "BIFF", charts, |b, n| {
        Ok(b.merge_cells_by_sheet_name(n)?)
    })
}
pub fn xlsx(data: &[u8]) -> Result<Value> {
    workbook(
        Xlsx::new(Cursor::new(data))?,
        "XLSX",
        Biff::default(),
        |b, n| Ok(b.merge_cells_by_sheet_name(n)?),
    )
}

#[test]
fn column_boundaries() {
    assert_eq!(addr((0, 25)), "Z1");
    assert_eq!(addr((4, 26)), "AA5");
    assert_eq!(addr((1, 16383)), "XFD2");
}

// XTI entries can point at an add-in, another workbook or a sheet range.
// Only emit a local A1 range when the source is provably one local tab.
#[derive(Default)]
struct Sources {
    books: Vec<bool>,
    external: Vec<Option<refs::External>>,
    xti: Vec<(u16, u16, u16)>,
    names: Vec<String>,
}

impl Sources {
    fn global(&mut self, tag: u16, b: &[u8], mut next: &[u8]) -> Result<()> {
        match tag {
            0x85 if b.len() >= 8 => self.names.push(string8(&b[7..], b[6] as usize)?),
            0x1ae => {
                let internal = b.len() == 4 && b[2..] == [1, 4];
                self.books.push(internal);
                self.external
                    .push(if internal { None } else { refs::external(b) });
            }
            0x17 if b.len() >= 2 => {
                let n = u16at(b) as usize;
                ensure!(
                    self.xti.len() + n <= 65536,
                    "too many chart reference entries"
                );
                // EXTERNSHEET is a flat array of six-byte references. A
                // CONTINUE may start partway through a reference. Never
                // consume another record type or shift unresolved indices.
                let mut data = std::borrow::Cow::Borrowed(&b[2..]);
                while data.len() < n * 6 && next.len() >= 4 && u16at(next) == 0x3c {
                    let end = 4 + u16at(&next[2..]) as usize;
                    let Some(part) = next.get(4..end).filter(|p| !p.is_empty()) else {
                        break;
                    };
                    let count = part.len().min(n * 6 - data.len());
                    data.to_mut().extend_from_slice(&part[..count]);
                    next = &next[end..];
                }
                for i in 0..n {
                    let triple = if let Some(t) = data.get(i * 6..6 + i * 6) {
                        (u16at(t), u16at(&t[2..]), u16at(&t[4..]))
                    } else {
                        (0xffff, 0xffff, 0xffff)
                    };
                    self.xti.push(triple);
                }
            }
            _ => (),
        }
        Ok(())
    }
    fn area(&self, t: &[u8]) -> Option<Value> {
        let (a, z) = match (*t.first()?, t.len()) {
            (0x3a | 0x5a | 0x7a, 7) => {
                let cell = (u16at(&t[3..]), u16at(&t[5..]));
                (cell, cell)
            }
            (0x3b | 0x5b | 0x7b, 11) => (
                (u16at(&t[3..]), u16at(&t[7..])),
                (u16at(&t[5..]), u16at(&t[9..])),
            ),
            _ => return None,
        };
        let &(book, first, last) = self.xti.get(u16at(&t[1..]) as usize)?;
        if first != last
            || !*self.books.get(book as usize)?
            || a.1 > 255
            || z.1 > 255
            || a.0 > z.0
            || a.1 > z.1
        {
            return None;
        }
        let name = self.names.get(first as usize)?;
        let cell = |p: (u16, u16)| addr((p.0 as u32, p.1 as u32));
        let range = if a == z {
            cell(a)
        } else {
            format!("{}:{}", cell(a), cell(z))
        };
        Some(json!({"source":"cells","sheet":name,"range":range}))
    }
}

#[test]
fn continued_sheet_references() {
    let mut src = Sources {
        names: vec!["公开".into(), "隐藏".into()],
        books: vec![true],
        ..Default::default()
    };
    let head = [2, 0, 0, 0, 0, 0, 0, 0, 0];
    let tail = [0x3c, 0, 2, 0, 0, 1, 0x3c, 0, 3, 0, 0, 1, 0];
    src.global(0x17, &head, &tail).unwrap();
    let mut cell = json!({"formula":"='隐藏'!A1","formula_info":{},"value":36});
    refs::apply(&mut cell, &[1], &src);
    let reference = &cell["formula_info"]["sheet_references"][0];
    assert_eq!(reference["first"], "隐藏");
    assert_eq!(cell["value"], 36);
    let mut interrupted = tail;
    interrupted[6] = 0x85;
    src.global(0x17, &head, &interrupted).unwrap();
    src.global(0x17, &head[..8], &tail[..12]).unwrap();
    assert_eq!(src.xti[2], (0, 0, 0));
    assert_eq!(src.xti[3], (0xffff, 0xffff, 0xffff));
    assert_eq!(src.xti[4], (0, 0, 0));
    assert_eq!(src.xti[5], (0xffff, 0xffff, 0xffff));
}

#[derive(Default)]
struct ChartState {
    depth: usize,
    series: Option<usize>,
    last: Option<&'static str>,
}
impl ChartState {
    fn parse(&mut self, tag: u16, b: &[u8], chart: &mut Value, src: &Sources) -> Result<()> {
        match tag {
            0x1003 if b.len() >= 8 => {
                self.series = Some(self.depth + 1);
                self.last = None;
                chart["series_data"]
                    .as_array_mut()
                    .context("series list")?
                    .push(json!({
                        "category_count":u16at(&b[4..]),"value_count":u16at(&b[6..])
                    }));
            }
            0x1033 => self.depth += 1,
            0x1034 => {
                if self.series == Some(self.depth) {
                    self.series = None;
                }
                self.depth = self.depth.checked_sub(1).context("unexpected chart End")?;
            }
            0x1051 if self.series == Some(self.depth) && b.len() >= 8 => {
                self.last = ["label", "values", "categories", "bubbles"]
                    .get(b[0] as usize)
                    .copied();
                if let Some(key) = self.last {
                    let tokens = b
                        .get(8..8 + u16at(&b[6..]) as usize)
                        .context("chart formula size")?;
                    let source = match b[1] {
                        0 => json!({"source":"automatic"}),
                        1 => json!({"source":"literal"}),
                        2 => src
                            .area(tokens)
                            .unwrap_or_else(|| json!({"source":"unresolved"})),
                        _ => json!({"source":"unresolved"}),
                    };
                    chart["series_data"]
                        .as_array_mut()
                        .and_then(|a| a.last_mut())
                        .context("series")?[key] = source;
                }
            }
            0x100d if self.series == Some(self.depth) && b.len() >= 4 => {
                if let Some(key) = self.last.take() {
                    let s = string8(&b[3..], b[2] as usize)?;
                    chart["series_data"]
                        .as_array_mut()
                        .and_then(|a| a.last_mut())
                        .context("series")?[key]["text"] = json!(s);
                }
            }
            _ => (),
        }
        Ok(())
    }
}

#[derive(Default)]
struct FormulaInfo {
    references: HashMap<String, Vec<u16>>,
    arrays: HashMap<String, usize>,
    records: BTreeMap<String, Value>,
    groups: Vec<Value>,
}
impl FormulaInfo {
    fn parse(&mut self, tag: u16, b: &[u8]) -> Result<()> {
        if tag == 6 {
            ensure!(b.len() >= 22, "short BIFF formula");
            let key = addr((u16at(b) as u32, u16at(&b[2..]) as u32));
            let flags = u16at(&b[14..]);
            let tokens = b
                .get(22..22 + u16at(&b[20..]) as usize)
                .context("short formula expression")?;
            let mut info = json!({"flags":flags,"shared":flags&8!=0,"always_calc":flags&1!=0});
            if tokens.len() == 5 && tokens[0] == 1 {
                info["anchor"] = json!(addr((
                    u16at(&tokens[1..]) as u32,
                    u16at(&tokens[3..]) as u32
                )));
            }
            if let Some(links) = refs::scan(tokens).filter(|x| !x.is_empty()) {
                self.references.insert(key.clone(), links);
            }
            self.records.insert(key, info);
        }
        if tag == 0x4bc || tag == 0x221 {
            ensure!(b.len() >= 8, "short formula group");
            let first = addr((u16at(b) as u32, b[4] as u32));
            let last = addr((u16at(&b[2..]) as u32, b[5] as u32));
            let mut g = json!({"kind":if tag==0x4bc{"shared"}else{"array"},"range":format!("{first}:{last}")});
            let start = if tag == 0x4bc { 10 } else { 14 };
            if b.len() >= start {
                let end = start + u16at(&b[start - 2..]) as usize;
                if let Some(links) = b
                    .get(start..end)
                    .and_then(refs::scan)
                    .filter(|x| !x.is_empty())
                {
                    self.references.insert(first.clone(), links);
                }
            }
            if tag == 0x4bc {
                g["uses"] = json!(b[7]);
            } else {
                self.arrays.insert(first.clone(), self.groups.len());
                g["anchor"] = json!(first);
                if b.len() >= 22 && u16at(&b[12..]) == 8 && matches!(b[14], 0x20 | 0x40 | 0x60) {
                    match arrays::constant(&b[22..]) {
                        Ok(expr) => g["formula"] = json!(expr),
                        Err(_) => g["details_partial"] = json!(true),
                    }
                }
            }
            self.groups.push(g);
        }
        Ok(())
    }
}
