//! MS-PPT 2.6.7–10, 2.9.59 and 2.10. Keep destinations in a document
//! table. An action refers to the table by ID, never opening a destination.
use super::{parse, records, text, word, Record};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Catalog {
    pub targets: BTreeMap<u32, Value>,
    pub warnings: usize,
    count: usize,
    order: Vec<u32>,
    numbers: BTreeMap<u32, usize>,
}

fn destination(data: &[u8]) -> Result<(u32, Value)> {
    let mut entries = records(data);
    let first = entries.next().context("missing hyperlink id")??;
    ensure!(first.tag == 4051 && first.data.len() == 4, "hyperlink id");
    let id = word(first.data, 0)?;
    ensure!(id != 0, "zero hyperlink id");
    let mut item = json!({});
    for entry in entries {
        let r = entry?;
        if r.tag != 4026 {
            continue;
        }
        let key = match r.flags >> 4 {
            0 => "display",
            1 => "target",
            3 => "location",
            _ => continue,
        };
        ensure!(
            item[key].is_null() && r.data.len() <= 131072,
            "hyperlink field"
        );
        item[key] = json!(text(r)?);
    }
    Ok((id, item))
}

impl Catalog {
    fn charge(&mut self) -> Result<()> {
        self.count += 1;
        ensure!(self.count <= 65_536, "hyperlink record limit");
        Ok(())
    }

    pub fn read(document: &[u8]) -> Result<Self> {
        let mut table = Self::default();
        let mut budget = 16 * 1024 * 1024usize;
        for group in records(document) {
            let group = group?;
            // Index only presentation slides in the current document revision.
            // Master and notes IDs are independent, and file offsets are not page order.
            if group.tag == 4080 && group.flags >> 4 == 0 {
                for entry in records(group.data) {
                    let entry = entry?;
                    if entry.tag == 1011 {
                        let id = word(entry.data, 12)?;
                        table.order.push(id);
                        ensure!(
                            table.numbers.insert(id, table.order.len()).is_none(),
                            "duplicate slide id"
                        );
                    }
                }
            }
            if group.tag != 1033 {
                continue;
            }
            for entry in records(group.data) {
                let Ok(entry) = entry else {
                    table.warnings += 1;
                    break;
                };
                if entry.tag != 4055 {
                    continue;
                }
                table.charge()?;
                budget = budget
                    .checked_sub(entry.data.len())
                    .context("hyperlink data limit")?;
                match destination(entry.data) {
                    Ok((id, dest)) => {
                        if table.targets.insert(id, dest).is_some() {
                            // Never choose between different objects with the same ID.
                            table.targets.insert(id, json!({"ambiguous":true}));
                            table.warnings += 1;
                        }
                    }
                    Err(_) => table.warnings += 1,
                }
            }
        }
        Ok(table)
    }

    // PowerPoint stores "SlideID,SlideIndex,SlideTitle" in LocationAtom.
    // POI also writes this tuple in the target slot. Interpret it only for
    // LT_SlideNumber, never as an external presentation's subaddress.
    fn slide(&self, id: u32) -> Option<(u32, usize)> {
        let dest = self.targets.get(&id)?;
        let location = dest["location"].as_str().unwrap_or_default();
        let target = dest["target"].as_str().unwrap_or_default();
        let tuple = match (location, target) {
            ("", s) | (s, "") => s,
            _ => return None,
        };
        // The optional title may be large or contain commas. Bound the work
        // per action even if many text ranges share this destination.
        let prefix = &tuple.as_bytes()[..tuple.len().min(64)];
        let mut fields = prefix.splitn(3, |b| *b == b',');
        let first = fields.next()?.trim_ascii();
        let second = fields.next()?.trim_ascii();
        fields.next()?;
        if !first.is_empty() && first != b"0" {
            let slide_id = std::str::from_utf8(first).ok()?.parse::<u32>().ok()?;
            // A deleted slide must not silently jump to its replacement.
            return Some((slide_id, *self.numbers.get(&slide_id)?));
        }
        let number = std::str::from_utf8(second).ok()?.parse::<usize>().ok()?;
        Some((*self.order.get(number.checked_sub(1)?)?, number))
    }

    fn action(&mut self, record: Record) -> Result<Option<Value>> {
        self.charge()?;
        let Ok(atom) = parse(record.data, 0) else {
            self.warnings += 1;
            return Ok(None);
        };
        let b = atom.data;
        let instance = record.flags >> 4;
        if instance > 1 || atom.tag != 4083 || b.len() != 16 {
            self.warnings += 1;
            return Ok(None);
        }
        let action = match b[8] {
            3 => "jump",
            4 => "hyperlink",
            7 => "custom_show",
            // A macro or program may contain a stale reference. Ignore it.
            _ => return Ok(None),
        };
        let trigger = if instance == 0 { "click" } else { "hover" };
        let mut link = json!({"trigger":trigger,"action":action,"link_type":b[12]});
        let id = word(b, 4)?;
        // A relative jump can retain a stale ID after editing its action.
        if b[8] == 4 && id != 0 {
            link["id"] = json!(id);
            if self
                .targets
                .get(&id)
                .is_none_or(|item| item["ambiguous"] == true)
            {
                self.warnings += 1;
                link["unresolved"] = json!(true);
            } else if b[12] == 7 {
                if let Some((slide_id, number)) = self.slide(id) {
                    link["slide_id"] = json!(slide_id);
                    link["slide_number"] = json!(number);
                } else {
                    self.warnings += 1;
                    link["unresolved"] = json!(true);
                }
            }
        } else if b[8] == 4 {
            self.warnings += 1;
            link["unresolved"] = json!(true);
        }
        if b[8] == 3 {
            let jump = match b[10] {
                0 => "none",
                1 => "next",
                2 => "previous",
                3 => "first",
                4 => "last",
                5 => "last_viewed",
                6 => "end_show",
                _ => "unknown",
            };
            link["jump"] = json!(jump);
            link["jump_code"] = json!(b[10]);
        }
        if b[8] == 7 {
            link["return"] = json!(b[11] & 4 != 0);
            if let Ok(name) = parse(record.data, 24) {
                if name.tag == 4026 && name.data.len() <= 65536 {
                    if let Ok(s) = text(name) {
                        link["show"] = json!(s);
                    }
                }
            }
        }
        Ok(Some(link))
    }

    pub fn shape(&mut self, shape: &mut Value, data: &[u8]) -> Result<()> {
        for item in records(data) {
            let Ok(item) = item else {
                self.warnings += 1;
                break;
            };
            if item.tag == 4082 {
                if let Some(link) = self.action(item)? {
                    append(shape, link);
                }
            }
        }
        Ok(())
    }

    pub fn text(&mut self, blocks: &mut [Value], r: Record, next: Option<Record>) -> Result<()> {
        let Some(mut link) = self.action(r)? else {
            return Ok(());
        };
        let Some(block) = blocks.last_mut() else {
            self.warnings += 1;
            return Ok(());
        };
        let len = match block["utf16_len"].as_u64() {
            Some(n) => n as usize,
            None => {
                let n = block["text"]
                    .as_str()
                    .unwrap_or_default()
                    .encode_utf16()
                    .count();
                block["utf16_len"] = json!(n);
                n
            }
        };
        // Only pair the immediately following range for this same trigger.
        if let Some(range) =
            next.filter(|a| a.tag == 4063 && a.flags >> 4 == r.flags >> 4 && a.data.len() == 8)
        {
            let start = word(range.data, 0)? as usize;
            let end = word(range.data, 4)? as usize;
            if start < len && start < end && end <= len + 1 {
                link["start"] = json!(start);
                link["end"] = json!(end.min(len));
                if end > len {
                    link["terminal"] = json!(true);
                }
            }
        }
        if link["start"].is_null() {
            link["unresolved_range"] = json!(true);
            self.warnings += 1;
        }
        append(block, link);
        Ok(())
    }
}

fn append(object: &mut Value, link: Value) {
    if object["hyperlinks"].is_null() {
        object["hyperlinks"] = json!([]);
    }
    object["hyperlinks"].as_array_mut().unwrap().push(link);
}

// Notes are otherwise flattened into a plain string list. Keep just linked
// blocks with their source identity, so offsets are local to the given text.
pub(super) fn notes(slide: &mut Value, n: &mut Value) {
    let mut groups = vec![];
    for (i, block) in n["outline_blocks"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        if block["hyperlinks"].is_array() {
            groups.push(
                json!({"outline_index":i,"text":block["text"],"hyperlinks":block["hyperlinks"]}),
            );
        }
    }
    for shape in n["shapes"].as_array().unwrap() {
        if shape["hyperlinks"].is_array() {
            groups.push(json!({"shape_id":shape["id"],"hyperlinks":shape["hyperlinks"]}));
        }
        if let Some(blocks) = shape["text_blocks"].as_array() {
            for (i, block) in blocks.iter().enumerate() {
                if block["hyperlinks"].is_array() {
                    groups.push(json!({"shape_id":shape["id"],"block_index":i,"text":block["text"],"hyperlinks":block["hyperlinks"]}));
                }
            }
        }
    }
    if !groups.is_empty() {
        slide["notes_hyperlinks"] = Value::Array(groups);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(flags: u16, kind: u16, body: &[u8]) -> Vec<u8> {
        let mut b = flags.to_le_bytes().to_vec();
        b.extend(kind.to_le_bytes());
        b.extend((body.len() as u32).to_le_bytes());
        b.extend(body);
        b
    }
    fn info(hover: bool, action: u8, jump: u8, id: u32) -> Vec<u8> {
        let mut b = [0; 16];
        b[4..8].copy_from_slice(&id.to_le_bytes());
        b[8] = action;
        b[10] = jump;
        b[12] = 7;
        rec(if hover { 31 } else { 15 }, 4082, &rec(0, 4083, &b))
    }

    fn pages(instance: u16, ids: &[u32]) -> Vec<u8> {
        let mut records = vec![];
        for id in ids {
            let mut atom = [0; 20];
            atom[12..16].copy_from_slice(&id.to_le_bytes());
            records.extend(rec(0, 1011, &atom));
        }
        rec((instance << 4) | 15, 4080, &records)
    }

    #[test]
    fn jump_and_hover_in_shape() {
        let location: Vec<u8> = "257,2,目录"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let external = [rec(0, 4051, &21u32.to_le_bytes()), rec(48, 4026, &location)].concat();
        let doc = [
            rec(15, 1033, &rec(15, 4055, &external)),
            pages(1, &[257]),
            pages(0, &[257, 256]),
            pages(2, &[257]),
        ]
        .concat();
        let mut table = Catalog::read(&doc).unwrap();
        let client = [
            info(false, 3, 2, 21),
            info(true, 4, 0, 21),
            info(false, 1, 0, 21),
            info(true, 2, 0, 21),
        ]
        .concat();
        let shape = [rec(0, 0xf00a, &[0; 8]), rec(0, 0xf011, &client)].concat();
        let mut drawing = super::super::Drawing {
            texts: Vec::new(),
            shapes: Vec::new(),
            links: &mut table,
        };
        super::super::drawing(&shape, 0, &mut drawing, &[], None, false).unwrap();
        let actions = drawing.shapes[0]["hyperlinks"].as_array().unwrap();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0]["jump"], "previous");
        assert!(actions[0].get("id").is_none());
        assert_eq!(actions[1]["trigger"], "hover");
        assert_eq!(actions[1]["id"], 21);
        assert_eq!(actions[1]["slide_id"], 257);
        assert_eq!(actions[1]["slide_number"], 1);
        assert_eq!(table.targets[&21]["location"], "257,2,目录");
        assert_eq!(table.warnings, 0);
    }

    #[test]
    fn internal_slide_tuples_and_stale_destinations() {
        let mut table = Catalog::read(&pages(0, &[315, 256])).unwrap();
        table
            .targets
            .insert(1, json!({"target":"315,2,Title,with,commas"}));
        table.targets.insert(2, json!({"location":",2,"}));
        table.targets.insert(3, json!({"location":"999,1,deleted"}));
        table
            .targets
            .insert(4, json!({"target":"other.ppt","location":"315,1,title"}));
        table.targets.insert(5, json!({"location":",0,"}));
        let mut shape = json!({});
        for id in 1..=5 {
            table.shape(&mut shape, &info(false, 4, 0, id)).unwrap();
        }
        let actions = shape["hyperlinks"].as_array().unwrap();
        assert_eq!(actions[0]["slide_number"], 1);
        assert_eq!(actions[1]["slide_id"], 256);
        for action in &actions[2..] {
            assert_eq!(action["unresolved"], true);
            assert!(action.get("slide_number").is_none());
        }
        assert_eq!(table.warnings, 3);
    }

    #[test]
    fn range_must_match_trigger_and_text() {
        let mut table = Catalog::default();
        let mut blocks = [json!({"text":"𠮟A"})];
        let hover = info(true, 4, 0, 99);
        let action = parse(&hover, 0).unwrap();
        for (flags, end) in [(0, 3u32), (16, 9), (16, 3)] {
            let range = rec(
                flags,
                4063,
                &[2u32.to_le_bytes(), end.to_le_bytes()].concat(),
            );
            table
                .text(&mut blocks, action, Some(parse(&range, 0).unwrap()))
                .unwrap();
        }
        let a = &blocks[0]["hyperlinks"];
        assert_eq!(a[0]["unresolved_range"], true);
        assert_eq!(a[1]["unresolved_range"], true);
        assert_eq!(a[2]["unresolved"], true);
        assert_eq!(a[2]["start"], 2);
        assert_eq!(a[2]["end"], 3);
    }

    #[test]
    fn ambiguous_id_and_truncated_data() {
        let dest = rec(15, 4055, &rec(0, 4051, &8u32.to_le_bytes()));
        let mut table = Catalog::read(&rec(15, 1033, &dest.repeat(2))).unwrap();
        let mut shape = json!({});
        table.shape(&mut shape, &info(false, 4, 0, 8)).unwrap();
        table.shape(&mut shape, &rec(15, 4082, &[0; 7])).unwrap();
        assert_eq!(shape["hyperlinks"][0]["unresolved"], true);
        assert_eq!(table.warnings, 3);
        table.count = 65_536;
        assert!(table.shape(&mut shape, &info(false, 4, 0, 8)).is_err());
    }
}
