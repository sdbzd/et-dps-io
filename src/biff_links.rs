//! [MS-XLS] HLink and HLinkTooltip, [MS-OSHARED] 2.3.7.
//! Keep links as saved data. Never resolve paths or activate OLE monikers.
use super::{addr, u16at};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::borrow::Cow;

const HLINK: u16 = 0x01b8;
const TIP: u16 = 0x0800;
const URL: [u8; 16] = [
    0xe0, 0xc9, 0xea, 0x79, 0xf9, 0xba, 0xce, 0x11, 0x8c, 0x82, 0, 0xaa, 0, 0x4b, 0xa9, 0x0b,
];
const FILE: [u8; 16] = [3, 3, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];

struct Input<'a>(&'a [u8]);
impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (first, rest) = self.0.split_at_checked(n).context("short hyperlink")?;
        self.0 = rest;
        Ok(first)
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16at(self.take(2)?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn string(&mut self) -> Result<String> {
        let n = (self.u32()? as usize)
            .checked_mul(2)
            .context("link length")?;
        terminated(self.take(n)?)
    }
    fn range(&mut self) -> Result<String> {
        let (r, s, c, d) = (self.u16()?, self.u16()?, self.u16()?, self.u16()?);
        ensure!(r <= s && c <= d && d < 256, "invalid link range");
        let first = addr((r.into(), c.into()));
        if (r, c) == (s, d) {
            Ok(first)
        } else {
            Ok(format!("{}:{}", first, addr((s.into(), d.into()))))
        }
    }
    fn url(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        let data = self.take(n)?;
        let end = data
            .chunks_exact(2)
            .position(|v| v == [0, 0])
            .context("unterminated URL")?
            * 2;
        // The optional 24-byte serialization suffix is binary, not UTF-16.
        ensure!(matches!(n - end - 2, 0 | 24), "invalid URL suffix");
        utf16(&data[..end])
    }
    fn file(&mut self, link: &mut Value) -> Result<()> {
        let levels = self.u16()?;
        let n = self.u32()? as usize;
        ensure!((1..=32767).contains(&n), "file name length");
        let ansi = self
            .take(n)?
            .strip_suffix(&[0])
            .context("unterminated file name")?;
        self.take(2)?; // endServer
        ensure!(self.u16()? == 0xdead, "file moniker version");
        self.take(20)?; // reserved
        let size = self.u32()? as usize;
        let name = if size != 0 {
            let mut ext = Input(self.take(size)?);
            let bytes = ext.u32()? as usize;
            ensure!(ext.u16()? == 3 && ext.0.len() == bytes, "file path size");
            utf16(ext.0)?
        } else if ansi.is_ascii() && !ansi.contains(&0) {
            std::str::from_utf8(ansi)?.to_owned()
        } else {
            // A workbook codepage does not identify the writer's ANSI codepage.
            link["path_bytes"] = json!(ansi);
            link["parent_levels"] = json!(levels);
            link["warning"] = json!("unknown file name codepage");
            return Ok(());
        };
        // A tiny record must not expand into an arbitrary number of "..\".
        ensure!(levels <= 256, "parent directory limit");
        link["target"] = json!(format!("{}{}", "..\\".repeat(levels.into()), name));
        Ok(())
    }
}

fn utf16(data: &[u8]) -> Result<String> {
    ensure!(data.len() % 2 == 0, "odd hyperlink string");
    let units = data.chunks_exact(2).map(u16at).collect::<Vec<_>>();
    ensure!(!units.contains(&0), "embedded hyperlink terminator");
    Ok(String::from_utf16(&units)?)
}
fn terminated(data: &[u8]) -> Result<String> {
    utf16(
        data.strip_suffix(&[0, 0])
            .context("unterminated hyperlink")?,
    )
}

fn contents(data: &[u8], link: &mut Value) -> Result<()> {
    let mut input = Input(data);
    link["range"] = json!(input.range()?);
    input.take(16)?; // CLSID of the writer, not the target moniker
    ensure!(input.u32()? == 2, "unknown hyperlink version");
    let flags = input.u32()?;
    link["flags"] = json!(flags);
    if flags & 0x10 != 0 {
        link["display"] = json!(input.string()?);
    }
    if flags & 0x80 != 0 {
        link["target_frame"] = json!(input.string()?);
    }
    match flags & 0x101 {
        0x101 => {
            link["kind"] = json!("string");
            link["target"] = json!(input.string()?);
        }
        1 => {
            let clsid = input.take(16)?;
            if clsid == URL {
                link["kind"] = json!("url");
                link["target"] = json!(input.url()?);
            } else if clsid == FILE {
                link["kind"] = json!("file");
                input.file(link)?;
            } else {
                link["moniker_bytes"] = json!(clsid);
                bail!("unsupported hyperlink moniker");
            }
        }
        0 if flags & 8 != 0 => link["kind"] = json!("internal"),
        _ => bail!("missing hyperlink target"),
    }
    if flags & 8 != 0 {
        link["location"] = json!(input.string()?);
    }
    if flags & 0x20 != 0 {
        input.take(16)?; // hyperlink GUID
    }
    if flags & 0x40 != 0 {
        input.take(8)?; // file creation time
    }
    ensure!(input.0.is_empty(), "extra hyperlink data");
    Ok(())
}

fn join<'a>(bytes: &'a [u8], mut next: &[u8]) -> Result<Cow<'a, [u8]>> {
    let mut data = Cow::Borrowed(bytes);
    while next.len() >= 4 && u16at(next) == 0x3c {
        let size = u16at(&next[2..]) as usize;
        ensure!(
            size > 0 && data.len() + size <= 256 * 1024,
            "hyperlink continuation limit"
        );
        data.to_mut()
            .extend_from_slice(next.get(4..4 + size).context("short link continuation")?);
        next = &next[4 + size..];
    }
    Ok(data)
}

fn tooltip(bytes: &[u8], prev: Option<&mut Value>) -> Result<()> {
    let link = prev.context("orphan tooltip")?;
    let mut input = Input(bytes);
    ensure!(
        input.u16()? == TIP && link["range"] == input.range()?,
        "tooltip range mismatch"
    );
    ensure!((4..=512).contains(&input.0.len()), "tooltip size");
    link["tooltip"] = json!(terminated(input.0)?);
    Ok(())
}

#[derive(Default)]
pub(super) struct Links {
    items: Vec<Value>,
    pending: bool,
    warnings: usize,
}
impl Links {
    pub(super) fn read(&mut self, tag: u16, bytes: &[u8], next: &[u8]) {
        match tag {
            HLINK => {
                self.pending = self.items.len() < 65536;
                if !self.pending {
                    self.warnings += 1;
                    return;
                }
                let mut item = json!({});
                if let Err(err) = join(bytes, next).and_then(|data| contents(&data, &mut item)) {
                    item["warning"] = json!(err.to_string());
                }
                self.items.push(item);
            }
            TIP => {
                if !self.pending || tooltip(bytes, self.items.last_mut()).is_err() {
                    self.warnings += 1;
                }
                self.pending = false;
            }
            0x3c => (),
            _ => self.pending = false,
        }
    }

    pub(super) fn write(self, sheet: &mut Value) {
        sheet["hyperlinks"] = Value::Array(self.items);
        if self.warnings > 0 {
            sheet["hyperlink_warnings"] = json!(self.warnings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(flags: u32) -> Vec<u8> {
        let mut data = vec![0, 0, 1, 0, 25, 0, 26, 0]; // Z1:AA2
        data.extend([0; 16]);
        data.extend(2u32.to_le_bytes());
        data.extend(flags.to_le_bytes());
        data
    }

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn text(data: &mut Vec<u8>, s: &str) {
        data.extend((s.encode_utf16().count() as u32 + 1).to_le_bytes());
        data.extend(wide(s));
        data.extend([0, 0]);
    }

    #[test]
    fn continuation_and_tooltip_match_exact_range() {
        let mut data = header(0x199);
        text(&mut data, "中文𠮟");
        text(&mut data, "_blank");
        text(&mut data, r"\\server\共享\表.et");
        text(&mut data, "'A B'!A1");
        let mut rest = vec![0x3c, 0];
        rest.extend(((data.len() - 37) as u16).to_le_bytes());
        rest.extend(&data[37..]);
        let mut links = Links::default();
        links.read(HLINK, &data[..37], &rest);
        links.read(0x3c, &rest[4..], &[]);
        let mut tip = TIP.to_le_bytes().to_vec();
        tip.extend(&data[..8]);
        tip.extend(wide("提示𠮟\0"));
        links.read(TIP, &tip, &[]);
        let first = &links.items[0];
        assert!(first.get("warning").is_none());
        assert_eq!(first["range"], "Z1:AA2");
        assert_eq!(first["display"], "中文𠮟");
        assert_eq!(first["target_frame"], "_blank");
        assert_eq!(first["target"], r"\\server\共享\表.et");
        assert_eq!(first["location"], "'A B'!A1");
        assert_eq!(first["tooltip"], "提示𠮟");
        links.read(HLINK, &data, &[]);
        tip[2] = 1;
        links.read(TIP, &tip, &[]);
        assert_eq!(links.warnings, 1);
        assert!(links.items[1].get("tooltip").is_none());
    }

    #[test]
    fn relative_and_unicode_file_monikers() {
        let mut data = header(1);
        data.extend(FILE);
        data.extend(1u16.to_le_bytes());
        data.extend(7u32.to_le_bytes());
        data.extend(b"ABC.ET\0");
        data.extend([0xff, 0xff, 0xad, 0xde]);
        data.extend([0; 20]);
        let mut short = data.clone();
        short.extend(0u32.to_le_bytes());
        let mut link = json!({});
        contents(&short, &mut link).unwrap();
        assert_eq!(link["target"], r"..\ABC.ET");
        let name = wide("中文.ET");
        data.extend((name.len() as u32 + 6).to_le_bytes());
        data.extend((name.len() as u32).to_le_bytes());
        data.extend(3u16.to_le_bytes());
        data.extend(name);
        contents(&data, &mut link).unwrap();
        assert_eq!(link["target"], r"..\中文.ET");
        for end in 0..data.len() {
            assert!(contents(&data[..end], &mut json!({})).is_err());
        }
    }

    #[test]
    fn unsupported_and_bad_lengths_are_local() {
        let mut links = Links::default();
        let mut data = header(1);
        data.extend([0; 16]);
        links.read(HLINK, &data, &[]);
        let mut broken = header(1);
        broken.extend(URL);
        broken.extend(u32::MAX.to_le_bytes());
        links.read(HLINK, &broken, &[]);
        let mut local = header(8);
        text(&mut local, "Sheet2!A1");
        links.read(HLINK, &local, &[]);
        assert!(links.items[0]["warning"].is_string());
        assert!(links.items[1]["warning"].is_string());
        assert_eq!(links.items[2]["location"], "Sheet2!A1");
        assert!(links.items[2].get("target").is_none());
    }
}
