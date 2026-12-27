//! SpreadsheetML worksheet rules and pivot definitions, keyed by package part.
//! A pivot name is only unique within its worksheet.
use super::pptx::{child, is, links, xml, Zip};
use anyhow::{ensure, Context, Result};
use roxmltree::{Document, Node};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

fn flag(node: Node, key: &str) -> bool {
    matches!(node.attribute(key), Some("true" | "1"))
}

fn ranges<'a, 'i>(n: Node<'a, 'i>) -> Vec<&'a str> {
    n.attribute("sqref")
        .or_else(|| child(n, "sqref").and_then(|x| x.text()))
        .unwrap_or_default()
        .split_whitespace()
        .collect()
}

pub(super) fn rules(node: Node, sheet: &mut Value) {
    let mut groups = vec![];
    let mut validations = vec![];
    for n in node.descendants().filter(|x| x.is_element()) {
        if is(n, "conditionalFormatting") {
            let mut rules = vec![];
            for r in n.children().filter(|x| is(*x, "cfRule")) {
                let formulas: Vec<_> = r
                    .children()
                    .filter(|x| is(*x, "formula") || is(*x, "f"))
                    .filter_map(|x| x.text())
                    .collect();
                let thresholds:Vec<_>=r.descendants().filter(|x|is(*x,"cfvo")).map(|x|json!({
                    "type":x.attribute("type"),"value":x.attribute("val").or_else(||child(x,"f").and_then(|f|f.text()))})).collect();
                let colors:Vec<_>=r.descendants().filter(|x|is(*x,"color")||is(*x,"fillColor"))
                    .map(|x|json!({"rgb":x.attribute("rgb"),"theme":x.attribute("theme"),"tint":x.attribute("tint")})).collect();
                rules.push(json!({"type":r.attribute("type"),"operator":r.attribute("operator"),
                    "priority":r.attribute("priority"),"stop_if_true":flag(r,"stopIfTrue"),
                    "dxf":r.attribute("dxfId"),"formulas":formulas,"thresholds":thresholds,"colors":colors,
                    "icons":child(r,"iconSet").and_then(|x|x.attribute("iconSet"))}));
            }
            groups.push(json!({"ranges":ranges(n),"rules":rules}));
        } else if is(n, "dataValidation") {
            let formulas: Vec<_> = ["formula1", "formula2"]
                .iter()
                .filter_map(|name| child(n, name))
                .filter_map(|x| child(x, "f").unwrap_or(x).text())
                .collect();
            validations.push(json!({"ranges":ranges(n),"type":n.attribute("type").unwrap_or("none"),
                "operator":n.attribute("operator"),"formulas":formulas,"allow_blank":flag(n,"allowBlank"),
                "show_input":flag(n,"showInputMessage"),"show_error":flag(n,"showErrorMessage"),
                "prompt":n.attribute("prompt"),"prompt_title":n.attribute("promptTitle"),
                "error":n.attribute("error"),"error_title":n.attribute("errorTitle")}));
        }
    }
    sheet["conditional_formats"] = json!(groups);
    sheet["validations"] = json!(validations);
}

type Links = HashMap<String, (String, String)>;

fn single<'a>(refs: &'a Links, typ: &str) -> Result<Option<&'a str>> {
    let mut items = refs.values().filter(|(k, _)| k == typ);
    let first = items.next().map(|x| x.1.as_str());
    ensure!(items.next().is_none(), "ambiguous {typ} relationship");
    Ok(first)
}

fn datum(n: Node) -> Value {
    json!({"type":n.tag_name().name(),"value":n.attribute("v")})
}

fn cache(zip: &mut Zip, path: &str, budget: &mut u64) -> Result<Value> {
    let text = xml(zip, path, budget)?;
    let doc = Document::parse(&text)?;
    let root = doc.root_element();
    ensure!(is(root, "pivotCacheDefinition"), "wrong pivot cache");
    let source = child(root, "cacheSource").context("pivot cache source")?;
    let worksheet = child(source, "worksheetSource");
    let mut fields = vec![];
    if let Some(list) = child(root, "cacheFields") {
        for field in list.children().filter(|x| is(*x, "cacheField")) {
            let shared: Vec<_> = child(field, "sharedItems")
                .into_iter()
                .flat_map(|a| a.children())
                .filter(|x| x.is_element())
                .map(datum)
                .collect();
            fields.push(json!({"name":field.attribute("name"),"formula":field.attribute("formula"),"items":shared}));
        }
    }
    let mut out = json!({"type":source.attribute("type"),"sheet":worksheet.and_then(|n|n.attribute("sheet")),
        "range":worksheet.and_then(|n|n.attribute("ref")),"name":worksheet.and_then(|n|n.attribute("name")),
        "fields":fields,"record_count":root.attribute("recordCount")});
    let rels = links(zip, path, budget)?;
    if let Some(target) = single(&rels, "pivotCacheRecords")? {
        let raw = xml(zip, target, budget)?;
        let entries = Document::parse(&raw)?;
        ensure!(
            is(entries.root_element(), "pivotCacheRecords"),
            "wrong pivot record part"
        );
        let mut rows = vec![];
        for row in entries.root_element().children().filter(|r| is(*r, "r")) {
            let mut values = vec![];
            for (i, v) in row.children().filter(|v| v.is_element()).enumerate() {
                if is(v, "x") {
                    let key = v
                        .attribute("v")
                        .context("missing shared item")?
                        .parse::<usize>()?;
                    ensure!(
                        fields.get(i).and_then(|f| f["items"].get(key)).is_some(),
                        "pivot cache index"
                    );
                    values.push(json!({"shared_index":key}));
                } else {
                    values.push(datum(v));
                }
            }
            rows.push(values);
        }
        out["records"] = json!(rows);
    }
    Ok(out)
}

fn axis(root: Node, name: &str) -> Vec<Value> {
    child(root,name).into_iter().flat_map(|n|n.children()).filter(|n|n.is_element())
        .filter_map(|n|n.attribute("x").or_else(||n.attribute("fld")).map(|id|{
            if name=="dataFields"{
                json!({"field":id,"label":n.attribute("name"),"aggregate":n.attribute("subtotal").unwrap_or("sum"),
                    "show_as":n.attribute("showDataAs")})
            }else{json!({"field":id,"item":n.attribute("item")})}
        })).collect()
}

pub(super) fn pivots(
    zip: &mut Zip,
    budget: &mut u64,
    refs: &Links,
    sheet: &mut Value,
    caches: &mut BTreeMap<String, Value>,
) -> Result<()> {
    let mut out = vec![];
    let mut targets: Vec<_> = refs
        .values()
        .filter(|x| x.0 == "pivotTable")
        .map(|x| &x.1)
        .collect();
    targets.sort();
    targets.dedup();
    for path in targets {
        let text = xml(zip, path, budget)?;
        let doc = Document::parse(&text)?;
        let root = doc.root_element();
        ensure!(is(root, "pivotTableDefinition"), "wrong pivot definition");
        let rels = links(zip, path, budget)?;
        let target = single(&rels, "pivotCacheDefinition")?;
        if let Some(t) = target {
            if !caches.contains_key(t) {
                caches.insert(t.to_string(), cache(zip, t, budget)?);
            }
        }
        let fields:Vec<_>=child(root,"pivotFields").into_iter().flat_map(|n|n.children())
            .filter(|n|is(*n,"pivotField")).map(|field|{
                let hidden:Vec<_>=child(field,"items").into_iter().flat_map(|n|n.children())
                    .filter(|n|is(*n,"item") && flag(*n,"h")).filter_map(|n|n.attribute("x")).collect();
                json!({"axis":field.attribute("axis"),"data":flag(field,"dataField"),"hidden_items":hidden})
            }).collect();
        out.push(json!({"fields":fields,"part":path,"name":root.attribute("name"),"cache_id":root.attribute("cacheId"),
            "cache_part":target,"range":child(root,"location").and_then(|n|n.attribute("ref")),
            "rows":axis(root,"rowFields"),"columns":axis(root,"colFields"),
            "filters":axis(root,"pageFields"),"values":axis(root,"dataFields")}));
    }
    sheet["pivot_tables"] = json!(out);
    Ok(())
}

use super::xmltext::{props, spreadsheet_runs, style_part};

pub(super) fn strings(
    zip: &mut Zip,
    budget: &mut u64,
    refs: &Links,
) -> Result<BTreeMap<u32, Value>> {
    let mut map = BTreeMap::new();
    let Some(path) = single(refs, "sharedStrings")? else {
        return Ok(map);
    };
    let data = xml(zip, path, budget)?;
    let doc = Document::parse(&data)?;
    for (i, item) in doc
        .root_element()
        .children()
        .filter(|x| is(*x, "si"))
        .enumerate()
    {
        if let Some(rich) = spreadsheet_runs(item) {
            map.insert(i as u32, rich);
        }
    }
    Ok(map)
}

pub(super) fn styles(
    zip: &mut Zip,
    budget: &mut u64,
    refs: &Links,
    book: &mut Value,
) -> Result<()> {
    let Some(path) = single(refs, "styles")? else {
        return Ok(());
    };
    let text = xml(zip, path, budget)?;
    let doc = Document::parse(&text)?;
    let root = doc.root_element();
    ensure!(is(root, "styleSheet"), "invalid stylesheet");
    for (tag, name) in [
        ("fonts", "fonts"),
        ("fills", "fills"),
        ("borders", "borders"),
        ("cellXfs", "styles"),
        ("cellStyleXfs", "base_styles"),
        ("cellStyles", "named_styles"),
        ("dxfs", "differential_styles"),
    ] {
        let list: Vec<_> = child(root, tag)
            .into_iter()
            .flat_map(|x| x.children())
            .filter(|x| x.is_element() && !is(*x, "extLst"))
            .map(|x| style_part(x, 4))
            .collect();
        book[name] = Value::Array(list);
    }
    let mut formats = json!({});
    for n in child(root, "numFmts")
        .into_iter()
        .flat_map(|x| x.children())
        .filter(|x| is(*x, "numFmt"))
    {
        if let (Some(id), Some(mask)) = (n.attribute("numFmtId"), n.attribute("formatCode")) {
            formats[id] = json!(mask);
        }
    }
    book["custom_formats"] = formats;
    Ok(())
}

pub(super) fn grid(root: Node, sheet: &mut Value, rich: &BTreeMap<u32, Value>) -> Result<()> {
    crate::sheet::printing::xml(root, sheet);
    let Some(data) = child(root, "sheetData") else {
        return Ok(());
    };
    let mut blanks = serde_json::Map::new();
    let mut groups = vec![];
    let mut shared = HashMap::new();
    let mut rows = Vec::new();
    for row in data.children().filter(|x| is(*x, "row")) {
        if row
            .attributes()
            .any(|a| matches!(a.name(), "s" | "ht" | "hidden" | "outlineLevel"))
        {
            rows.push(props(row));
        }
        for c in row.children().filter(|x| is(*x, "c")) {
            let Some(pos) = c.attribute("r") else {
                continue;
            };
            let style = c.attribute("s").unwrap_or("0").parse::<u32>()?;
            let formula = child(c, "f");
            // A shared follower or data table can have neither a local
            // expression nor a cached value. Keep its group membership
            // without inventing a result or treating it as a styled blank.
            let kind = formula.and_then(|f| f.attribute("t"));
            if matches!(kind, Some("shared" | "dataTable" | "array"))
                && sheet["cells"].get(pos).is_none()
                && valid_cell_ref(pos)
            {
                sheet["cells"][pos] = json!({});
            }
            let Some(cell) = sheet["cells"].get_mut(pos) else {
                if style != 0 {
                    blanks.insert(pos.to_string(), json!(style));
                }
                continue;
            };
            cell["style"] = json!(style);
            match c.attribute("t") {
                Some("s") if !rich.is_empty() => {
                    if let Some(index) = child(c, "v")
                        .and_then(|n| n.text())
                        .and_then(|v| v.parse::<u32>().ok())
                    {
                        if rich.contains_key(&index) {
                            cell["rich_string"] = json!(index);
                        }
                    }
                }
                Some("inlineStr") => {
                    if let Some(runs) = child(c, "is").and_then(spreadsheet_runs) {
                        cell["rich_text"] = runs;
                    }
                }
                _ => (),
            }
            let Some(f) = formula else { continue };
            let kind = f.attribute("t").unwrap_or("normal");
            let mut info = props(f);
            info["kind"] = json!(kind);
            if matches!(kind, "shared" | "array" | "dataTable") {
                if let Some(range) = f.attribute("ref") {
                    let index = groups.len();
                    groups.push(json!({"range":range,"kind":kind,"anchor":pos,"expression":f.text(),"si":f.attribute("si")}));
                    info["group"] = json!(index);
                    if kind == "shared" {
                        if let Some(si) = f.attribute("si") {
                            shared.insert(si, index);
                        }
                    }
                }
            }
            cell["formula_info"] = info;
        }
    }
    // Resolve by shared index, never by containment. A formula range may
    // contain ordinary cells, overrides, and even a second shared group.
    if let Some(cells) = sheet["cells"].as_object_mut() {
        for cell in cells.values_mut() {
            if cell["formula_info"]["kind"] == "shared" {
                if let Some(id) = cell["formula_info"]["si"]
                    .as_str()
                    .and_then(|id| shared.get(id))
                {
                    cell["formula_info"]["group"] = json!(id);
                    cell["formula_info"]["anchor"] = groups[*id]["anchor"].clone();
                } else {
                    cell["formula_info"]["unresolved"] = json!(true);
                }
            }
        }
    }
    let cols: Vec<_> = root
        .children()
        .filter(|x| is(*x, "cols"))
        .flat_map(|x| x.children())
        .filter(|x| is(*x, "col"))
        .map(props)
        .collect();
    sheet["columns"] = Value::Array(cols);
    sheet["rows"] = Value::Array(rows);
    sheet["blank_styles"] = Value::Object(blanks);
    sheet["formula_groups"] = Value::Array(groups);
    if let Some(pane) = child(root, "sheetViews")
        .and_then(|x| child(x, "sheetView"))
        .and_then(|x| child(x, "pane"))
    {
        sheet["pane"] = props(pane);
        sheet["frozen"] = json!(matches!(
            pane.attribute("state"),
            Some("frozen" | "frozenSplit")
        ));
    }
    Ok(())
}

#[test]
fn uncached_formula_groups() {
    let xml = r#"<worksheet><sheetData>
        <row r="1"><c r="A1"><f t="shared" si="0" ref="A1:A2">C1*3</f><v>36</v></c>
        <c r="B1"><f t="dataTable" ref="B1:B3" r1="D1"/></c></row>
        <row r="2"><c r="A2" s="5"><f t="shared" si="0"/></c><c r="C2" s="4"/></row>
        </sheetData></worksheet>"#;
    let doc = Document::parse(xml).unwrap();
    let mut sheet = json!({"cells":{"A1":{"formula":"=C1*3","value":36}}});
    grid(doc.root_element(), &mut sheet, &BTreeMap::new()).unwrap();
    let cells = &sheet["cells"];
    assert_eq!(cells["A1"]["value"], 36);
    assert_eq!(cells["A2"]["formula_info"]["anchor"], "A1");
    assert_eq!(cells["A2"]["style"], 5);
    assert!(cells["A2"].get("value").is_none());
    assert_eq!(cells["B1"]["formula_info"]["kind"], "dataTable");
    assert_eq!(sheet["formula_groups"][1]["range"], "B1:B3");
    assert_eq!(sheet["blank_styles"], json!({"C2":4}));
}

// Keep legacy cell comments separate from the sparse grid. A cell may have
// no value and still own an annotation. Do not include phonetic guides in
// the body or conflate threaded discussions with legacy comments.
pub(super) fn comments(
    zip: &mut Zip,
    budget: &mut u64,
    refs: &Links,
    sheet: &mut Value,
) -> Result<()> {
    let Some(path) = single(refs, "comments")? else {
        return Ok(());
    };
    let raw = xml(zip, path, budget)?;
    let doc = Document::parse(&raw)?;
    let root = doc.root_element();
    ensure!(is(root, "comments"), "wrong comments part");
    let authors: Vec<_> = child(root, "authors")
        .into_iter()
        .flat_map(|n| n.children())
        .filter(|x| is(*x, "author"))
        .map(|x| x.text().unwrap_or_default())
        .collect();
    let list = child(root, "commentList").context("missing comment list")?;
    let mut map = serde_json::Map::new();
    let mut warnings = 0usize;
    let mut remaining = 8 * 1024 * 1024usize;
    for n in list.children().filter(|x| is(*x, "comment")) {
        if map.len() >= 65536 {
            warnings += 1;
            break;
        }
        let Some(key) = n.attribute("ref").filter(|s| valid_cell_ref(s)) else {
            warnings += 1;
            continue;
        };
        if let Some(old) = map.get_mut(key) {
            *old = json!({"partial":true});
            warnings += 1;
            continue;
        }
        let mut item = json!({});
        if let Some(id) = n
            .attribute("authorId")
            .and_then(|s| s.parse::<usize>().ok())
        {
            item["author_id"] = json!(id);
            if let Some(name) = authors.get(id).filter(|name| name.len() <= remaining) {
                item["author"] = json!(name);
                remaining -= name.len();
            }
        }
        if let Some(body) = child(n, "text") {
            let mut text = String::new();
            for v in body.children() {
                let t = if is(v, "t") {
                    Some(v)
                } else if is(v, "r") {
                    child(v, "t")
                } else {
                    None
                };
                if let Some(s) = t.and_then(|t| t.text()) {
                    text.push_str(s);
                }
            }
            item["text"] = Value::String(text);
            if let Some(rich) = spreadsheet_runs(body) {
                item["rich_text"] = rich;
            }
        }
        if !item["author"].is_string() || !item["text"].is_string() {
            item["partial"] = json!(true);
            warnings += 1;
        }
        map.insert(key.to_owned(), item);
    }
    if !map.is_empty() {
        sheet["comments"] = Value::Object(map);
    }
    if warnings > 0 {
        sheet["comment_warnings"] = json!(warnings);
    }
    Ok(())
}

fn valid_cell_ref(s: &str) -> bool {
    let n = s.bytes().take_while(u8::is_ascii_uppercase).count();
    if !(1..=3).contains(&n) || s.len() <= n || s.len() > n + 7 {
        return false;
    }
    let col = s.as_bytes()[..n]
        .iter()
        .fold(0usize, |a, &b| a * 26 + usize::from(b - b'A' + 1));
    let row = &s[n..];
    col <= 16384
        && !row.starts_with('0')
        && row.bytes().all(|b| b.is_ascii_digit())
        && row.parse::<u32>().is_ok_and(|r| r <= 1048576)
}
