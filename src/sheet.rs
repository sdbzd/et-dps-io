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
    tabs: HashMap<usize, Tab>,
    fonts: Vec<Value>,
    styles: Vec<Value>,
    formats: BTreeMap<u16, String>,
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
            0xe0 if b.len() >= 20 => {
                let border = u16at(&b[10..]);
                let fill = u16at(&b[18..]);
                self.styles
                    .push(json!({"font":u16at(b),"number_format":u16at(&b[2..]),
                    "parent":u16at(&b[4..])>>4,"horizontal":b[6]&7,"vertical":(b[6]>>4)&7,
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
                result.tabs.entry(id).or_default().layout(tag, b)?;
            } else {
                result.global(tag, b)?;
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
                        .push(json!({"types":[],"series":0,"numbers":[]}));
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
            let (mut map, errors) =
                cells(book.worksheet_range(&name)?, book.worksheet_formula(&name)?);
            let ranges: Vec<_> = merges(&mut book, &name)?
                .iter()
                .map(|d| format!("{}:{}", addr(d.start), addr(d.end)))
                .collect();
            if format == "BIFF" {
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
