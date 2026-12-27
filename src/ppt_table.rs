//! Binary tables are OfficeArt groups. Use local coordinates, not drawing
//! order or the projected page box (the entire table can be rotated).
use serde_json::{json, Value};
use std::collections::HashMap;

fn rect(v: &Value) -> Option<[i64; 4]> {
    let [l, t, r, b] = v.as_array()?.as_slice() else {
        return None;
    };
    Some([l.as_i64()?, t.as_i64()?, r.as_i64()?, b.as_i64()?])
}

fn grid(group: &Value, children: &[usize], shapes: &[Value]) -> Option<(Value, Value)> {
    let [left, top, right, bottom] = rect(&group["group_bounds"])?;
    let mut cells = Vec::new();
    for &index in children {
        let child = &shapes[index];
        match child["type"].as_u64()? {
            20 => continue, // border
            1 if child.get("unresolved_text").is_none() => (),
            _ => return None,
        }
        let [x, y, r, b] = rect(&child["child_anchor"])?;
        if x >= r || y >= b {
            return None;
        }
        cells.push((y, x, r, b, index));
    }
    cells.sort_unstable();
    let mut rows = Vec::new();
    let mut ids = Vec::new();
    let mut edges = Vec::new();
    let mut y = top;
    for row in cells.chunk_by(|a, b| a.0 == b.0) {
        let mut values = Vec::new();
        let mut sources = Vec::new();
        let mut x = left;
        let end = row[0].3;
        for &(t, l, r, b, index) in row {
            if t != y || l != x || b != end {
                return None;
            }
            if rows.is_empty() {
                edges.push(r);
            } else if edges.get(values.len()) != Some(&r) {
                return None;
            }
            let cell = &shapes[index];
            values.push(json!(cell["text"].as_str().unwrap_or_default()));
            sources.push(cell["id"].clone());
            x = r;
        }
        if x != right || values.len() != edges.len() {
            return None;
        }
        rows.push(Value::Array(values));
        ids.push(Value::Array(sources));
        y = end;
    }
    if rows.is_empty() || y != bottom {
        return None;
    }
    Some((Value::Array(rows), Value::Array(ids)))
}

pub(super) fn bind(shapes: &mut [Value]) {
    let mut groups = HashMap::new();
    for (index, shape) in shapes.iter().enumerate() {
        if shape["is_table"] == true {
            if let Some(id) = shape["id"].as_u64() {
                groups.insert(id, (index, Vec::new()));
            }
        }
    }
    if groups.is_empty() {
        return;
    }
    for (index, shape) in shapes.iter().enumerate() {
        if let Some(id) = shape["group_id"].as_u64() {
            if let Some((_, children)) = groups.get_mut(&id) {
                children.push(index);
            }
        }
    }
    for (index, children) in groups.into_values() {
        if let Some((rows, ids)) = grid(&shapes[index], &children, shapes) {
            shapes[index]["table"] = rows;
            shapes[index]["table_shape_ids"] = ids;
        } else {
            shapes[index]["unresolved_table"] = json!(true);
        }
    }
}

#[test]
fn table_orders_cells_and_rejects_gaps() {
    let mut shapes = vec![
        json!({"id":1,"is_table":true,"group_bounds":[0,0,30,20]}),
        json!({"id":2,"group_id":1,"type":1,"child_anchor":[10,10,30,20],"text":"36"}),
        json!({"id":3,"group_id":1,"type":1,"child_anchor":[0,0,10,10],"text":"区域"}),
        json!({"id":4,"group_id":1,"type":20,"child_anchor":[0,0,30,0]}),
        json!({"id":5,"group_id":1,"type":1,"child_anchor":[10,0,30,10],"text":"合计"}),
        json!({"id":6,"group_id":1,"type":1,"child_anchor":[0,10,10,20]}),
    ];
    let mut incomplete = shapes[..5].to_vec();
    bind(&mut shapes);
    assert_eq!(shapes[0]["table"], json!([["区域", "合计"], ["", "36"]]));
    assert_eq!(shapes[0]["table_shape_ids"], json!([[3, 5], [6, 2]]));
    bind(&mut incomplete);
    assert_eq!(incomplete[0]["unresolved_table"], true);
    assert!(incomplete[0]["table"].is_null());
}
