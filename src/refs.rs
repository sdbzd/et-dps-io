//! Preserve BIFF sheet spans and external workbook identities. No files,
//! URLs, macros or formulas are opened or executed while decoding links.
use super::{string8, u16at, Sources};
use serde_json::{json, Value};

pub(super) struct External {
    name: String,
    sheets: Vec<String>,
}
fn take_string(raw: &mut &[u8]) -> Option<String> {
    let count = u16at(raw.get(..2)?) as usize;
    let width = 1 + (*raw.get(2)? & 1) as usize;
    let result = string8(&raw[2..], count).ok()?;
    *raw = raw.get(3 + count * width..)?;
    Some(result)
}
pub(super) fn external(data: &[u8]) -> Option<External> {
    let n = u16at(data.get(..2)?) as usize;
    let mut raw = &data[2..];
    let path = take_string(&mut raw)?;
    let file = path
        .rsplit(|c: char| c.is_control() || matches!(c, '/' | '\\'))
        .next()?
        .trim();
    if file.is_empty() || file.contains(['[', ']']) || file.len() > 1024 {
        return None;
    }
    let mut sheets = vec![];
    for _ in 0..n {
        sheets.push(take_string(&mut raw)?);
    }
    Some(External {
        name: file.to_owned(),
        sheets,
    })
}

// Step over whole RPN tokens. Bytes inside numbers, strings and jump
// offsets must never be interpreted as references.
pub(super) fn scan(mut t: &[u8]) -> Option<Vec<u16>> {
    let mut out = vec![];
    while !t.is_empty() {
        let op = match t[0] {
            v @ 0x40..=0x7d => (v & 31) | 0x20,
            v => v,
        };
        let len = match op {
            0x01 | 0x02 | 0x23 | 0x24 | 0x2a | 0x2c => 5,
            0x03..=0x16 => 1,
            0x17 => 3 + *t.get(1)? as usize * (1 + (*t.get(2)? & 1) as usize),
            0x19 if *t.get(1)? & 4 != 0 => 6 + 2 * u16at(t.get(2..4)?) as usize,
            0x19 | 0x22 => 4,
            0x1c | 0x1d => 2,
            0x1e | 0x21 | 0x29 | 0x2e | 0x2f => 3,
            0x1f | 0x25 | 0x2b | 0x2d => 9,
            0x20 => 8,
            0x26..=0x28 | 0x39 => 7,
            0x3a | 0x3b => {
                out.push(u16at(t.get(1..3)?));
                if op == 0x3a {
                    7
                } else {
                    11
                }
            }
            _ => return None,
        };
        t = t.get(len..)?;
    }
    Some(out)
}

fn quote(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

fn qualifier(s: &str) -> String {
    let plain = s.split(':').all(|name| {
        let bytes = name.as_bytes();
        let letters = bytes.iter().take_while(|c| c.is_ascii_alphabetic()).count();
        !name.is_empty()
            && bytes[0].is_ascii_alphabetic()
            && bytes
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
            && !(letters <= 3
                && letters < bytes.len()
                && bytes[letters..].iter().all(u8::is_ascii_digit))
    });
    if plain {
        s.to_owned()
    } else {
        quote(s)
    }
}

// The underlying decoder emits the first sheet as the entire qualifier.
// Match that exact name and preserve all other characters in the formula.
fn bind(formula: &str, links: &[u16], src: &Sources) -> Option<(String, Vec<Value>)> {
    let mut refs = vec![];
    let mut result = String::new();
    let mut cursor = 0;
    let mut in_text = false;
    let mut in_name = false;
    for (pos, c) in formula.char_indices() {
        match c {
            '"' if !in_name => in_text = !in_text,
            '\'' if !in_text => in_name = !in_name,
            '!' if !in_text && !in_name => {
                let prefix = &formula[cursor..pos];
                if [
                    "#REF", "#DIV/0", "#VALUE", "#NUM", "#NULL", "#SPILL", "#CALC",
                ]
                .iter()
                .any(|e| prefix.ends_with(e))
                {
                    continue;
                }
                let link = *links.get(refs.len())?;
                let &(book, a, b) = src.xti.get(link as usize)?;
                let old = src.names.get(a as usize)?;
                let quoted = quote(old);
                let start = prefix
                    .strip_suffix(&quoted)
                    .or_else(|| prefix.strip_suffix(old))?;
                if start.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | ']')) {
                    return None;
                }
                let external = !*src.books.get(book as usize)?;
                let (sheets, file) = if external {
                    let book = src.external.get(book as usize)?.as_ref()?;
                    (&book.sheets, Some(&book.name))
                } else {
                    (&src.names, None)
                };
                let first = sheets.get(a as usize)?;
                let last = sheets.get(b as usize)?;
                let mut label = match file {
                    Some(name) => format!("[{name}]{first}"),
                    None => first.clone(),
                };
                if a != b {
                    label.push(':');
                    label.push_str(last);
                }
                if a != b || external {
                    result.push_str(start);
                    result.push_str(&qualifier(&label));
                } else {
                    result.push_str(prefix);
                }
                result.push('!');
                refs.push(json!({"first":first,"last":last,"external":external,"book":file,"book_index":book,"xti":link}));
                cursor = pos + 1;
            }
            _ => (),
        }
    }
    if in_text || in_name || refs.len() != links.len() {
        return None;
    }
    result.push_str(&formula[cursor..]);
    Some((result, refs))
}

pub(super) fn apply(cell: &mut Value, links: &[u16], sources: &Sources) {
    if links.is_empty() {
        return;
    }
    let resolved = cell["formula"]
        .as_str()
        .and_then(|f| bind(f, links, sources));
    if let Some((expression, refs)) = resolved {
        cell["formula"] = json!(expression);
        cell["formula_info"]["sheet_references"] = Value::Array(refs);
    } else {
        cell["formula_info"]["unresolved_xti"] = json!(links);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literals_and_escaped_names() {
        let s = Sources {
            names: vec!["O'Brien!".into(), "End".into()],
            books: vec![true],
            xti: vec![(0, 0, 1)],
            ..Default::default()
        };
        let (expr, _) = bind("=IF(A1=\"Hey!\",'O''Brien!'!B3,0)", &[0], &s).unwrap();
        assert_eq!(expr, "=IF(A1=\"Hey!\",'O''Brien!:End'!B3,0)");
        assert!(bind("=Other!A1", &[0], &s).is_none());
    }
    #[test]
    fn token_boundaries() {
        let bytes = [0x17, 2, 0, 0x3a, 0x3b, 0x5a, 7, 0, 0, 0, 0, 0, 0x08];
        assert_eq!(scan(&bytes), Some(vec![7]));
        assert!(scan(&bytes[..10]).is_none());
    }
}
