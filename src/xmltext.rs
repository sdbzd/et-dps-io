//! Keep explicit run properties alongside existing plain-text fields.
use super::pptx::{child, is};
use roxmltree::Node;
use serde_json::{json, Value};

// Preserve the original style tables, including attributes such as theme,
// tint and applyFont. References remain local indices, not resolved RGB.
pub(super) fn props(n: Node) -> Value {
    let mut value = json!({});
    for a in n.attributes() {
        value[a.name()] = json!(a.value());
    }
    value
}

pub(super) fn style_part(n: Node, level: u8) -> Value {
    let mut value = props(n);
    if level > 0 {
        for sub in n.children().filter(|x| x.is_element() && !is(*x, "extLst")) {
            let name = sub.tag_name().name();
            let v = style_part(sub, level - 1);
            if name == "stop" {
                if value[name].is_null() {
                    value[name] = json!([]);
                }
                if let Some(items) = value[name].as_array_mut() {
                    items.push(v);
                }
            } else {
                value[name] = v;
            }
        }
    }
    value
}

fn run(n: Node, offset: &mut usize) -> Value {
    let t = match n.tag_name().name() {
        "br" => "\u{b}",
        "tab" => "\t",
        _ => child(n, "t").and_then(|x| x.text()).unwrap_or_default(),
    };
    let start = *offset;
    *offset += t.encode_utf16().count();
    let mut item = json!({"kind":n.tag_name().name(),"start":start,"end":*offset,"text":t});
    if let Some(style) = child(n, "rPr") {
        item["style"] = style_part(style, 5);
    }
    if is(n, "fld") {
        item["field"] = props(n);
    }
    item
}

pub(super) fn spreadsheet_runs(n: Node) -> Option<Value> {
    let mut len = 0;
    let runs: Vec<_> = n
        .children()
        .filter(|x| is(*x, "r"))
        .map(|r| run(r, &mut len))
        .collect();
    if runs.is_empty() {
        None
    } else {
        Some(json!({"utf16_len":len,"runs":runs}))
    }
}

pub(super) fn body(n: Node, nav: &mut crate::navigation::Part<'_>) -> Value {
    let mut offset = 0;
    let mut paragraphs = vec![];
    for p in n.children().filter(|x| is(*x, "p")) {
        if !paragraphs.is_empty() {
            offset += 1;
        }
        let start = offset;
        let runs: Vec<_> = p
            .children()
            .filter(|x| x.is_element() && matches!(x.tag_name().name(), "r" | "fld" | "br" | "tab"))
            .map(|x| {
                let mut item = run(x, &mut offset);
                if let Some(style) = child(x, "rPr") {
                    nav.drawing(style, &mut item);
                }
                item
            })
            .collect();
        paragraphs.push(json!({"start":start,"end":offset,"runs":runs,
            "style":child(p,"pPr").map(|x|style_part(x,5)),
            "end_style":child(p,"endParaRPr").map(|x|style_part(x,4))}));
    }
    json!({"paragraphs":paragraphs,"utf16_len":offset,"body":child(n,"bodyPr").map(|x|style_part(x,3))})
}

#[test]
fn breaks_and_fields() {
    let xml = r#"<txBody><p><r><t>𠮟</t></r><br/><fld id="3" type="slidenum"><t>7</t></fld></p><p><r><t>字</t></r></p></txBody>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let data = body(
        doc.root_element(),
        &mut crate::navigation::Navigation::new().part(&Default::default()),
    );
    assert_eq!(data["utf16_len"], 6);
    let f = &data["paragraphs"][0]["runs"][2];
    assert_eq!(f["start"], 3);
    assert_eq!(f["field"]["type"], "slidenum");
    assert_eq!(data["paragraphs"][1]["start"], 5);
}
