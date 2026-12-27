//! PresentationML traversal follows relationships, never ZIP member order.
#[path = "layout.rs"]
mod layout;
use anyhow::{bail, ensure, Context, Result};
use roxmltree::{Document, Node};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use zip::ZipArchive;

pub(super) type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

pub(super) fn xml(zip: &mut Zip, name: &str, budget: &mut u64) -> Result<String> {
    let i = zip
        .index_for_name(name)
        .with_context(|| format!("missing part {name}"))?;
    let mut s = String::new();
    zip.by_index(i)?
        .take((*budget).min(32 * 1024 * 1024) + 1)
        .read_to_string(&mut s)?;
    ensure!(s.len() <= 32 * 1024 * 1024, "part too large");
    *budget = budget
        .checked_sub(s.len() as u64)
        .context("XML size limit")?;
    Ok(s)
}

fn resolve(source: &str, target: &str) -> Result<String> {
    ensure!(
        !target.contains(':') && !target.contains('\\') && !target.starts_with("//"),
        "external target"
    );
    let mut parts = vec![];
    if !target.starts_with('/') {
        parts.extend(source.split('/'));
        parts.pop();
    }
    for x in target.split('/') {
        match x {
            "." | "" => (),
            ".." => {
                parts.pop().context("target outside package")?;
            }
            s => parts.push(s),
        }
    }
    Ok(parts.join("/"))
}

// Extension attributes may share the local name "id". Accept only the
// transitional and strict Office relationship namespaces.
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";

fn rel_attr<'a>(n: Node<'a, '_>, key: &str) -> Option<&'a str> {
    n.attribute((REL, key))
        .or_else(|| n.attribute((STRICT_REL, key)))
        .filter(|s| !s.is_empty())
}

pub(super) fn relationship_id<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    rel_attr(n, "id")
}

pub(super) fn links(
    zip: &mut Zip,
    source: &str,
    budget: &mut u64,
) -> Result<HashMap<String, (String, String)>> {
    let (dir, name) = source.rsplit_once('/').context("bad part name")?;
    let path = format!("{dir}/_rels/{name}.rels");
    let mut map = HashMap::new();
    if zip.index_for_name(&path).is_none() {
        return Ok(map);
    }
    let body = xml(zip, &path, budget)?;
    for r in Document::parse(&body)?
        .root_element()
        .children()
        .filter(|r| r.is_element())
    {
        let Some((namespace, typ)) = r.attribute("Type").and_then(|t| t.rsplit_once('/')) else {
            continue;
        };
        let typ = match (namespace, typ) {
            ("http://schemas.microsoft.com/office/2018/10/relationships", "comments") => {
                "modernComments"
            }
            ("http://schemas.microsoft.com/office/2018/10/relationships", "authors") => {
                "modernAuthors"
            }
            (REL | STRICT_REL, kind) if !matches!(kind, "modernComments" | "modernAuthors") => kind,
            _ => continue,
        };
        let external = match r.attribute("TargetMode") {
            Some("External") if typ == "hyperlink" => true,
            None | Some("Internal") => false,
            _ => continue,
        };
        if typ == "hyperlink" {
            let id = r.attribute("Id").context("hyperlink relationship ID")?;
            let kind = if external {
                "externalHyperlink"
            } else {
                "hyperlink"
            };
            let target = r.attribute("Target").unwrap_or_default();
            ensure!(
                map.insert(id.to_owned(), (kind.into(), target.into()))
                    .is_none(),
                "duplicate relationship"
            );
            continue;
        }
        if !matches!(
            typ,
            "slide"
                | "notesSlide"
                | "comments"
                | "commentAuthors"
                | "modernAuthors"
                | "modernComments"
                | "slideMaster"
                | "slideLayout"
                | "image"
                | "chart"
                | "drawing"
                | "worksheet"
                | "styles"
                | "sharedStrings"
                | "chartsheet"
                | "pivotTable"
                | "pivotCacheDefinition"
                | "pivotCacheRecords"
        ) {
            continue;
        }
        let target = resolve(source, r.attribute("Target").context("target")?)?;
        let id = r.attribute("Id").context("relationship ID")?;
        ensure!(
            map.insert(id.to_string(), (typ.to_string(), target))
                .is_none(),
            "duplicate relationship"
        );
    }
    Ok(map)
}

pub(super) fn is(n: Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}
pub(super) fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|x| is(*x, name))
}

pub(crate) fn paragraphs(n: Node) -> String {
    n.children()
        .filter(|x| is(*x, "p"))
        .map(|p| {
            let mut s = String::new();
            for v in p.descendants().filter(|x| x.is_element()) {
                match v.tag_name().name() {
                    "t" => s.push_str(v.text().unwrap_or_default()),
                    "br" => s.push('\u{b}'),
                    "tab" => s.push('\t'),
                    _ => (),
                }
            }
            s
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn shapes(parent: Node, depth: u32, nav: &mut crate::navigation::Part<'_>) -> Result<Vec<Value>> {
    ensure!(depth < 40, "group nesting");
    let mut out = Vec::new();
    for node in parent.children().filter(|n| n.is_element()) {
        let kind = node.tag_name().name();
        if !matches!(
            kind,
            "sp" | "pic" | "graphicFrame" | "grpSp" | "cxnSp" | "contentPart"
        ) {
            continue;
        }
        let info = node
            .children()
            .find(|n| n.is_element() && n.tag_name().name().starts_with("nv"))
            .and_then(|n| child(n, "cNvPr"));
        let mut s = json!({"kind":kind,"name":info.and_then(|n|n.attribute("name")),"id":info.and_then(|n|n.attribute("id"))});
        if let Some(n) = info {
            nav.drawing(n, &mut s);
        }
        if let Some(ph) = node
            .children()
            .find(|n| n.is_element() && n.tag_name().name().starts_with("nv"))
            .and_then(|nv| child(nv, "nvPr"))
            .and_then(|pr| child(pr, "ph"))
        {
            s["placeholder"] = json!({"index":ph.attribute("idx").unwrap_or("0").parse::<u32>()?,"type":ph.attribute("type").unwrap_or("obj")});
        }
        let transform = child(node, "xfrm").or_else(|| {
            child(node, "spPr")
                .or_else(|| child(node, "grpSpPr"))
                .and_then(|p| child(p, "xfrm"))
        });
        if let Some(x) = transform {
            let mut coords = vec![];
            for (tag, key) in [("off", "x"), ("off", "y"), ("ext", "cx"), ("ext", "cy")] {
                coords.push(
                    child(x, tag)
                        .and_then(|n| n.attribute(key))
                        .map(str::parse::<i64>)
                        .transpose()?,
                );
            }
            s["box"] = json!(coords);
            for (attr, field) in [("flipH", "flip_h"), ("flipV", "flip_v")] {
                if let Some(x) = x.attribute(attr) {
                    s[field] = json!(matches!(x, "true" | "1"));
                }
            }
            if kind == "grpSp" {
                let mut local = vec![];
                for (tag, key) in [
                    ("chOff", "x"),
                    ("chOff", "y"),
                    ("chExt", "cx"),
                    ("chExt", "cy"),
                ] {
                    local.push(
                        child(x, tag)
                            .and_then(|n| n.attribute(key))
                            .map(str::parse::<i64>)
                            .transpose()?,
                    );
                }
                s["child_box"] = json!(local);
            }
            if let Some(a) = x.attribute("rot") {
                s["rotation"] = json!(a.parse::<i64>()? as f64 / 60000.0);
            }
        }
        if let Some(body) = child(node, "txBody") {
            s["text"] = json!(paragraphs(body));
            s["rich_text"] = super::xmltext::body(body, nav);
        }
        if kind == "grpSp" {
            s["children"] = Value::Array(shapes(node, depth + 1, nav)?);
        }
        if kind == "graphicFrame" {
            if let Some(chart) = node.descendants().find(|n| is(*n, "chart")) {
                s["chart_id"] = json!(relationship_id(chart));
            }
            if let Some(table) = node.descendants().find(|n| is(*n, "tbl")) {
                let mut rows = vec![];
                let mut rich_rows = vec![];
                for row in table.children().filter(|n| is(*n, "tr")) {
                    let cells: Vec<_> = row
                        .children()
                        .filter(|n| is(*n, "tc"))
                        .map(|c| child(c, "txBody").map(paragraphs).unwrap_or_default())
                        .collect();
                    let rich_cells: Vec<_> = row
                        .children()
                        .filter(|n| is(*n, "tc"))
                        .map(|c| {
                            child(c, "txBody")
                                .map(|body| super::xmltext::body(body, nav))
                                .unwrap_or(Value::Null)
                        })
                        .collect();
                    rich_rows.push(Value::Array(rich_cells));
                    rows.push(cells);
                }
                s["table"] = json!(rows);
                s["table_rich_text"] = Value::Array(rich_rows);
            }
        }
        if kind == "pic" {
            s["embed"] = json!(node
                .descendants()
                .find(|n| is(*n, "blip"))
                .and_then(|n| rel_attr(n, "embed")));
        }
        out.push(s);
    }
    Ok(out)
}

pub fn read(zip: &mut Zip) -> Result<Value> {
    let mut budget = 128 * 1024 * 1024;
    let main = "ppt/presentation.xml";
    let relationships = links(zip, main, &mut budget)?;
    let s = xml(zip, main, &mut budget)?;
    let doc = Document::parse(&s)?;
    let root = doc.root_element();
    ensure!(is(root, "presentation"), "wrong presentation root");
    let size = child(root, "sldSz").map(|n| [n.attribute("cx"), n.attribute("cy")]);
    let mut pages = vec![];
    let mut layers = layout::Layers::default();
    let mut parts = std::collections::BTreeMap::new();
    let mut ids = HashSet::new();
    let mut targets = HashSet::new();
    let mut order = Vec::new();
    let mut navigation = crate::navigation::Navigation::new();
    let mut comments = crate::ppt::slide_comments::Comments::new(zip, &relationships);
    if let Some(list) = child(root, "sldIdLst") {
        for entry in list.children().filter(|n| is(*n, "sldId")) {
            let id = entry
                .attribute("id")
                .context("missing slide id")?
                .parse::<u32>()?;
            let rid = relationship_id(entry).context("missing slide relationship")?;
            let (kind, path) = relationships.get(rid).context("unresolved slide")?;
            ensure!(
                kind == "slide" && ids.insert(id) && targets.insert(path),
                "invalid slide link"
            );
            navigation.register(path, id, order.len() + 1);
            order.push((id, path));
        }
        for (id, path) in order {
            let raw = xml(zip, path, &mut budget)?;
            let slide = Document::parse(&raw)?;
            let top = slide.root_element();
            ensure!(is(top, "sld"), "wrong slide root");
            let tree = child(top, "cSld")
                .and_then(|n| child(n, "spTree"))
                .context("missing shape tree")?;
            let mut notes = None;
            let mut notes_rich = None;
            let refs = links(zip, path, &mut budget)?;
            for (typ, target) in refs.values() {
                if typ != "notesSlide" {
                    continue;
                }
                let n = xml(zip, target, &mut budget)?;
                let notesdoc = Document::parse(&n)?;
                for sp in notesdoc.descendants().filter(|x| is(*x, "sp")) {
                    if sp
                        .descendants()
                        .any(|x| is(x, "ph") && x.attribute("type") == Some("body"))
                    {
                        if notes.is_some() {
                            bail!("multiple notes bodies");
                        }
                        notes = child(sp, "txBody").map(paragraphs);
                        let note_refs = links(zip, target, &mut budget)?;
                        notes_rich = child(sp, "txBody").map(|body| {
                            super::xmltext::body(body, &mut navigation.part(&note_refs))
                        });
                    }
                }
            }
            let mut page_shapes = shapes(tree, 0, &mut navigation.part(&refs))?;
            super::charts::slide(zip, &mut budget, &refs, &mut page_shapes, &mut parts)?;
            let layout =
                layers.resolve(zip, &refs, &mut page_shapes, &mut budget, &mut navigation)?;
            super::ppt::geometry::xml_shapes(&mut page_shapes);
            let mut page = json!({"id":id,"layout_part":layout,"transition":layout::transition(top),"timeline":layout::timing(top),
                "show_master_shapes":!matches!(top.attribute("showMasterSp"),Some("false"|"0")),"shapes":page_shapes,"notes":notes,"notes_rich_text":notes_rich,"relationships":refs,"hidden":matches!(top.attribute("show"),Some("false"|"0"))});
            comments.slide(zip, top, &refs, &mut page);
            pages.push(page);
        }
    }
    Ok(
        json!({"format":"PPTX","slides":pages,"layouts":layers.layouts,"masters":layers.masters,"size_emu":size,"chart_parts":parts}),
    )
}

#[test]
fn normalize() {
    assert_eq!(
        resolve("ppt/slides/slide1.xml", "../notesSlides/notesSlide1.xml").unwrap(),
        "ppt/notesSlides/notesSlide1.xml"
    );
    assert!(resolve("ppt/presentation.xml", "../../secret").is_err());
    assert!(resolve("ppt/presentation.xml", "https://example.org").is_err());
}
