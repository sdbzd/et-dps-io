//! Read formatting changes from the BIFF8 SST without creating another
//! copy of every string. A CONTINUE inside text carries a new width byte.
//! At other boundaries the data resumes directly.
use super::u16at;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

struct Input<'a> {
    part: &'a [u8],
    next: &'a [u8],
}
impl Input<'_> {
    fn advance(&mut self) -> Result<()> {
        let header = self.next.get(..4).context("missing SST continuation")?;
        ensure!(u16at(header) == 0x3c, "expected SST continuation");
        let end = 4 + u16at(&header[2..]) as usize;
        self.part = self.next.get(4..end).context("short SST continuation")?;
        self.next = &self.next[end..];
        ensure!(!self.part.is_empty(), "empty SST continuation");
        Ok(())
    }
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0; N];
        for v in &mut out {
            if self.part.is_empty() {
                self.advance()?;
            }
            *v = self.part[0];
            self.part = &self.part[1..];
        }
        Ok(out)
    }
    fn skip(&mut self, mut n: usize) -> Result<()> {
        while n > 0 {
            if self.part.is_empty() {
                self.advance()?;
            }
            let k = n.min(self.part.len());
            self.part = &self.part[k..];
            n -= k;
        }
        Ok(())
    }
    fn text(&mut self, mut n: usize, mut wide: bool) -> Result<()> {
        while n > 0 {
            if self.part.is_empty() {
                self.advance()?;
                wide = self.bytes::<1>()?[0] & 1 != 0;
                if self.part.is_empty() {
                    continue;
                }
            }
            let width = if wide { 2 } else { 1 };
            let k = n.min(self.part.len() / width);
            ensure!(k > 0, "split SST code unit");
            self.part = &self.part[k * width..];
            n -= k;
        }
        Ok(())
    }
}

pub(super) fn parse(part: &[u8], next: &[u8]) -> Result<BTreeMap<u32, Value>> {
    let mut input = Input { part, next };
    let total = u32::from_le_bytes(input.bytes()?);
    let unique = u32::from_le_bytes(input.bytes()?);
    ensure!(
        unique <= total && unique as usize <= (part.len() + next.len()) / 3,
        "SST count"
    );
    let mut result = BTreeMap::new();
    let mut remaining = 500_000usize;
    for id in 0..unique {
        let n = u16::from_le_bytes(input.bytes()?) as usize;
        let flags = input.bytes::<1>()?[0];
        let count = if flags & 8 != 0 {
            u16::from_le_bytes(input.bytes()?) as usize
        } else {
            0
        };
        let extra = if flags & 4 != 0 {
            u32::from_le_bytes(input.bytes()?) as usize
        } else {
            0
        };
        input.text(n, flags & 1 != 0)?;
        if count > 0 {
            remaining = remaining.checked_sub(count).context("SST run limit")?;
            let mut changes = Vec::with_capacity(count);
            for _ in 0..count {
                let start = u16::from_le_bytes(input.bytes()?) as usize;
                let font = u16::from_le_bytes(input.bytes()?);
                ensure!(
                    start <= n && changes.last().is_none_or(|&(prev, _)| prev < start),
                    "SST run order"
                );
                changes.push((start, font));
            }
            let runs:Vec<_>=changes.iter().enumerate().map(|(i,(start,font))|{
                json!({"start":start,"end":changes.get(i+1).map(|p|p.0).unwrap_or(n),"font":font})
            }).collect();
            result.insert(id, json!({"utf16_len":n,"runs":runs}));
        }
        input.skip(extra)?;
    }
    Ok(result)
}

#[test]
fn split_text_and_format() {
    let head = [1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 8, 1, 0, b'A'];
    // Second character is wide. The next continuation is inside the
    // formatting record, so its first byte is data, not a flag.
    let rest = [0x3c, 0, 5, 0, 1, 0x2d, 0x4e, 1, 0, 0x3c, 0, 2, 0, 9, 0];
    let rich = parse(&head, &rest).unwrap();
    assert_eq!(rich[&0]["runs"], json!([{"start":1,"end":2,"font":9}]));
    for end in 0..rest.len() {
        assert!(parse(&head, &rest[..end]).is_err());
    }
}
