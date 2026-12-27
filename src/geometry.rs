//! Map OfficeArt shape anchors onto the slide without rounding intermediate groups.
use super::word;
use anyhow::Result;
use serde_json::{json, Value};

type Rect = [f64; 4];
#[derive(Clone, Copy)]
struct Matrix([f64; 6]);

impl Matrix {
    const ID: Self = Self([1., 0., 0., 1., 0., 0.]);
    fn point(self, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, tx, ty] = self.0;
        [a * x + c * y + tx, b * x + d * y + ty]
    }
    fn chain(self, inner: Self) -> Self {
        let [u, v, w, z, x, y] = inner.0;
        let [a, b, c, d, _, _] = self.0;
        let [tx, ty] = self.point(x, y);
        Self([
            a * u + c * v,
            b * u + d * v,
            a * w + c * z,
            b * w + d * z,
            tx,
            ty,
        ])
    }
    fn stretch([l, t, r, b]: Rect, [x, y, x2, y2]: Rect) -> Option<Self> {
        if r == l || t == b {
            return None;
        }
        let sx = (x2 - x) / (r - l);
        let sy = (y2 - y) / (b - t);
        Some(Self([sx, 0., 0., sy, x - l * sx, y - t * sy]))
    }
    fn orient([l, t, r, b]: Rect, flags: u64, degrees: f64) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        let dx = if flags & 0x40 != 0 { -1. } else { 1. };
        let dy = if flags & 0x80 != 0 { -1. } else { 1. };
        let (x, y) = ((l + r) / 2., (t + b) / 2.);
        Self([
            dx * c,
            dx * s,
            -dy * s,
            dy * c,
            x - dx * c * x + dy * s * y,
            y - dx * s * x - dy * c * y,
        ])
    }
}

#[derive(Clone, Copy)]
pub(super) struct Group {
    id: u64,
    to_page: Option<Matrix>,
}

pub(super) fn bounds(b: &[u8]) -> Result<[i32; 4]> {
    Ok([
        word(b, 0)? as i32,
        word(b, 4)? as i32,
        word(b, 8)? as i32,
        word(b, 12)? as i32,
    ])
}

fn rect(data: &Value) -> Option<Rect> {
    Some([
        data[0].as_f64()?,
        data[1].as_f64()?,
        data[2].as_f64()?,
        data[3].as_f64()?,
    ])
}

pub(super) fn place(shape: &mut Value, parent: Option<Group>) -> Option<Group> {
    let id = shape["id"].as_u64()?;
    let flags = shape["flags"].as_u64()?;
    if flags & 4 != 0 {
        return None;
    } // The patriarch is the page itself.
    let local = rect(&shape["group_bounds"]);
    let mut group = local.map(|_| Group { id, to_page: None });
    if let Some(p) = parent {
        shape["group_id"] = json!(p.id);
    }
    let (anchor, base) = if let Some(child) = rect(&shape["child_anchor"]) {
        (child, parent.and_then(|p| p.to_page))
    } else if let Some([top, left, right, bottom]) = rect(&shape["client_anchor"]) {
        ([left, top, right, bottom], Some(Matrix::ID))
    } else {
        return group;
    };
    let Some(base) = base else {
        shape["unresolved_geometry"] = json!(true);
        return group;
    };
    let m = base.chain(Matrix::orient(
        anchor,
        flags,
        shape["rotation_degrees"].as_f64().unwrap_or_default(),
    ));
    if !project(shape, anchor, m) {
        return group;
    }
    if let (Some(inner), Some(g)) = (local, &mut group) {
        g.to_page = Matrix::stretch(inner, anchor).map(|scale| m.chain(scale));
    }
    group
}

fn project(shape: &mut Value, anchor: Rect, m: Matrix) -> bool {
    let [x, y, r, b] = anchor;
    let corners = [m.point(x, y), m.point(r, y), m.point(r, b), m.point(x, b)];
    if !corners.iter().flatten().all(|p| p.is_finite()) {
        shape["unresolved_geometry"] = json!(true);
        return false;
    }
    let mut lo = corners[0];
    let mut hi = lo;
    for p in corners {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    shape["page_box"] = json!([lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]]);
    shape["page_corners"] = json!(corners);
    true
}

// DrawingML uses offset and extent, in EMU. Only convert to corner
// coordinates for the matrix operations, retaining the original box.
fn corners(b: &Value) -> Option<Rect> {
    let [x, y, w, h] = rect(b)?;
    Some([x, y, x + w, y + h])
}

pub(crate) fn xml_shapes(items: &mut [Value]) {
    fn visit(items: &mut [Value], base: Option<Matrix>, group: Option<&str>) {
        for item in items {
            if let Some(id) = group {
                item["group_id"] = json!(id);
            }
            let mut nested = None;
            if let (Some(base), Some(anchor)) = (base, corners(&item["box"])) {
                let mut flags = 0;
                if item["flip_h"] == true {
                    flags |= 0x40;
                }
                if item["flip_v"] == true {
                    flags |= 0x80;
                }
                let m = base.chain(Matrix::orient(
                    anchor,
                    flags,
                    item["rotation"].as_f64().unwrap_or_default(),
                ));
                if project(item, anchor, m) {
                    nested = corners(&item["child_box"])
                        .and_then(|b| Matrix::stretch(b, anchor))
                        .map(|scale| m.chain(scale));
                }
            } else if group.is_some() {
                item["unresolved_geometry"] = json!(true);
            }
            let id = item["id"].as_str().map(str::to_owned);
            if let Some(children) = item["children"].as_array_mut() {
                visit(children, nested, id.as_deref());
            }
        }
    }
    visit(items, Some(Matrix::ID), None);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirrored_nested_group() {
        let mut g = json!({"id":1,"flags":65,"group_bounds":[0,0,100,100],"client_anchor":[200,100,300,400]});
        let parent = place(&mut g, None);
        let mut sub =
            json!({"id":2,"flags":3,"group_bounds":[10,20,50,60],"child_anchor":[0,0,50,50]});
        let inner = place(&mut sub, parent);
        let mut leaf = json!({"id":3,"flags":2,"child_anchor":[10,20,20,40]});
        place(&mut leaf, inner);
        assert_eq!(leaf["page_box"], json!([275.0, 200.0, 25.0, 50.0]));
        assert_eq!(leaf["group_id"], 2);
    }
    #[test]
    fn invalid_space_and_rotated_shape() {
        let mut g =
            json!({"id":1,"flags":1,"group_bounds":[0,0,0,0],"client_anchor":[0,0,100,100]});
        let mut s = json!({"id":2,"flags":2,"child_anchor":[0,0,1,1]});
        place(&mut s, place(&mut g, None));
        assert!(s["page_box"].is_null());
        assert_eq!(s["unresolved_geometry"], true);
        let mut r = json!({"id":3,"flags":0,"rotation_degrees":90,"client_anchor":[0,0,60,20]});
        place(&mut r, None);
        for (i, x) in [20., -20., 20., 60.].into_iter().enumerate() {
            assert!((r["page_box"][i].as_f64().unwrap() - x).abs() < 1e-8);
        }
    }
}
