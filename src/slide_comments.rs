//! Slide annotations are separate from shape text and speaker notes.
//! Decode only the current slide's records and relationships.
use super::{records, short, text, word};
use crate::pptx::{child, is, paragraphs, relationship_id, xml, Zip};
use anyhow::{ensure, Context, Result};
use roxmltree::{Document, Node};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const MODERN: &str = "http://schemas.microsoft.com/office/powerpoint/2018/8/main";
type Links = HashMap<String, (String, String)>;

fn warning(page: &mut Value, message: &str) {
    if page["comment_warnings"].is_null() {
        page["comment_warnings"] = json!([]);
    }
    if let Some(w) = page["comment_warnings"].as_array_mut() {
        if w.len() < 16 && !w.iter().any(|x| x == message) {
            w.push(json!(message));
        }
    }
}

// RT_Comment10Atom uses a little-endian Windows SYSTEMTIME without a
// timezone offset. Keep malformed time fields separate from valid text.
fn stamp(data: &[u8]) -> Option<String> {
    let field = |i| short(data, i).ok();
    let (y, m, d) = (field(4)?, field(6)?, field(10)?);
    let (h, min, s, ms) = (field(12)?, field(14)?, field(16)?, field(18)?);
    let max = match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if y == 0 || d == 0 || d > max || h > 23 || min > 59 || s > 59 || ms > 999 {
        return None;
    }
    Some(format!(
        "{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}.{ms:03}"
    ))
}

fn decode(data: &[u8]) -> Result<Value> {
    let mut c = json!({"format":"binary"});
    for rec in records(data) {
        let r = rec?;
        match r.tag {
            4026 => {
                let k = match r.flags >> 4 {
                    0 => "author",
                    1 => "text",
                    2 => "initials",
                    _ => continue,
                };
                ensure!(
                    c[k].is_null() && r.data.len() <= 1_048_576,
                    "bad comment text"
                );
                c[k] = json!(text(r)?);
            }
            12001 => {
                let b = r.data;
                ensure!(b.len() == 28 && c["index"].is_null(), "bad comment atom");
                c["index"] = json!(word(b, 0)?);
                c["position"] = json!([word(b, 20)? as i32, word(b, 24)? as i32]);
                c["created"] = json!(stamp(b));
            }
            _ => (),
        }
    }
    ensure!(c["text"].is_string(), "missing comment text");
    if c["author"].is_null() || c["index"].is_null() || c["created"].is_null() {
        c["partial"] = json!(true);
    }
    Ok(c)
}

pub(super) fn binary(tags: &[u8], page: &mut Value, remaining: &mut usize) -> Result<()> {
    for tag in records(tags) {
        let tag = tag?;
        if tag.tag != 5002 {
            continue;
        }
        let mut name_matches = false;
        for record in records(tag.data) {
            let r = record?;
            if r.tag == 4026 {
                name_matches = r.data == b"_\0_\0_\0P\0P\0T\x001\x000\0";
            } else if r.tag == 5003 && name_matches {
                for entry in records(r.data) {
                    let item = entry?;
                    if item.tag != 12000 {
                        continue;
                    }
                    if *remaining == 0 {
                        warning(page, "comment count limit");
                        return Ok(());
                    }
                    *remaining -= 1;
                    match decode(item.data) {
                        Ok(c) => page["comments"].as_array_mut().context("comments")?.push(c),
                        Err(_) => warning(page, "invalid binary comment"),
                    }
                }
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Authors {
    // Duplicate IDs are ambiguous, and therefore never map to the first author.
    by_id: HashMap<String, Option<(String, String)>>,
}

fn by_kind<'a>(refs: &'a Links, kind: &str) -> Result<Option<&'a str>> {
    let mut paths = refs.values().filter(|(k, _)| k == kind);
    let path = paths.next().map(|x| x.1.as_str());
    ensure!(paths.next().is_none(), "ambiguous comment part");
    Ok(path)
}

fn valid_root(root: Node, name: &str, modern: bool) -> bool {
    is(root, name)
        && if modern {
            root.tag_name().namespace() == Some(MODERN)
        } else {
            matches!(
                root.tag_name().namespace(),
                Some(
                    "http://schemas.openxmlformats.org/presentationml/2006/main"
                        | "http://purl.oclc.org/ooxml/presentationml/main"
                )
            )
        }
}

fn authors(zip: &mut Zip, budget: &mut u64, refs: &Links, modern: bool) -> Result<Authors> {
    let mut authors = Authors::default();
    let kind = if modern {
        "modernAuthors"
    } else {
        "commentAuthors"
    };
    let Some(path) = by_kind(refs, kind)? else {
        return Ok(authors);
    };
    let raw = xml(zip, path, budget)?;
    let doc = Document::parse(&raw)?;
    let root = doc.root_element();
    let (list, element) = if modern {
        ("authorLst", "author")
    } else {
        ("cmAuthorLst", "cmAuthor")
    };
    ensure!(valid_root(root, list, modern), "bad author table");
    for n in root
        .children()
        .filter(|n| is(*n, element) && n.tag_name().namespace() == root.tag_name().namespace())
    {
        let Some(id) = n.attribute("id") else {
            continue;
        };
        ensure!(authors.by_id.len() < 65536, "author count limit");
        let value = n.attribute("name").map(|name| {
            (
                name.to_string(),
                n.attribute("initials").unwrap_or_default().to_string(),
            )
        });
        authors
            .by_id
            .entry(id.to_owned())
            .and_modify(|entry| *entry = None)
            .or_insert(value);
    }
    Ok(authors)
}

pub(crate) struct Comments {
    legacy: Authors,
    modern: Authors,
    remaining: usize,
    author_bytes: usize,
    budget: u64,
}

impl Comments {
    pub(crate) fn new(zip: &mut Zip, refs: &Links) -> Self {
        // Do not let optional annotations exhaust the core slide XML budget.
        let mut budget = 16 * 1024 * 1024;
        let legacy = authors(zip, &mut budget, refs, false).unwrap_or_default();
        let modern = authors(zip, &mut budget, refs, true).unwrap_or_default();
        Self {
            legacy,
            modern,
            budget,
            remaining: 65536,
            author_bytes: 8 * 1024 * 1024,
        }
    }

    fn message(&mut self, n: Node, modern: bool) -> Result<Value> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .context("comment count limit")?;
        let mut c = if modern {
            json!({"format":"modern","id":n.attribute("id"),"created":n.attribute("created"),
                "status":n.attribute("status").unwrap_or("active"),
                "text":child(n,"txBody").map(paragraphs).unwrap_or_default()})
        } else {
            let body = child(n, "text").context("comment text")?;
            let message: String = body
                .children()
                .filter(|x| x.is_text())
                .filter_map(|x| x.text())
                .collect();
            json!({"format":"legacy","index":n.attribute("idx").and_then(|s|s.parse::<u32>().ok()),
                "created":n.attribute("dt"),"text":message})
        };
        let authors = if modern { &self.modern } else { &self.legacy };
        let who = n.attribute("authorId");
        c["author_id"] = json!(who);
        if let Some(Some((name, initials))) = who.and_then(|id| authors.by_id.get(id)) {
            if let Some(left) = self.author_bytes.checked_sub(name.len() + initials.len()) {
                self.author_bytes = left;
                c["author"] = json!(name);
                c["initials"] = json!(initials);
            }
        }
        if c["author"].is_null() {
            c["unresolved_author"] = json!(true);
        }
        if let Some(pos) = child(n, "pos") {
            let number = |key: &str| pos.attribute(key).and_then(|s| s.parse::<i64>().ok());
            if let (Some(x), Some(y)) = (number("x"), number("y")) {
                c["position"] = json!([x, y]);
            } else {
                c["partial"] = json!(true);
            }
        }
        Ok(c)
    }

    fn part(&mut self, zip: &mut Zip, path: &str, modern: bool, page: &mut Value) -> Result<()> {
        let raw = xml(zip, path, &mut self.budget)?;
        let doc = Document::parse(&raw)?;
        let root = doc.root_element();
        ensure!(valid_root(root, "cmLst", modern), "wrong comment type");
        for n in root
            .children()
            .filter(|n| is(*n, "cm") && n.tag_name().namespace() == root.tag_name().namespace())
        {
            let mut c = match self.message(n, modern) {
                Ok(c) => c,
                Err(_) if self.remaining == 0 => anyhow::bail!("comment count limit"),
                Err(_) => {
                    warning(page, "invalid comment");
                    continue;
                }
            };
            if modern {
                if let Some(list) = child(n, "replyLst") {
                    let mut replies = vec![];
                    for reply in list
                        .children()
                        .filter(|r| is(*r, "reply") && r.tag_name().namespace() == Some(MODERN))
                    {
                        replies.push(self.message(reply, true)?);
                    }
                    c["replies"] = Value::Array(replies);
                }
            }
            page["comments"]
                .as_array_mut()
                .context("comment list")?
                .push(c);
        }
        Ok(())
    }

    pub(crate) fn slide(&mut self, zip: &mut Zip, root: Node, refs: &Links, page: &mut Value) {
        page["comments"] = json!([]);
        match by_kind(refs, "comments") {
            Ok(None) => (),
            Ok(Some(path)) if self.part(zip, path, false, page).is_ok() => (),
            _ => warning(page, "unreadable legacy comments"),
        }
        let mut seen = HashSet::new();
        for n in root
            .descendants()
            .filter(|n| is(*n, "commentRel") && n.tag_name().namespace() == Some(MODERN))
        {
            if let Some((kind, path)) = relationship_id(n).and_then(|id| refs.get(id)) {
                if kind == "modernComments" && seen.insert(path) {
                    if self.part(zip, path, true, page).is_err() {
                        warning(page, "unreadable modern comments");
                    }
                    continue;
                }
            }
            warning(page, "unresolved comment reference");
        }
        if refs
            .values()
            .any(|(kind, path)| kind == "modernComments" && !seen.contains(path))
        {
            warning(page, "unreferenced modern comments");
        }
    }
}

#[test]
fn damaged_binary_is_local() {
    let mut b = Vec::new();
    b.extend([0x10, 0, 0xba, 0xf, 2, 0, 0, 0, b'A', 0]);
    let c = decode(&b).unwrap();
    assert_eq!(c["text"], "A");
    assert_eq!(c["partial"], true);
    b.pop();
    assert!(decode(&b).is_err());
}
