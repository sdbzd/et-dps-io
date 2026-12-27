//! BIFF8 conditional formatting and data validation. Avoid evaluating formulas.
use super::{addr, string8, u16at};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

#[derive(Default)]
pub(super) struct Rules {
    groups: Vec<Value>,
    validations: Vec<Value>,
    current: Option<(usize, bool)>,
    extensions: usize,
    legacy_ids: std::collections::HashMap<u16, usize>,
}

const OPS: [&str; 8] = [
    "between",
    "notBetween",
    "equal",
    "notEqual",
    "greaterThan",
    "lessThan",
    "greaterThanOrEqual",
    "lessThanOrEqual",
];
const KINDS: [&str; 6] = [
    "cellIs",
    "expression",
    "colorScale",
    "dataBar",
    "filter",
    "iconSet",
];
const VALID: [&str; 8] = [
    "none",
    "whole",
    "decimal",
    "list",
    "date",
    "time",
    "textLength",
    "custom",
];

fn ranges(bytes: &[u8]) -> Result<Vec<String>> {
    ensure!(bytes.len() >= 2, "missing sqref");
    let n = u16at(bytes) as usize;
    let entries = bytes.get(2..2 + n * 8).context("short range list")?;
    let mut out = Vec::with_capacity(n);
    for b in entries.chunks_exact(8) {
        let first = (u16at(b), u16at(&b[4..]));
        let last = (u16at(&b[2..]), u16at(&b[6..]));
        ensure!(first.0 <= last.0 && first.1 <= last.1, "reversed range");
        let cell = |p: (u16, u16)| addr((p.0 as u32, p.1 as u32));
        out.push(if first == last {
            cell(first)
        } else {
            format!("{}:{}", cell(first), cell(last))
        });
    }
    Ok(out)
}

fn operand(b: &[u8]) -> Value {
    match (b.first().copied(), b.len()) {
        (Some(0x1e), 4) if b[3] == 0x13 => json!({"number":-(u16at(&b[1..]) as i32)}),
        (Some(0x1e), 3) => json!({"number":u16at(&b[1..])}),
        (Some(0x1f), 9) => json!({"number":f64::from_le_bytes(b[1..].try_into().unwrap())}),
        (Some(0x1d), 2) => json!({"boolean":b[1]!=0}),
        (Some(0x1c), 2) => {
            json!({"error":match b[1]{0=>"#NULL!",7=>"#DIV/0!",15=>"#VALUE!",23=>"#REF!",29=>"#NAME?",36=>"#NUM!",42=>"#N/A",_=>"#UNKNOWN!"}})
        }
        (Some(0x24 | 0x44 | 0x64), 5) => {
            let c = u16at(&b[3..]);
            json!({"cell":addr((u16at(&b[1..]) as u32,(c&255) as u32)),"relative_row":c&0x8000!=0,"relative_column":c&0x4000!=0})
        }
        (Some(0x17), n) if n >= 3 && n == 3 + (b[1] as usize) * (1 + (b[2] & 1) as usize) => {
            match string8(&b[2..], b[1] as usize) {
                Ok(s) => json!({"text":s}),
                Err(_) => json!({"unparsed_tokens":b}),
            }
        }
        _ => json!({"unparsed_tokens":b}),
    }
}

fn validation(mut b: &[u8]) -> Result<Value> {
    let flags = u32::from_le_bytes(b.get(..4).context("DV flags")?.try_into()?);
    b = &b[4..];
    let mut texts = Vec::new();
    for _ in 0..4 {
        ensure!(b.len() >= 3, "DV string");
        let n = u16at(b) as usize;
        let text = string8(&b[2..], n)?;
        texts.push(if text == "\0" { String::new() } else { text });
        b = &b[3 + n * (1 + (b[2] & 1) as usize)..];
    }
    let mut formulas = vec![];
    for _ in 0..2 {
        ensure!(b.len() >= 4, "DV expression length");
        let n = u16at(b) as usize;
        if n > 0 {
            formulas.push(operand(b.get(4..4 + n).context("short DV tokens")?));
        }
        b = &b[4 + n..];
    }
    let typ = (flags & 15) as usize;
    let op = if matches!(typ, 1 | 2 | 4 | 5 | 6) {
        OPS.get((flags >> 20 & 15) as usize)
    } else {
        None
    };
    Ok(
        json!({"type":VALID.get(typ),"operator":op,"ranges":ranges(b)?,"operands":formulas,
        "allow_blank":flags&0x100!=0,"show_input":flags&0x40000!=0,"show_error":flags&0x80000!=0,
        "prompt_title":texts[0],"error_title":texts[1],"prompt":texts[2],"error":texts[3]}),
    )
}

impl Rules {
    pub(super) fn read(&mut self, tag: u16, data: &[u8]) -> Result<()> {
        let modern = matches!(tag, 0x879 | 0x87a);
        let b = if modern {
            data.get(12..).context("CF12 header")?
        } else {
            data
        };
        match tag {
            0x1b0 | 0x879 => {
                let list = ranges(b.get(12..).context("short CF header")?)?;
                if !modern {
                    self.legacy_ids
                        .insert(u16at(&b[2..]) >> 1, self.groups.len());
                }
                self.current = Some((self.groups.len(), modern));
                self.groups.push(json!({"ranges":list,"expected":u16at(b),"rules":[],"version":if modern{12}else{8}}));
            }
            0x1b1 | 0x87a => {
                let (idx, v) = self.current.context("rule without CF header")?;
                ensure!(v == modern && b.len() >= 6, "bad CF rule");
                let mut operands = vec![];
                let n = u16at(&b[2..]) as usize;
                let m = u16at(&b[4..]) as usize;
                if !modern {
                    ensure!(6 + n + m <= b.len(), "CF expressions outside record");
                    let end = b.len() - m;
                    if n != 0 {
                        operands.push(operand(&b[end - n..end]));
                    }
                    if m != 0 {
                        operands.push(operand(&b[end..]));
                    }
                }
                let rule = json!({"type":KINDS.get(b[0].wrapping_sub(1) as usize),
                    "operator":OPS.get(b[1].wrapping_sub(1) as usize),
                    "operands":operands,"details_partial":modern});
                self.groups[idx]["rules"].as_array_mut().unwrap().push(rule);
            }
            0x87b => {
                self.extensions += 1;
                let flags = u32::from_le_bytes(data.get(12..16).context("short CFEx")?.try_into()?);
                if flags == 1 {
                    // CFEx can attach an additional CF12 to an earlier BIFF8 group.
                    let id = u16at(data.get(16..18).context("missing CFEx ID")?);
                    let idx = *self.legacy_ids.get(&id).context("unknown CFEx ID")?;
                    let expected = self.groups[idx]["expected"].as_u64().unwrap_or_default();
                    self.groups[idx]["expected"] = json!(expected + 1);
                    self.current = Some((idx, true));
                }
            }
            0x1be => self.validations.push(validation(b)?),
            _ => (),
        }
        Ok(())
    }

    pub(super) fn write(self, page: &mut Value) {
        page["conditional_formats"] = Value::Array(self.groups);
        page["validations"] = Value::Array(self.validations);
        page["cf_extension_records"] = json!(self.extensions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_records() {
        for tag in [0x1b0, 0x1b1, 0x879, 0x87a, 0x1be] {
            assert!(Rules::default().read(tag, &[1, 2]).is_err());
        }
        assert!(ranges(&[1, 0, 0, 0]).is_err());
    }
}
