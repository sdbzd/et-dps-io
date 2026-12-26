use anyhow::{ensure, Context, Result};
use calamine::{Data, Dimensions, Range, Reader, SheetVisible, Xls, Xlsx};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;

fn addr((r, mut c): (u32, u32)) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (c % 26) as u8) as char);
        if c < 26 {break}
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
        Data::DateTime(d) => json!({"serial":d.as_f64(),"datetime":d.as_datetime().map(|t|format!("{t:?}"))}),
        Data::Error(e) => json!({"error":e.to_string()}),
        Data::Empty => Value::Null,
    }
}

fn cells(values: Range<Data>, formulas: Range<String>) -> (BTreeMap<String,Value>,usize) {
    let mut out = BTreeMap::new();
    let (r,c) = values.start().unwrap_or_default();
    for (i,j,v) in values.used_cells() {
        out.insert(addr((r+i as u32,c+j as u32)), json!({"value":value(v)}));
    }
    let mut unsupported = 0;
    let (r,c) = formulas.start().unwrap_or_default();
    for (i,j,f) in formulas.used_cells() {
        let item = out.entry(addr((r+i as u32,c+j as u32))).or_insert_with(||json!({}));
        if f.starts_with("Unrecognised formula") {
            item["formula_error"] = json!(f);
            unsupported += 1;
        } else {
            item["formula"] = json!(format!("={}",f.trim_start_matches('=')));
        }
    }
    (out,unsupported)
}

#[derive(Default)]
struct Charts {
    standalone: bool,
    items: Vec<Value>,
}

// Some WPS presets advertise a worksheet in BoundSheet8 but use a chart BOF.
// Bind by offset, and keep all chart caches separate from worksheet cells.
fn chart_map(data: &[u8]) -> Result<HashMap<usize,Charts>> {
    let mut offsets = HashMap::new();
    let mut result = HashMap::<usize,Charts>::new();
    let mut pos = 0;
    let mut depth = 0usize;
    let mut sheet = None;
    let mut active = None;
    let mut cache = 0u16;
    while pos+4 <= data.len() {
        let u16at = |x:&[u8]| u16::from_le_bytes([x[0],x[1]]);
        let tag = u16at(&data[pos..]);
        let size = u16at(&data[pos+2..]) as usize;
        if tag == 0 && size == 0 && depth == 0 {break}
        let b = data.get(pos+4..pos+4+size).context("truncated BIFF record")?;
        match tag {
            0x85 if depth == 1 && sheet.is_none() && b.len() >= 6 => {
                let id = offsets.len();
                offsets.insert(u32::from_le_bytes(b[..4].try_into()?) as usize,id);
            }
            0x809 | 0x409 | 0x209 | 9 if b.len()>=4 => {
                if depth == 0 {sheet = offsets.get(&pos).copied();}
                depth += 1;
                if let Some(id) = sheet.filter(|_|u16at(&b[2..])==0x20) {
                    let entry = result.entry(id).or_default();
                    entry.standalone |= depth == 1;
                    entry.items.push(json!({"types":[],"series":0,"numbers":[]}));
                    active = Some((id,depth));
                    cache = 0;
                }
            }
            10 => {
                if active.is_some_and(|(_,d)|d==depth) {active=None;}
                depth = depth.checked_sub(1).context("unexpected BIFF EOF")?;
                if depth==0 {sheet=None;}
            }
            _ => if let Some((id,_))=active {
                let chart = result.get_mut(&id).unwrap().items.last_mut().unwrap();
                match tag {
                    0x1003 => chart["series"] = json!(chart["series"].as_u64().unwrap()+1),
                    0x1017..=0x101b | 0x103e..=0x1040 => {
                        let kind = match tag {
                            0x1017=>"bar",0x1018=>"line",0x1019=>"pie",0x101a=>"area",
                            0x101b=>"scatter",0x103e=>"radar",0x103f=>"surface",_=>"radar_filled"
                        };
                        chart["types"].as_array_mut().unwrap().push(json!(kind));
                    }
                    0x1065 if b.len()>=2 => cache=u16at(b),
                    0x203 if b.len()>=14 => {
                        let number=f64::from_le_bytes(b[6..14].try_into()?);
                        chart["numbers"].as_array_mut().unwrap().push(json!([cache,u16at(b),u16at(&b[2..]),number]));
                    }
                    _=>()
                }
            }
        }
        pos += 4+size;
    }
    ensure!(depth==0, "unterminated BIFF stream");
    Ok(result)
}

fn workbook<'a, R, M>(mut book: R, format: &str, mut charts: HashMap<usize,Charts>, mut merges: M) -> Result<Value>
where R: Reader<Cursor<&'a [u8]>>, R::Error: std::error::Error + Send + Sync + 'static,
      M: FnMut(&mut R,&str) -> Result<Vec<Dimensions>> {
    let mut sheets = vec![];
    for (id,meta) in book.sheets_metadata().to_vec().into_iter().enumerate() {
        let name = meta.name;
        let state = match meta.visible { SheetVisible::Visible=>"visible", SheetVisible::Hidden=>"hidden", SheetVisible::VeryHidden=>"veryHidden" };
        let chart = charts.remove(&id).unwrap_or_default();
        let mut page=json!({"name":name,"state":state,"charts":chart.items,"kind":format!("{:?}",meta.typ)});
        if chart.standalone {
            page["kind"]=json!("ChartSheet");
        } else {
            let (map,errors) = cells(book.worksheet_range(&name)?,book.worksheet_formula(&name)?);
            let ranges:Vec<_> = merges(&mut book,&name)?.iter().map(|d|format!("{}:{}",addr(d.start),addr(d.end))).collect();
            page["cells"]=json!(map);
            page["merges"]=json!(ranges);
            page["unsupported_formulas"]=json!(errors);
        }
        sheets.push(page);
    }
    ensure!(charts.is_empty(), "unmapped chart sheets");
    Ok(json!({"format":format,"sheets":sheets,"defined_names":book.defined_names()}))
}

pub fn xls(data:&[u8],stream:&[u8])->Result<Value>{
    let charts=chart_map(stream)?;
    workbook(Xls::new(Cursor::new(data))?,"BIFF",charts,|b,n|Ok(b.merge_cells_by_sheet_name(n)?))
}
pub fn xlsx(data:&[u8])->Result<Value>{
    workbook(Xlsx::new(Cursor::new(data))?,"XLSX",HashMap::new(),|b,n|Ok(b.merge_cells_by_sheet_name(n)?))
}

#[test]
fn column_boundaries(){
    assert_eq!(addr((0,25)),"Z1");
    assert_eq!(addr((4,26)),"AA5");
    assert_eq!(addr((1,16383)),"XFD2");
}
