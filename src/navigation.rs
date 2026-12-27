//! Read-only OOXML navigation. Only the current part's relationship table
//! can resolve an ID. Never pass hyperlink targets to the package reader.
use crate::pptx::{child, is};
use roxmltree::Node;
use serde_json::{json, Value};
use std::collections::HashMap;

type Links = HashMap<String, (String, String)>;

pub(crate) struct Navigation {
    // Package part -> persistent slide ID and one-based presentation order.
    slides: HashMap<String, (u32, usize)>,
    remaining: usize,
}

pub(crate) struct Part<'a> {
    refs: &'a Links,
    document: &'a mut Navigation,
}

impl Navigation {
    pub fn new() -> Self {
        Self {
            slides: HashMap::new(),
            remaining: 16 * 1024 * 1024,
        }
    }
    pub fn register(&mut self, path: &str, id: u32, number: usize) {
        self.slides.insert(path.to_owned(), (id, number));
    }
    pub fn part<'a>(&'a mut self, refs: &'a Links) -> Part<'a> {
        Part {
            refs,
            document: self,
        }
    }
}

fn attr(n: Node, link: &mut Value, from: &str, to: &str) {
    if let Some(value) = n.attribute(from) {
        link[to] = json!(value);
    }
}

impl Part<'_> {
    fn resolve(&mut self, n: Node, link: &mut Value, drawing: bool) {
        let rid = crate::pptx::relationship_id(n);
        if let Some(id) = rid {
            link["relationship"] = json!(id);
        }
        let action = n
            .attribute("action")
            .filter(|_| drawing)
            .unwrap_or_default();
        let command = action.split('?').next().unwrap_or_default();
        // Relative and custom jumps are commands. Old editors sometimes
        // leave a stale r:id on them after changing a fixed target.
        if matches!(
            command,
            "ppaction://hlinkshowjump" | "ppaction://customshow" | "ppaction://macro"
        ) {
            link["kind"] = json!("action");
            return;
        }
        let slide_jump = command == "ppaction://hlinksldjump";
        let external_jump = matches!(
            command,
            "ppaction://hlinkfile" | "ppaction://program" | "ppaction://hlinkpres"
        );
        let Some(id) = rid else {
            if link["location"].as_str().is_some_and(|s| !s.is_empty()) {
                link["kind"] = json!("internal");
            } else if !action.is_empty() {
                link["kind"] = json!("action");
                if slide_jump || external_jump {
                    link["warning"] = json!("missing relationship");
                }
            } else {
                link["warning"] = json!("missing destination");
            }
            return;
        };
        let Some((kind, target)) = self.refs.get(id) else {
            link["warning"] = json!("unresolved relationship");
            return;
        };
        match kind.as_str() {
            "slide" if drawing && !external_jump => {
                link["kind"] = json!("slide");
                if let Some(&(slide, number)) = self.document.slides.get(target) {
                    link["slide_id"] = json!(slide);
                    link["slide_number"] = json!(number);
                } else {
                    link["warning"] = json!("slide outside presentation order");
                }
            }
            "externalHyperlink" if !slide_jump => link["kind"] = json!("external"),
            "hyperlink" if !slide_jump && !external_jump => link["kind"] = json!("internal"),
            _ => {
                link["warning"] = json!("wrong relationship type");
                return;
            }
        }
        // Repeated references to one long relationship must not amplify
        // the input without limit. Preserve the ID even at the limit.
        if target.is_empty() {
            link["warning"] = json!("empty destination");
        } else if let Some(left) = self.document.remaining.checked_sub(target.len()) {
            self.document.remaining = left;
            link["target"] = json!(target);
        } else {
            link["warning"] = json!("hyperlink target limit");
        }
    }

    pub fn worksheet(&mut self, root: Node, sheet: &mut Value) {
        let mut items = Vec::new();
        if let Some(list) = child(root, "hyperlinks") {
            for n in list.children().filter(|x| is(*x, "hyperlink")) {
                let mut link = json!({"range":n.attribute("ref")});
                for (src, dest) in [
                    ("location", "location"),
                    ("display", "display"),
                    ("tooltip", "tooltip"),
                    ("targetFrame", "target_frame"),
                ] {
                    attr(n, &mut link, src, dest);
                }
                self.resolve(n, &mut link, false);
                items.push(link);
            }
        }
        sheet["hyperlinks"] = Value::Array(items);
    }

    pub fn drawing(&mut self, owner: Node, value: &mut Value) {
        let mut items = Vec::new();
        for n in owner.children().filter(|x| x.is_element()) {
            let trigger = match n.tag_name().name() {
                "hlinkClick" => "click",
                "hlinkHover" | "hlinkMouseOver" => "hover",
                _ => continue,
            };
            let mut link = json!({"trigger":trigger});
            for (src, dest) in [
                ("tooltip", "tooltip"),
                ("tgtFrame", "target_frame"),
                ("action", "action"),
                ("invalidUrl", "invalid_url"),
                ("history", "history"),
                ("highlightClick", "highlight_click"),
                ("endSnd", "end_sound"),
            ] {
                attr(n, &mut link, src, dest);
            }
            if let Some(jump) = n
                .attribute("action")
                .and_then(|a| a.strip_prefix("ppaction://hlinkshowjump?jump="))
            {
                link["jump"] = json!(jump);
            }
            self.resolve(n, &mut link, true);
            items.push(link);
        }
        if !items.is_empty() {
            value["hyperlinks"] = Value::Array(items);
        }
    }
}

#[test]
fn missing_or_wrong_relationship_never_binds() {
    let data = r#"<root xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><hlinkClick r:id="absent"/><hlinkHover r:id="image"/><hlinkClick r:id="limit"/></root>"#;
    let doc = roxmltree::Document::parse(data).unwrap();
    let refs = HashMap::from([
        ("image".into(), ("image".into(), "ppt/media/x.png".into())),
        (
            "limit".into(),
            ("externalHyperlink".into(), "https://example.invalid".into()),
        ),
    ]);
    let mut nav = Navigation::new();
    nav.remaining = 4;
    let mut value = json!({});
    nav.part(&refs).drawing(doc.root_element(), &mut value);
    let items = value["hyperlinks"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert!(items
        .iter()
        .all(|x| x["target"].is_null() && x["warning"].is_string()));
    assert_eq!(items[2]["relationship"], "limit");
}

#[test]
fn actions_require_compatible_links() {
    let data = r#"<root xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships" xmlns:e="urn:extension">
    <hlinkClick e:id="other" r:id="outside" action="ppaction://hlinksldjump"/>
    <hlinkClick action="ppaction://hlinkpres?slideindex=5"/>
    <hlinkClick r:id="outside" action="ppaction://customshow?id=7"/>
    <hlinkClick e:id="other" r:id="outside"/>
    </root>"#;
    let doc = roxmltree::Document::parse(data).unwrap();
    let refs = HashMap::from([(
        "outside".into(),
        ("externalHyperlink".into(), "https://example.invalid".into()),
    )]);
    let mut nav = Navigation::new();
    let mut value = json!({});
    nav.part(&refs).drawing(doc.root_element(), &mut value);
    let items = value["hyperlinks"].as_array().unwrap();
    assert_eq!(items[0]["warning"], "wrong relationship type");
    assert_eq!(items[1]["warning"], "missing relationship");
    assert_eq!(items[2]["kind"], "action");
    assert!(items[..3].iter().all(|x| x["target"].is_null()));
    assert_eq!(items[3]["target"], "https://example.invalid");
}
