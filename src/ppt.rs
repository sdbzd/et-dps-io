//! MS-PPT current revision. Never scan arbitrary byte sequences for text.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn word(d: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        d.get(at..at + 4).context("short DWORD")?.try_into()?,
    ))
}
fn short(d: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        d.get(at..at + 2).context("short WORD")?.try_into()?,
    ))
}

#[derive(Clone, Copy)]
struct Record<'a> {
    flags: u16,
    tag: u16,
    data: &'a [u8],
}

fn parse(d: &[u8], at: usize) -> Result<Record<'_>> {
    let h = d.get(at..).context("bad object offset")?;
    let size = word(h, 4)? as usize;
    let data = h
        .get(8..)
        .and_then(|x| x.get(..size))
        .context("truncated record")?;
    Ok(Record {
        flags: short(h, 0)?,
        tag: short(h, 2)?,
        data,
    })
}

fn expect(d: &[u8], at: usize, tag: u16) -> Result<&[u8]> {
    let r = parse(d, at)?;
    ensure!(r.tag == tag, "record {} at {} expected {}", r.tag, at, tag);
    Ok(r.data)
}

fn records(mut data: &[u8]) -> impl Iterator<Item = Result<Record<'_>>> {
    std::iter::from_fn(move || {
        if data.is_empty() {
            return None;
        }
        let item = parse(data, 0);
        data = match &item {
            Ok(r) => &data[8 + r.data.len()..],
            Err(_) => &[],
        };
        Some(item)
    })
}

fn directory(data: &[u8], current: &[u8]) -> Result<(HashMap<u32, usize>, u32)> {
    let user = expect(current, 0, 4086)?;
    ensure!(word(user, 4)? == 0xe391c05f, "encrypted or invalid user");
    let mut at = word(user, 8)? as usize;
    let mut root = None;
    let mut seen = HashSet::new();
    let mut map = HashMap::new();
    let mut budget = 1_000_000usize;
    loop {
        ensure!(
            seen.len() < 4096 && seen.insert(at),
            "cyclic or excessive edits"
        );
        let edit = expect(data, at, 4085)?;
        root.get_or_insert(word(edit, 16)?);
        let mut entries = expect(data, word(edit, 12)? as usize, 6002)?;
        while !entries.is_empty() {
            let bits = word(entries, 0)?;
            let count = bits >> 20;
            ensure!(count > 0, "empty persist entry");
            budget = budget.checked_sub(count as usize).context("object limit")?;
            entries = &entries[4..];
            for n in 0..count {
                let offset = word(entries, 0)? as usize;
                map.entry((bits & 0xfffff) + n).or_insert(offset);
                entries = &entries[4..];
            }
        }
        at = word(edit, 8)? as usize;
        if at == 0 {
            return Ok((map, root.context("missing root")?));
        }
    }
}

fn text(r: Record) -> Result<String> {
    if r.tag == 4008 {
        return Ok(r.data.iter().map(|&x| char::from(x)).collect());
    }
    ensure!(r.data.len() % 2 == 0, "odd UTF-16 length");
    Ok(String::from_utf16(
        &r.data
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>(),
    )?)
}

#[derive(Default)]
struct Drawing {
    texts: Vec<String>,
    shapes: Vec<Value>,
}

// Preserve both native anchor variants. Child positions are in group coordinates.
fn drawing(d: &[u8], depth: usize, out: &mut Drawing) -> Result<()> {
    ensure!(depth <= 40, "record nesting limit");
    let mut shape = None;
    for r in records(d) {
        let r = r?;
        let b = r.data;
        match r.tag {
            4000 | 4008 => out.texts.push(text(r)?),
            0xf00a => {
                ensure!(out.shapes.len() < 200_000, "shape limit");
                shape = Some(json!({"id":word(b,0)?,"type":r.flags>>4,"flags":word(b,4)?}));
            }
            0xf010 | 0xf00f => {
                if let Some(ref mut s) = shape {
                    let mut coords = Vec::new();
                    if b.len() == 8 {
                        for i in [0, 2, 4, 6] {
                            coords.push(short(b, i)? as i16 as i32);
                        }
                    } else if b.len() == 16 {
                        for i in [0, 4, 8, 12] {
                            coords.push(word(b, i)? as i32);
                        }
                    }
                    if !coords.is_empty() {
                        s[if r.tag == 0xf00f {
                            "child_anchor"
                        } else {
                            "client_anchor"
                        }] = json!(coords);
                    }
                }
            }
            _ if r.flags & 15 == 15 || r.tag == 0xf00d => {
                let start = out.texts.len();
                drawing(b, depth + 1, out)?;
                if r.tag == 0xf00d {
                    if let Some(ref mut s) = shape {
                        s["drawing_range"] = json!([start, out.texts.len()]);
                        for inner in records(b) {
                            let a = inner?;
                            if a.tag == 3998 {
                                s["outline_index"] = json!(word(a.data, 0)?);
                            }
                        }
                    }
                }
            }
            _ => (),
        }
    }
    if let Some(s) = shape {
        out.shapes.push(s);
    }
    Ok(())
}

pub fn read(data: &[u8], current: &[u8]) -> Result<Value> {
    let (offsets, root) = directory(data, current)?;
    let offset = |id: &u32| {
        offsets
            .get(id)
            .copied()
            .context("missing persist reference")
    };
    let document = expect(data, offset(&root)?, 1000)?;
    let mut size = None;
    let mut groups: [Vec<Value>; 3] = Default::default();
    let mut ids = HashSet::new();
    let mut used = HashSet::new();
    let mut budget = 128 * 1024 * 1024usize;
    for record in records(document) {
        let r = record?;
        if r.tag == 1001 {
            size = Some([word(r.data, 0)?, word(r.data, 4)?]);
        }
        let group = (r.flags >> 4) as usize;
        if r.tag != 4080 || group > 2 {
            continue;
        }
        let pages = &mut groups[group];
        for entry in records(r.data) {
            let e = entry?;
            if e.tag == 1011 {
                let id = word(e.data, 12)?;
                let pos = offset(&word(e.data, 0)?)?;
                ensure!(
                    ids.insert((group, id)) && used.insert(pos),
                    "duplicate page"
                );
                let slide = parse(data, pos)?;
                ensure!(
                    matches!(
                        (group, slide.tag),
                        (0, 1006) | (1, 1016) | (1, 1006) | (2, 1008)
                    ),
                    "invalid page type"
                );
                budget = budget.checked_sub(slide.data.len()).context("page limit")?;
                let mut d = Drawing::default();
                drawing(slide.data, 0, &mut d)?;
                let mut page = json!({"id":id,"outline":[],"drawing":d.texts,"shapes":d.shapes});
                for atom in records(slide.data) {
                    let a = atom?;
                    if a.tag == 1007 && group != 2 {
                        page["layout"] = json!(word(a.data, 0)?);
                        page["master_id"] = json!(word(a.data, 12)?);
                        page["notes_id"] = json!(word(a.data, 16)?);
                    }
                    if a.tag == 1009 && group == 2 {
                        page["owner"] = json!(word(a.data, 0)?);
                    }
                }
                ensure!(
                    page[if group == 2 { "owner" } else { "layout" }].is_number(),
                    "missing page atom"
                );
                pages.push(page);
            } else if matches!(e.tag, 4000 | 4008) {
                let page = pages.last_mut().context("unowned outline text")?;
                page["outline"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(text(e)?));
            }
        }
    }
    let [mut slides, masters, notes] = groups;
    let mut by_id = HashMap::new();
    for n in notes {
        by_id.insert(n["id"].as_u64().unwrap(), n);
    }
    for slide in &mut slides {
        let id = slide["notes_id"].as_u64().context("missing notes id")?;
        let mut content = vec![];
        if id != 0 {
            let mut n = by_id.remove(&id).context("missing notes")?;
            ensure!(n["owner"] == slide["id"], "wrong notes owner");
            for key in ["outline", "drawing"] {
                content.append(n[key].as_array_mut().unwrap());
            }
        }
        slide["notes"] = Value::Array(content);
    }
    Ok(
        json!({"format":"PPT","slides":slides,"masters":masters,"size_master_units":size.context("missing size")?}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_and_oversize() {
        assert!(parse(&[0; 7], 0).is_err());
        assert!(parse(&[0xff; 8], 0).is_err());
    }
    #[test]
    fn text_kinds() {
        assert_eq!(
            text(Record {
                flags: 0,
                tag: 4000,
                data: &[0x2d, 0x4e]
            })
            .unwrap(),
            "中"
        );
        assert_eq!(
            text(Record {
                flags: 0,
                tag: 4008,
                data: &[0xe9]
            })
            .unwrap(),
            "é"
        );
        assert!(text(Record {
            flags: 0,
            tag: 4000,
            data: &[1]
        })
        .is_err());
    }
}

// Report offsets within the Pictures stream. Type codes describe the wrapper,
// which can disagree with the encoded image (notably GIF in a PNG record).
pub fn pictures(data: &[u8]) -> Result<Value> {
    let mut images = vec![];
    let mut offset = 0;
    for entry in records(data) {
        let r = entry?;
        let declared = match r.tag {
            0xf01a => "emf",
            0xf01b => "wmf",
            0xf01c => "pict",
            0xf01d | 0xf02a => "jpeg",
            0xf01e => "png",
            0xf01f => "dib",
            0xf029 => "tiff",
            _ => "unknown",
        };
        let prefix = if matches!(r.tag, 0xf01d | 0xf01e | 0xf01f | 0xf029 | 0xf02a) {
            if r.flags >> 4 & 1 == 1 {
                33
            } else {
                17
            }
        } else {
            0
        };
        let raw = r.data.get(prefix..).context("short picture")?;
        let encoding = if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if raw.starts_with(&[0xff, 0xd8, 0xff]) {
            "jpeg"
        } else if raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a") {
            "gif"
        } else {
            declared
        };
        let mut image = json!({"declared":declared,"encoding":encoding,"record_offset":offset,"record_size":r.data.len()+8});
        if prefix > 0 {
            image["payload_offset"] = json!(offset + 8 + prefix);
            image["payload_size"] = json!(raw.len());
        }
        images.push(image);
        offset += 8 + r.data.len();
    }
    Ok(Value::Array(images))
}
