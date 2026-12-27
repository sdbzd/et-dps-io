//! BIFF8 NoteSh identifies the note Obj within this sheet. A TxO belongs
//! to its preceding object, not to the next NOTE record in file order.
use super::{addr, string8, u16at};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Notes {
    pending: Option<u16>,
    objects: HashMap<u16, Option<String>>,
    cells: Vec<(String, u16, Value)>,
    warnings: usize,
}

// Text and formatting occupy separate CONTINUE chains. Count UTF-16
// units, allowing a new encoding flag at every text boundary.
fn text(b: &[u8], mut next: &[u8]) -> Option<String> {
    if b.len() < 18 {
        return None;
    }
    let n = u16at(&b[10..]) as usize;
    let mut units = Vec::<u16>::new();
    while units.len() < n {
        let header = next.get(..4)?;
        if u16at(header) != 0x3c {
            return None;
        }
        let end = 4 + u16at(&header[2..]) as usize;
        let (&flags, raw) = next.get(4..end)?.split_first()?;
        let width = 1 + (flags & 1) as usize;
        if raw.is_empty() || raw.len() % width != 0 || raw.len() / width > n - units.len() {
            return None;
        }
        if width == 1 {
            units.extend(raw.iter().map(|&v| u16::from(v)));
        } else {
            units.extend(raw.chunks_exact(2).map(u16at));
        }
        next = &next[end..];
    }
    String::from_utf16(&units).ok()
}

impl Notes {
    pub(super) fn read(&mut self, tag: u16, b: &[u8], next: &[u8]) {
        match tag {
            0x5d => {
                self.pending = None;
                if b.len() >= 22
                    && u16at(b) == 0x15
                    && u16at(&b[2..]) == 0x12
                    && u16at(&b[4..]) == 0x19
                {
                    let id = u16at(&b[6..]);
                    // Duplicate IDs are ambiguous. Neither text can be trusted.
                    if self.objects.insert(id, None).is_none() {
                        self.pending = Some(id);
                    }
                }
            }
            0x1b6 => {
                if let Some(id) = self.pending.take() {
                    self.objects.insert(id, text(b, next));
                }
            }
            // MSODRAWING fragments can separate an Obj from its TxO.
            0xec | 0x3c => (),
            0x1c => {
                self.pending = None;
                if b.len() < 8 || u16at(&b[2..]) > 255 || self.cells.len() >= 65536 {
                    self.warnings += 1;
                    return;
                }
                let key = addr((u16at(b).into(), u16at(&b[2..]).into()));
                let id = u16at(&b[6..]);
                let mut item = json!({"object_id":id,"visible":b[4]&2!=0});
                if let Some(author) = b
                    .get(8..10)
                    .and_then(|n| string8(&b[10..], u16at(n) as usize).ok())
                {
                    item["author"] = json!(author);
                } else {
                    item["partial"] = json!(true);
                }
                self.cells.push((key, id, item));
            }
            _ => self.pending = None,
        }
    }

    pub(super) fn write(mut self, sheet: &mut Value) {
        let mut frequencies = HashMap::new();
        for (_, id, _) in &self.cells {
            *frequencies.entry(*id).or_insert(0usize) += 1;
        }
        let mut items = serde_json::Map::new();
        for (key, id, mut item) in self.cells {
            match self.objects.remove(&id) {
                Some(Some(s)) if frequencies[&id] == 1 => item["text"] = Value::String(s),
                _ => item["partial"] = json!(true),
            }
            if item["partial"] == true {
                self.warnings += 1;
            }
            if let Some(old) = items.get_mut(&key) {
                *old = json!({"partial":true});
                self.warnings += 1;
            } else {
                items.insert(key, item);
            }
        }
        self.warnings += self.objects.len();
        if !items.is_empty() {
            sheet["comments"] = Value::Object(items);
        }
        if self.warnings > 0 {
            sheet["comment_warnings"] = json!(self.warnings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_width_across_continuations() {
        let mut b = [0; 18];
        b[10] = 4;
        let data = [
            0x3c, 0, 2, 0, 0, b'A', 0x3c, 0, 7, 0, 1, 0x2d, 0x4e, 0x3d, 0xd8, 0x00, 0xde, 0x3c, 0,
            1, 0, 5,
        ];
        assert_eq!(text(&b, &data).unwrap(), "A中😀");
        for end in 0..17 {
            assert!(text(&b, &data[..end]).is_none());
        }
        b[10] = 2;
        assert!(text(&b, &data).is_none());
    }

    #[test]
    fn do_not_steal_another_objects_text() {
        let mut notes = Notes::default();
        let mut b = [0; 22];
        b[0] = 0x15;
        b[2] = 0x12;
        b[4] = 0x19;
        b[6] = 3;
        notes.read(0x5d, &b, &[]);
        b[4] = 6;
        b[6] = 4;
        notes.read(0x5d, &b, &[]);
        let mut txo = [0; 18];
        txo[10] = 1;
        notes.read(0x1b6, &txo, &[0x3c, 0, 2, 0, 0, b'A']);
        notes.read(0x1c, &[0, 0, 0, 0, 2, 0, 3, 0, 1, 0, 0, b'B'], &[]);
        let mut sheet = json!({});
        notes.write(&mut sheet);
        let note = &sheet["comments"]["A1"];
        assert_eq!(note["author"], "B");
        assert_eq!(note["visible"], true);
        assert_eq!(note["partial"], true);
        assert!(note.get("text").is_none());
        assert_eq!(sheet["comment_warnings"], 1);
    }
}
