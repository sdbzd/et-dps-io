//! Shared DrawingML chart data. Follow internal relationships only.
//! Cache points keep their explicit indices and original string precision.
use super::pptx::{child, is, links, xml, Zip};
use anyhow::{ensure, Context, Result};
use roxmltree::{Document, Node};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

fn rid(n: Node) -> Option<String> {
    super::pptx::relationship_id(n).map(str::to_owned)
}

fn source(n: Node) -> Value {
    let formula = n.descendants().find(|v| is(*v, "f")).and_then(|v| v.text());
    let literal = child(n, "v").and_then(|v| v.text());
    let mut points = vec![];
    let levels: HashMap<_, _> = n
        .descendants()
        .filter(|n| is(*n, "lvl"))
        .enumerate()
        .map(|(i, n)| (n.id(), i))
        .collect();
    for p in n.descendants().filter(|v| is(*v, "pt")) {
        let v = child(p, "v").and_then(|v| v.text());
        let level = levels.get(&p.parent().unwrap().id()).copied();
        points.push(json!({"index":p.attribute("idx").and_then(|s|s.parse::<u32>().ok()),"value":v,"level":level}));
    }
    json!({"formula":formula,"literal":literal,"points":points})
}

fn parse_chart(raw: &str) -> Result<Value> {
    let doc = Document::parse(raw)?;
    let root = doc.root_element();
    ensure!(is(root, "chartSpace"), "expected a DrawingML chart");
    let chart = child(root, "chart").context("chart missing")?;
    let plot = child(chart, "plotArea").context("plot area missing")?;
    let mut groups = vec![];
    for g in plot
        .children()
        .filter(|x| x.is_element() && x.tag_name().name().ends_with("Chart"))
    {
        let mut series = vec![];
        for item in g.children().filter(|x| is(*x, "ser")) {
            let mut s = json!({"index":child(item,"idx").and_then(|x|x.attribute("val")),
                            "order":child(item,"order").and_then(|x|x.attribute("val"))});
            for (key, tag) in [
                ("label", "tx"),
                ("categories", "cat"),
                ("values", "val"),
                ("x", "xVal"),
                ("y", "yVal"),
                ("bubbles", "bubbleSize"),
            ] {
                if let Some(n) = child(item, tag) {
                    s[key] = source(n);
                }
            }
            series.push(s);
        }
        groups.push(json!({"type":g.tag_name().name(),"series":series}));
    }
    Ok(json!({"groups":groups}))
}

type Links = HashMap<String, (String, String)>;
type Parts = BTreeMap<String, Value>;

fn attach(
    zip: &mut Zip,
    budget: &mut u64,
    rels: &Links,
    id: &str,
    parts: &mut Parts,
) -> Result<Option<String>> {
    let Some((kind, target)) = rels.get(id) else {
        return Ok(None);
    };
    if kind != "chart" {
        return Ok(None);
    }
    if !parts.contains_key(target) {
        let raw = xml(zip, target, budget)?;
        parts.insert(target.clone(), parse_chart(&raw)?);
    }
    Ok(Some(target.clone()))
}

pub(super) fn workbook(zip: &mut Zip, book: &mut Value) -> Result<()> {
    let mut budget = 128 * 1024 * 1024;
    let main = "xl/workbook.xml";
    let rels = links(zip, main, &mut budget)?;
    let raw = xml(zip, main, &mut budget)?;
    let doc = Document::parse(&raw)?;
    super::worksheet::styles(zip, &mut budget, &rels, book)?;
    let rich = super::worksheet::strings(zip, &mut budget, &rels).unwrap_or_else(|e| {
        book["rich_text_warning"] = json!(e.to_string());
        BTreeMap::new()
    });
    let sheets = book["sheets"].as_array_mut().context("workbook sheets")?;
    crate::sheet::printing::areas(doc.root_element(), sheets);
    let mut nav = crate::navigation::Navigation::new();
    let mut parts = Parts::new();
    let mut index = HashMap::new();
    let mut caches = BTreeMap::new();
    for n in doc.descendants().filter(|n| is(*n, "sheet")) {
        if let (Some(name), Some(id)) = (n.attribute("name"), rid(n)) {
            index.insert(name, id);
        }
    }
    for sheet in sheets {
        let Some(id) = sheet["name"].as_str().and_then(|s| index.get(s)) else {
            continue;
        };
        let Some((kind, path)) = rels.get(id) else {
            sheet["metadata_skipped"] = json!("missing sheet relationship");
            continue;
        };
        if !matches!(kind.as_str(), "worksheet" | "chartsheet") {
            sheet["metadata_skipped"] = json!("wrong sheet relationship type");
            continue;
        }
        let sheet_rels = links(zip, path, &mut budget)?;
        super::worksheet::pivots(zip, &mut budget, &sheet_rels, sheet, &mut caches)?;
        if let Err(error) = super::worksheet::comments(zip, &mut budget, &sheet_rels, sheet) {
            sheet["comment_warnings"] = json!(1);
            sheet["comment_error"] = json!(error.to_string());
        }
        // Preserve the grid when a very large part exceeds the optional XML scan budget.
        let idx = zip.index_for_name(path).context("worksheet part")?;
        let size = zip.by_index(idx)?.size();
        if size > budget.min(32 * 1024 * 1024) {
            sheet["metadata_skipped"] = json!("XML limit");
            continue;
        }
        let data = xml(zip, path, &mut budget)?;
        let xml_sheet = Document::parse(&data)?;
        super::worksheet::grid(xml_sheet.root_element(), sheet, &rich)?;
        nav.part(&sheet_rels)
            .worksheet(xml_sheet.root_element(), sheet);
        if data.contains("conditionalFormatting") || data.contains("dataValidation") {
            super::worksheet::rules(xml_sheet.root_element(), sheet);
        } else {
            sheet["conditional_formats"] = json!([]);
            sheet["validations"] = json!([]);
        }
        let mut objects = Vec::new();
        for drawing in xml_sheet
            .descendants()
            .filter(|n| is(*n, "drawing"))
            .filter_map(rid)
        {
            let Some((kind, target)) = sheet_rels.get(&drawing) else {
                continue;
            };
            if kind != "drawing" {
                continue;
            }
            let refs = links(zip, target, &mut budget)?;
            // A picture or a button can own a hyperlink independently of
            // any chart. Skip unrelated parts as in previous versions.
            if !refs
                .values()
                .any(|(k, _)| matches!(k.as_str(), "chart" | "hyperlink" | "externalHyperlink"))
            {
                continue;
            }
            let drawing_xml = xml(zip, target, &mut budget)?;
            let drawing_doc = Document::parse(&drawing_xml)?;
            let mut part_links = nav.part(&refs);
            for owner in drawing_doc.descendants().filter(|n| is(*n, "cNvPr")) {
                let mut object = Value::Null;
                part_links.drawing(owner, &mut object);
                if !object.is_null() {
                    object["drawing_part"] = json!(target);
                    object["shape_id"] = json!(owner.attribute("id"));
                    object["name"] = json!(owner.attribute("name"));
                    objects.push(object);
                }
            }
            for node in drawing_doc.descendants().filter(|n| is(*n, "chart")) {
                let Some(id) = rid(node) else { continue };
                let part = attach(zip, &mut budget, &refs, &id, &mut parts)?;
                sheet["charts"]
                    .as_array_mut()
                    .context("sheet charts")?
                    .push(json!({"part":part,"relationship":id}));
            }
        }
        if !objects.is_empty() {
            sheet["drawing_hyperlinks"] = Value::Array(objects);
        }
    }
    book["rich_strings"] = json!(rich);
    book["pivot_caches"] = json!(caches);
    book["chart_parts"] = json!(parts);
    Ok(())
}

pub(super) fn slide(
    zip: &mut Zip,
    budget: &mut u64,
    refs: &Links,
    shapes: &mut [Value],
    parts: &mut Parts,
) -> Result<()> {
    for s in shapes {
        if let Some(id) = s["chart_id"].as_str() {
            let link = attach(zip, budget, refs, id, parts)?;
            s["chart_part"] = json!(link);
        }
        if let Some(children) = s["children"].as_array_mut() {
            slide(zip, budget, refs, children, parts)?;
        }
    }
    Ok(())
}

#[test]
fn sparse_data() {
    let data=parse_chart(r#"<chartSpace><chart><plotArea><lineChart><ser><val><numLit><pt idx="5"><v>1.200</v></pt></numLit></val></ser></lineChart></plotArea></chart></chartSpace>"#).unwrap();
    let p = &data["groups"][0]["series"][0]["values"]["points"][0];
    assert_eq!(p["index"], 5);
    assert_eq!(p["value"], "1.200");
}
