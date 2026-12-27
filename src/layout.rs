//! Element inheritance is slide -> layout by placeholder index, then
//! layout -> master by placeholder type. Never copy placeholder text.
use super::{child, is, links, shapes, xml, Zip};
use anyhow::{ensure, Context, Result};
use roxmltree::{Document, Node};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

type Links = HashMap<String, (String, String)>;

fn target<'a>(refs: &'a Links, kind: &str) -> Result<Option<&'a str>> {
    let mut candidates = refs.values().filter(|(k, _)| k == kind);
    let part = candidates.next().map(|x| x.1.as_str());
    ensure!(candidates.next().is_none(), "ambiguous {kind}");
    Ok(part)
}

fn family(kind: &str) -> &str {
    match kind {
        "ctrTitle" => "title",
        "subTitle" | "obj" | "pic" | "tbl" | "chart" | "dgm" | "media" | "clipArt" => "body",
        t => t,
    }
}

fn inherit(dest: &mut Value, source: &Value, level: &str) {
    let Some(base) = source["box"].as_array() else {
        return;
    };
    if !dest["box"].is_array() {
        dest["box"] = json!([null, null, null, null]);
    }
    for (i, v) in base.iter().enumerate() {
        if dest["box"][i].is_null() && !v.is_null() {
            dest["box"][i] = v.clone();
            dest["geometry_source"] = source
                .get("geometry_source")
                .cloned()
                .unwrap_or_else(|| json!(level));
        }
    }
}

#[derive(Default)]
pub(super) struct Layers {
    pub(super) layouts: BTreeMap<String, Value>,
    pub(super) masters: BTreeMap<String, Value>,
}

fn layer(
    zip: &mut Zip,
    path: &str,
    budget: &mut u64,
    kind: &str,
    nav: &mut crate::navigation::Part<'_>,
) -> Result<Value> {
    let raw = xml(zip, path, budget)?;
    let doc = Document::parse(&raw)?;
    let root = doc.root_element();
    ensure!(is(root, kind), "incorrect slide layout or master type");
    let body = child(root, "cSld").context("missing layout body")?;
    let tree = child(body, "spTree").context("missing layout shape tree")?;
    Ok(
        json!({"name":body.attribute("name"),"shapes":shapes(tree,0,nav)?,
        "type":root.attribute("type"),"show_master_shapes":!matches!(root.attribute("showMasterSp"),Some("false"|"0"))}),
    )
}

impl Layers {
    pub(super) fn resolve(
        &mut self,
        zip: &mut Zip,
        refs: &Links,
        items: &mut [Value],
        budget: &mut u64,
        navigation: &mut crate::navigation::Navigation,
    ) -> Result<Option<String>> {
        let Some(path) = target(refs, "slideLayout")? else {
            return Ok(None);
        };
        if !self.layouts.contains_key(path) {
            let layout_refs = links(zip, path, budget)?;
            let mut layout = layer(
                zip,
                path,
                budget,
                "sldLayout",
                &mut navigation.part(&layout_refs),
            )?;
            if let Some(master) = target(&layout_refs, "slideMaster")? {
                if !self.masters.contains_key(master) {
                    let master_refs = links(zip, master, budget)?;
                    self.masters.insert(
                        master.to_string(),
                        layer(
                            zip,
                            master,
                            budget,
                            "sldMaster",
                            &mut navigation.part(&master_refs),
                        )?,
                    );
                }
                layout["master_part"] = json!(master);
                let masters = self.masters[master]["shapes"]
                    .as_array()
                    .context("master shapes")?;
                for ph in layout["shapes"].as_array_mut().context("layout shapes")? {
                    if let Some(kind) = ph["placeholder"]["type"].as_str() {
                        if let Some(base) = masters
                            .iter()
                            .find(|s| s["placeholder"]["type"] == family(kind))
                        {
                            inherit(ph, base, "master");
                        }
                    }
                }
            }
            self.layouts.insert(path.to_string(), layout);
        }
        let placeholders = self.layouts[path]["shapes"]
            .as_array()
            .context("layout shapes")?;
        for item in items {
            if let Some(idx) = item["placeholder"]["index"].as_u64() {
                if let Some(layout) = placeholders
                    .iter()
                    .find(|p| p["placeholder"]["index"] == idx)
                {
                    inherit(item, layout, "layout");
                }
            }
        }
        Ok(Some(path.to_string()))
    }
}

pub(super) fn transition(top: Node) -> Value {
    let Some(node) = child(top, "transition") else {
        return Value::Null;
    };
    let effect = node
        .children()
        .find(|n| n.is_element() && !matches!(n.tag_name().name(), "sndAc" | "extLst"));
    json!({"effect":effect.map(|e|e.tag_name().name()),"direction":effect.and_then(|e|e.attribute("dir")),
           "speed":node.attribute("spd"),"advance_on_click":!matches!(node.attribute("advClick"),Some("false"|"0")),
           "advance_ms":node.attribute("advTm").and_then(|s|s.parse::<u32>().ok())})
}

pub(super) fn timing(top: Node) -> Vec<Value> {
    let mut nodes = vec![];
    let Some(root) = child(top, "timing") else {
        return nodes;
    };
    for n in root.descendants().filter(|n| is(*n, "cTn")) {
        let parent = n
            .ancestors()
            .skip(1)
            .find(|x| is(*x, "cTn"))
            .and_then(|x| x.attribute("id"));
        let Some(container) = n.parent() else {
            continue;
        };
        let behavior = if is(container, "cBhvr") {
            container.parent().unwrap_or(container)
        } else {
            container
        };
        let shape = child(container, "tgtEl")
            .and_then(|x| child(x, "spTgt"))
            .and_then(|x| x.attribute("spid"));
        let conditions: Vec<_> = child(n, "stCondLst")
            .into_iter()
            .flat_map(|x| x.children())
            .filter(|x| is(*x, "cond"))
            .map(|c| json!({"event":c.attribute("evt"),"delay":c.attribute("delay")}))
            .collect();
        nodes.push(json!({"id":n.attribute("id"),"parent_id":parent,
            "node_type":n.attribute("nodeType"),"duration":n.attribute("dur"),
            "behavior":behavior.tag_name().name(),"filter":behavior.attribute("filter"),
            "shape_id":shape,"conditions":conditions}));
    }
    nodes
}

#[test]
fn partial_override() {
    let mut local = json!({"box":[1,2,null,null]});
    inherit(
        &mut local,
        &json!({"box":[99,99,100,200],"text":"placeholder"}),
        "layout",
    );
    assert_eq!(local["box"], json!([1, 2, 100, 200]));
    assert!(local.get("text").is_none());
}
