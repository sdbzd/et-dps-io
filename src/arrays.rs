//! Decode a lone BIFF PtgArray and its PtgExtraArray without interpreting
//! other expression tokens. Formula elements are stored in row-major order.
use super::{string8, u16at};
use anyhow::{bail, ensure, Context, Result};

fn take<'a>(b: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let v = b.get(..len).context("short array constant")?;
    *b = &b[len..];
    Ok(v)
}

fn element(raw: &mut &[u8]) -> Result<String> {
    let tag = take(raw, 1)?[0];
    if tag == 2 {
        let len = u16at(take(raw, 2)?) as usize;
        let flags = *raw.first().context("array text flags")?;
        ensure!(flags <= 1, "array text encoding");
        let s = string8(take(raw, 1 + len * (1 + flags as usize))?, len)?;
        return Ok(format!("\"{}\"", s.replace('"', "\"\"")));
    }
    let value = take(raw, 8)?;
    Ok(match tag {
        0 => String::new(),
        1 => {
            let x = f64::from_le_bytes(value.try_into()?);
            ensure!(x.is_finite(), "non-finite formula constant");
            x.to_string()
        }
        4 => if value[0] != 0 { "TRUE" } else { "FALSE" }.to_string(),
        16 => match value[0] {
            0 => "#NULL!",
            7 => "#DIV/0!",
            15 => "#VALUE!",
            23 => "#REF!",
            29 => "#NAME?",
            36 => "#NUM!",
            42 => "#N/A",
            _ => bail!("unknown array error"),
        }
        .to_string(),
        _ => bail!("unknown array element"),
    })
}

pub(super) fn constant(mut raw: &[u8]) -> Result<String> {
    let head = take(&mut raw, 3)?;
    let columns = head[0] as usize + 1;
    let rows = u16at(&head[1..]) as usize + 1;
    ensure!(
        columns * rows <= raw.len() / 4,
        "array dimensions exceed data"
    );
    let mut text = String::from("={");
    for r in 0..rows {
        if r > 0 {
            text.push(';');
        }
        for c in 0..columns {
            if c > 0 {
                text.push(',');
            }
            text.push_str(&element(&mut raw)?);
        }
    }
    ensure!(raw.is_empty(), "unexpected array data");
    text.push('}');
    Ok(text)
}

#[test]
fn mixed_literals() {
    let mut b = vec![
        2, 0, 0, 2, 2, 0, 0, b'x', b'"', 4, 1, 0, 0, 0, 0, 0, 0, 0, 16, 7, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(constant(&b).unwrap(), "={\"x\"\"\",TRUE,#DIV/0!}");
    b.pop();
    assert!(constant(&b).is_err());
    assert!(constant(&[255, 255, 255]).is_err());
}
