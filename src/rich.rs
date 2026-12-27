//! PowerPoint text is indexed by UTF-16 units. StyleTextPropAtom contains
//! two independent sequences of runs, both including the final paragraph mark.
use super::{records, short, text, word, Record};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

pub(super) fn fonts(env: &[u8]) -> Result<Value> {
    let mut out = serde_json::Map::new();
    for group in records(env) {
        let group = group?;
        if group.tag != 2005 {
            continue;
        }
        for entry in records(group.data) {
            let entry = entry?;
            if entry.tag != 4023 || entry.data.len() < 68 {
                continue;
            }
            let b = entry.data;
            let face: Vec<_> = b[..64]
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]]))
                .take_while(|&x| x != 0)
                .collect();
            out.insert((entry.flags>>4).to_string(),json!({"name":String::from_utf16_lossy(&face),"charset":b[64],"pitch_family":b[67]}));
        }
    }
    Ok(Value::Object(out))
}

struct Cursor<'a>(&'a [u8]);
impl Cursor<'_> {
    fn u16(&mut self) -> Result<u16> {
        let v = short(self.0, 0)?;
        self.0 = &self.0[2..];
        Ok(v)
    }
    fn u32(&mut self) -> Result<u32> {
        let v = word(self.0, 0)?;
        self.0 = &self.0[4..];
        Ok(v)
    }
    fn color(&mut self) -> Result<Value> {
        let [r, g, b, index] = self.u32()?.to_le_bytes();
        Ok(match index {
            0xfe => json!({"rgb":format!("{r:02X}{g:02X}{b:02X}")}),
            0..=7 => json!({"scheme":index}),
            _ => json!({"index":index,"components":[r,g,b]}),
        })
    }
    fn paragraph(&mut self, run: &mut Value) -> Result<()> {
        run["level"] = json!(self.u16()?);
        let m = self.u32()?;
        run["mask"] = json!(m);
        if m & 15 != 0 {
            let flags = self.u16()?;
            run["bullet_flags"] = json!(flags);
            if m & 1 != 0 {
                run["bullet"] = json!(flags & 1 != 0);
            }
        }
        if m & 128 != 0 {
            run["bullet_char"] = json!(char::from_u32(self.u16()? as u32));
        }
        if m & 16 != 0 {
            run["bullet_font"] = json!(self.u16()?);
        }
        if m & 64 != 0 {
            run["bullet_size"] = json!(self.u16()? as i16);
        }
        if m & 32 != 0 {
            run["bullet_color"] = self.color()?;
        }
        for (bit, key) in [
            (11, "alignment"),
            (12, "line_spacing"),
            (13, "before"),
            (14, "after"),
            (8, "margin"),
            (10, "indent"),
            (15, "default_tab"),
        ] {
            if m & (1 << bit) != 0 {
                run[key] = json!(self.u16()? as i16);
            }
        }
        if m & (1 << 20) != 0 {
            let count = self.u16()? as usize;
            ensure!(count <= self.0.len() / 4, "short tab list");
            let mut stops = vec![];
            for _ in 0..count {
                stops.push(json!({"position":self.u16()? as i16,"type":self.u16()?}));
            }
            run["tabs"] = Value::Array(stops);
        }
        if m & 0x10000 != 0 {
            run["font_alignment"] = json!(self.u16()?);
        }
        if m & 0xe0000 != 0 {
            run["wrap_flags"] = json!(self.u16()?);
        }
        if m & 0x200000 != 0 {
            run["direction"] = json!(self.u16()?);
        }
        Ok(())
    }
    fn character(&mut self, run: &mut Value) -> Result<()> {
        let m = self.u32()?;
        run["mask"] = json!(m);
        if m & 0x3eb7 != 0 {
            let flags = self.u16()? as u32;
            run["flags"] = json!(flags);
            for (bit, name) in [
                (1, "bold"),
                (2, "italic"),
                (4, "underline"),
                (16, "shadow"),
                (512, "emboss"),
            ] {
                if m & bit != 0 {
                    run[name] = json!(flags & bit != 0);
                }
            }
        }
        for (bit, name) in [
            (16, "font"),
            (21, "east_asian_font"),
            (22, "ansi_font"),
            (23, "symbol_font"),
        ] {
            if m & (1 << bit) != 0 {
                run[name] = json!(self.u16()?);
            }
        }
        if m & 0x20000 != 0 {
            run["size_pt"] = json!(self.u16()? as i16);
        }
        if m & 0x40000 != 0 {
            run["color"] = self.color()?;
        }
        if m & 0x80000 != 0 {
            run["baseline"] = json!(self.u16()? as i16);
        }
        Ok(())
    }
    fn runs(&mut self, len: usize, paragraph: bool) -> Result<Value> {
        let mut start = 0;
        let mut items = vec![];
        while start <= len {
            ensure!(items.len() < 65536, "text run limit");
            let n = self.u32()? as usize;
            ensure!(n > 0 && n <= len + 1 - start, "text run outside block");
            let end = start + n;
            let mut run = json!({"start":start,"end":end.min(len),"terminal":end>len});
            if paragraph {
                self.paragraph(&mut run)?;
            } else {
                self.character(&mut run)?;
            }
            items.push(run);
            start = end;
        }
        Ok(Value::Array(items))
    }
}

fn styles(data: &[u8], block: &mut Value) -> Result<()> {
    let n = block["text"]
        .as_str()
        .unwrap_or_default()
        .encode_utf16()
        .count();
    let mut bytes = Cursor(data);
    block["paragraph_runs"] = bytes.runs(n, true)?;
    block["character_runs"] = bytes.runs(n, false)?;
    ensure!(bytes.0.is_empty(), "extra text style data");
    Ok(())
}

pub(super) fn consume(blocks: &mut Vec<Value>, r: Record) -> Result<()> {
    if r.tag == 3999 {
        blocks.push(json!({"type":word(r.data,0)?,"text":""}));
    } else if matches!(r.tag, 4000 | 4008) {
        if blocks.last().is_none_or(|b| b.get("encoding").is_some()) {
            blocks.push(json!({}));
        }
        let b = blocks.last_mut().unwrap();
        b["text"] = json!(text(r)?);
        b["encoding"] = json!(if r.tag == 4000 { "utf16" } else { "compressed" });
    } else if r.tag == 4001 {
        if let Some(b) = blocks.last_mut() {
            if let Err(e) = styles(r.data, b) {
                b["style_warning"] = json!(e.to_string());
            }
        }
    }
    Ok(())
}

pub(super) fn bind(page: &mut Value, budget: &mut usize) -> Result<()> {
    let outlines = page["outline_blocks"].take();
    for shape in page["shapes"].as_array_mut().context("shape list")? {
        let local = shape["text_blocks"].as_array();
        let content = if let Some(blocks) = local {
            blocks
                .iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\r")
        } else if let Some(index) = shape["outline_index"].as_u64() {
            let Some(body) = outlines[index as usize]["text"].as_str() else {
                shape["unresolved_text"] = json!(true);
                continue;
            };
            ensure!(body.len() <= *budget, "outline text limit");
            body.to_owned()
        } else {
            continue;
        };
        *budget = budget.checked_sub(content.len()).context("text limit")?;
        shape["text"] = json!(content);
    }
    page["outline_blocks"] = outlines;
    Ok(())
}

#[test]
fn truncated_style_preserves_text() {
    let mut b = json!({"text":"字"});
    for d in [&[0u8; 20][..], &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1][..]] {
        assert!(styles(d, &mut b).is_err());
        assert_eq!(b["text"], "字");
    }
}
