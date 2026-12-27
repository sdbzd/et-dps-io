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
