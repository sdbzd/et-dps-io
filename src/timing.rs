//! PPT slide metadata and the Office 2002+ animation tree. Keep the parent
//! index of each time node. A node is not equivalent to one displayed effect.
use super::{records, short, word, Record};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub(super) fn transition(data: &[u8]) -> Result<Value> {
    ensure!(data.len() >= 16, "short SlideShowSlideInfoAtom");
    let flags = short(data, 10)?;
    let advance = (flags & 0x400 != 0).then(|| word(data, 0)).transpose()?;
    Ok(
        json!({"effect":data[9],"direction":data[8],"speed":data[12],
        "advance_on_click":flags&1!=0,"advance_ms":advance,"hidden":flags&4!=0,
        "sound_enabled":flags&0x10!=0,"sound_id":word(data,4)?,"loop_sound":flags&0x40!=0,"stop_sound":flags&0x100!=0}),
    )
}

fn behavior(r: Record, node: &mut Value, depth: usize) -> Result<()> {
    ensure!(depth < 32, "behavior depth limit");
    for atom in records(r.data) {
        let atom = atom?;
        let b = atom.data;
        match atom.tag {
            0x2afb if b.len() >= 12 && word(b, 4)? == 1 => {
                node["shape_id"] = json!(word(b, 8)?);
                node["target_type"] = json!(word(b, 0)?);
            }
            0xf142 if r.tag == 0xf12d && b.first() == Some(&3) && b.len() % 2 == 1 => {
                let units = b[1..]
                    .chunks_exact(2)
                    .map(|x| u16::from_le_bytes([x[0], x[1]]))
                    .take_while(|x| *x != 0)
                    .collect::<Vec<_>>();
                node["filter"] = json!(String::from_utf16(&units)?);
            }
            _ if atom.flags & 15 == 15 => behavior(atom, node, depth + 1)?,
            _ => (),
        }
    }
    Ok(())
}

fn walk(bytes: &[u8], out: &mut Vec<Value>, parent: Option<usize>, depth: usize) -> Result<()> {
    ensure!(depth <= 48 && out.len() < 100_000, "timing tree limit");
    let i = out.len();
    out.push(json!({"parent":parent,"conditions":[]}));
    for entry in records(bytes) {
        let r = entry?;
        let b = r.data;
        match r.tag {
            0xf127 => {
                let flags = word(b, 28)?;
                out[i]["node_type"] = json!(if flags & 8 == 0 { 0 } else { word(b, 8)? });
                if flags & 16 != 0 {
                    out[i]["duration_ms"] = json!(word(b, 24)? as i32);
                }
                if flags & 1 != 0 {
                    out[i]["fill"] = json!(word(b, 12)?);
                }
                if flags & 2 != 0 {
                    out[i]["restart"] = json!(word(b, 4)?);
                }
            }
            0xf144 => walk(b, out, Some(i), depth + 1)?,
            0xf125 => {
                for item in records(b) {
                    let item = item?;
                    if item.tag == 0xf128 {
                        let data = item.data;
                        out[i]["conditions"]
                            .as_array_mut()
                            .context("time conditions")?
                            .push(json!({
                                "instance":r.flags>>4,"trigger":word(data,0)?,"event":word(data,4)?,
                                "id":word(data,8)?,"delay_ms":word(data,12)? as i32
                            }));
                    }
                }
            }
            0xf12b..=0xf132 => {
                out[i]["behavior"] = json!(
                    [
                        "animate", "color", "effect", "motion", "rotation", "scale", "set",
                        "command"
                    ][(r.tag - 0xf12b) as usize]
                );
                behavior(r, &mut out[i], 0)?;
            }
            _ => (),
        }
    }
    Ok(())
}

pub(super) fn timeline(bytes: &[u8], page: &Value) -> Result<Value> {
    let mut out = vec![];
    for tag in records(bytes) {
        let tag = tag?;
        if tag.tag != 5002 {
            continue;
        }
        let mut is_ppt10 = false;
        for rec in records(tag.data) {
            let rec = rec?;
            if rec.tag == 4026 {
                is_ppt10 = rec.data == b"_\0_\0_\0P\0P\0T\x001\x000\0";
            } else if rec.tag == 5003 && is_ppt10 {
                for item in records(rec.data) {
                    let root = item?;
                    if root.tag == 0xf144 {
                        walk(root.data, &mut out, None, 0)?;
                    }
                }
            }
        }
    }
    let ids: HashSet<_> = page["shapes"]
        .as_array()
        .context("shape list")?
        .iter()
        .filter_map(|s| s["id"].as_u64())
        .collect();
    for n in &mut out {
        if let Some(id) = n["shape_id"].as_u64() {
            n["target_found"] = json!(ids.contains(&id));
        }
    }
    Ok(Value::Array(out))
}

pub(super) fn resolve(slides: &mut [Value], masters: &[Value]) -> Result<()> {
    let index: HashMap<u64, &Value> = masters
        .iter()
        .filter_map(|m| Some((m["id"].as_u64()?, m)))
        .collect();
    for page in slides {
        let mut id = page["master_id"].as_u64().unwrap_or_default();
        let mut chain = vec![];
        let mut seen = HashSet::new();
        while id != 0 {
            ensure!(
                seen.insert(id) && chain.len() < 64,
                "master cycle or depth limit"
            );
            let Some(master) = index.get(&id) else {
                page["unresolved_master"] = json!(id);
                break;
            };
            chain.push(id);
            id = master["master_id"].as_u64().unwrap_or_default();
        }
        page["master_chain"] = json!(chain);
    }
    Ok(())
}

#[test]
fn manual_and_hidden() {
    let mut data = [0u8; 16];
    data[10] = 5;
    data[0] = 99;
    let v = transition(&data).unwrap();
    assert_eq!(v["hidden"], true);
    assert!(v["advance_ms"].is_null());
    assert!(transition(&data[..10]).is_err());
}
#[test]
fn cycle() {
    assert!(resolve(
        &mut [json!({"master_id":7})],
        &[json!({"id":7,"master_id":7})]
    )
    .is_err());
}
