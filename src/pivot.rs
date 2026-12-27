//! BIFF8 PivotTable views use a zero-based index into the SXStreamID records.
//! The physical stream name is the hexadecimal ID, not this index.
use super::{addr, string8, u16at};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Cursor;

fn word(b: &[u8], i: usize) -> Result<u16> {
    Ok(u16at(b.get(i..i + 2).context("short pivot field")?))
}
fn label(b: &[u8], i: usize) -> Result<Option<String>> {
    let n = word(b, i)?;
    if n == 0xffff {
        return Ok(None);
    }
    if n == 0 {
        return Ok(Some(String::new()));
    }
    Ok(Some(string8(&b[i + 2..], n as usize)?))
}
fn area(b: &[u8], short: bool) -> Result<String> {
    let (l, r) = if short {
        ensure!(b.len() >= 6, "short pivot source");
        (b[4] as u32, b[5] as u32)
    } else {
        (word(b, 4)? as u32, word(b, 6)? as u32)
    };
    let a = addr((word(b, 0)? as u32, l));
    let z = addr((word(b, 2)? as u32, r));
    Ok(format!("{a}:{z}"))
}

#[derive(Default)]
pub(super) struct Sources(Vec<(u16, Value)>);
impl Sources {
    pub(super) fn read(&mut self, tag: u16, b: &[u8]) -> Result<()> {
        if tag == 0xd5 {
            self.0.push((word(b, 0)?, json!({})));
        } else if let Some((_, s)) = self.0.last_mut() {
            if tag == 0xe3 {
                s["source_type"] = json!(word(b, 0)?);
            }
            if tag == 0x51 && s["source_type"] == 1 {
                s["range"] = json!(area(b, true)?);
                if let Some(name) = label(b, 6)? {
                    if let Some(local) = name.strip_prefix('\u{2}') {
                        s["sheet"] = json!(local.trim_end_matches('\0'));
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Views {
    tables: Vec<Value>,
    next_rows: bool,
}
impl Views {
    pub(super) fn read(&mut self, tag: u16, b: &[u8], sources: &Sources) -> Result<()> {
        if tag == 0xb0 {
            let index = word(b, 14)? as usize;
            let mut table = json!({"range":area(b,false)?,"cache_id":index,
                "rows":[],"columns":[],"filters":[],"values":[],"fields":[],
                "field_count":word(b,22)?,"row_grand":word(b,36)?&1!=0,"column_grand":word(b,36)?&2!=0});
            let n = word(b, 40)? as usize;
            if n > 0 {
                table["name"] = json!(string8(b.get(44..).context("pivot name")?, n)?);
            }
            self.next_rows = word(b, 24)? > 0;
            if let Some((id, source)) = sources.0.get(index) {
                table["cache_part"] = json!(format!("/_SX_DB_CUR/{id:04X}"));
                table["source"] = source.clone();
            } else {
                table["unresolved_cache"] = json!(true);
            }
            self.tables.push(table);
            return Ok(());
        }
        let Some(v) = self.tables.last_mut() else {
            return Ok(());
        };
        match tag {
            0xb1 => {
                let axis = word(b, 0)?;
                v["fields"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"axis_flags":axis,
                    "data":axis&8!=0,"label":label(b,8)?,"hidden_items":[]}));
            }
            0xb2 if word(b, 2)? & 1 != 0 && word(b, 0)? == 0 => {
                if let Some(f) = v["fields"].as_array_mut().unwrap().last_mut() {
                    f["hidden_items"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(word(b, 4)?));
                }
            }
            0xb4 => {
                ensure!(b.len() % 2 == 0, "pivot axis");
                let items: Vec<_> = b
                    .chunks_exact(2)
                    .map(|d| json!({"field":u16at(d) as i16}))
                    .collect();
                v[if self.next_rows { "rows" } else { "columns" }] = Value::Array(items);
                self.next_rows = false;
            }
            0xb6 => {
                ensure!(b.len() % 6 == 0, "pivot filter");
                for d in b.chunks_exact(6) {
                    let item = word(d, 2)?;
                    v["filters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"field":u16at(d),"item":(item!=0x7ffd).then_some(item)}));
                }
            }
            0xc5 => {
                let agg = [
                    "sum",
                    "count",
                    "average",
                    "max",
                    "min",
                    "product",
                    "countNums",
                    "stdDev",
                    "stdDevp",
                    "var",
                    "varp",
                ];
                v["values"].as_array_mut().unwrap().push(json!({"field":word(b,0)?,
                    "label":label(b,12)?,"aggregate":agg.get(word(b,2)? as usize),"show_as":word(b,4)?}));
            }
            _ => (),
        }
        Ok(())
    }
    pub(super) fn write(self, sheet: &mut Value) {
        sheet["pivot_tables"] = Value::Array(self.tables);
    }
}

fn item(tag: u16, b: &[u8]) -> Result<Value> {
    Ok(match tag {
        0xc9 => json!({"type":"n","value":f64::from_le_bytes(b.try_into()?)}),
        0xca => json!({"type":"b","value":word(b,0)?!=0}),
        0xcb => json!({"type":"e","code":word(b,0)?}),
        0xcc => json!({"type":"n","value":word(b,0)? as i16}),
        0xcd => json!({"type":"s","value":label(b,0)?}),
        0xce => {
            ensure!(b.len() == 8, "cache date");
            json!({"type":"d","value":format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",word(b,0)?,word(b,2)?,b[4],b[5],b[6],b[7])})
        }
        0xcf => json!({"type":"m"}),
        _ => bail!("unexpected cache value"),
    })
}

fn pop<'a>(data: &mut &'a [u8]) -> Result<(u16, &'a [u8])> {
    let tag = word(data, 0)?;
    let end = 4 + word(data, 2)? as usize;
    let b = data.get(4..end).context("truncated pivot cache")?;
    *data = &data[end..];
    Ok((tag, b))
}

fn cache(mut data: &[u8], id: u16) -> Result<Value> {
    let (tag, head) = pop(&mut data)?;
    ensure!(tag == 0xc6 && word(head, 4)? == id, "cache identity");
    let count = u32::from_le_bytes(head[..4].try_into()?) as usize;
    let source_count = word(head, 10)? as usize;
    let total = word(head, 12)? as usize;
    ensure!(source_count <= total && total <= 16384, "cache field count");
    let mut fields = Vec::new();
    let mut widths = Vec::new();
    let mut budget = 500_000usize;
    for i in 0..total {
        let mut next = pop(&mut data)?;
        if i == 0 && next.0 == 0x122 {
            next = pop(&mut data)?;
        }
        ensure!(next.0 == 0xc7, "unsupported pivot field block");
        let b = next.1;
        let flags = word(b, 0)?;
        ensure!(flags & 0x8010 == 0, "range or calculated field");
        let mut field = json!({"name":label(b,14)?});
        if flags & 8 != 0 {
            field["parent"] = json!(word(b, 2)?);
        }
        if word(data, 0)? == 0x1bb {
            pop(&mut data)?;
        }
        let shared = word(b, 12)? as usize;
        let grouped = word(b, 8)? as usize;
        budget = budget
            .checked_sub(shared + grouped)
            .context("cache item limit")?;
        for (key, len) in [("groups", grouped), ("items", shared)] {
            let mut values = Vec::new();
            for _ in 0..len {
                let (tag, raw) = pop(&mut data)?;
                values.push(item(tag, raw)?);
            }
            if key == "groups" && len > 0 {
                field["base"] = json!(word(b, 4)?);
                if word(data, 0)? == 0xd9 {
                    let (_, map) = pop(&mut data)?;
                    ensure!(map.len() == 2 * word(b, 10)? as usize, "group index length");
                    let ids: Vec<_> = map.chunks_exact(2).map(u16at).collect();
                    ensure!(ids.iter().all(|&v| (v as usize) < len), "group index");
                    field["group_map"] = json!(ids);
                }
            }
            field[key] = Value::Array(values);
        }
        if i < source_count {
            widths.push(if flags & 1 == 0 {
                0
            } else if flags & 0x200 != 0 {
                2
            } else {
                1
            });
        }
        fields.push(field);
    }
    let mut rows = Vec::new();
    let width: usize = widths.iter().sum();
    if word(head, 6)? & 1 != 0 {
        ensure!(
            source_count > 0 && count <= budget / source_count,
            "cache row limit"
        );
        for _ in 0..count {
            let mut indices: &[u8] = &[];
            if width > 0 {
                let (tag, b) = pop(&mut data)?;
                ensure!(tag == 0xc8 && b.len() == width, "cache row indices");
                indices = b;
            }
            let mut row = Vec::new();
            for (i, &n) in widths.iter().enumerate() {
                if n == 0 {
                    let (tag, b) = pop(&mut data)?;
                    row.push(item(tag, b)?);
                } else {
                    let idx = if n == 1 {
                        indices[0] as usize
                    } else {
                        u16at(indices) as usize
                    };
                    indices = &indices[n..];
                    ensure!(fields[i]["items"].get(idx).is_some(), "cache item index");
                    row.push(json!({"shared_index":idx}));
                }
            }
            rows.push(row);
        }
    }
    ensure!(pop(&mut data)?.0 == 10, "missing cache end");
    Ok(json!({"fields":fields,"records":rows,"record_count":count,"stored":word(head,6)?&1!=0}))
}

pub(crate) fn attach(cfb: &mut cfb::CompoundFile<Cursor<&[u8]>>, doc: &mut Value) -> Result<()> {
    let mut caches = BTreeMap::new();
    for sheet in doc["sheets"].as_array().context("sheets")? {
        for table in sheet["pivot_tables"].as_array().into_iter().flatten() {
            let Some(path) = table["cache_part"].as_str() else {
                continue;
            };
            if caches.contains_key(path) {
                continue;
            }
            let id = u16::from_str_radix(path.rsplit('/').next().context("cache part")?, 16)?;
            let data = crate::stream(cfb, path).and_then(|raw| cache(&raw, id));
            let value = data.unwrap_or_else(|e| json!({"partial":true,"reason":e.to_string()}));
            caches.insert(path.to_string(), value);
        }
    }
    doc["pivot_caches"] = json!(caches);
    Ok(())
}

#[test]
fn short_cache_records() {
    for size in 0..32 {
        let mut b = vec![0u8; size];
        if size > 4 {
            b[..4].copy_from_slice(&[0xc6, 0, 16, 0]);
        }
        assert!(cache(&b, 1).is_err());
    }
}
