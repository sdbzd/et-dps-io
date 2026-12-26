//! Read-only, content-detected document inspection.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::io::{Cursor, Read};
use std::path::Path;

mod ppt;
mod pptx;
mod sheet;

const LIMIT: u64 = 64 * 1024 * 1024;

pub fn read(path: impl AsRef<Path>) -> Result<Value> {
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut data)?;
    inspect(&data)
}

fn stream(cfb: &mut cfb::CompoundFile<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    cfb.open_stream(name)?
        .take(LIMIT + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= LIMIT, "stream limit");
    Ok(data)
}

pub fn inspect(data: &[u8]) -> Result<Value> {
    ensure!(data.len() as u64 <= LIMIT, "input limit");
    let mut out = if data.starts_with(&[208, 207, 17, 224, 161, 177, 26, 225]) {
        let mut c = cfb::CompoundFile::open(Cursor::new(data))?;
        ensure!(!c.is_stream("/EncryptedPackage"), "encrypted package");
        let book = ["/Workbook", "/Book"].into_iter().find(|p| c.is_stream(p));
        let deck = c.is_stream("/PowerPoint Document");
        ensure!(book.is_some() != deck, "unknown or ambiguous CFB");
        if let Some(name) = book {
            sheet::xls(data, &stream(&mut c, name)?)?
        } else {
            let mut deck = ppt::read(
                &stream(&mut c, "/PowerPoint Document")?,
                &stream(&mut c, "/Current User")?,
            )?;
            deck["pictures"] = if c.is_stream("/Pictures") {
                ppt::pictures(&stream(&mut c, "/Pictures")?)?
            } else {
                json!([])
            };
            deck
        }
    } else if data.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(Cursor::new(data))?;
        let mut names = std::collections::HashSet::new();
        let mut total = 0u64;
        ensure!(zip.len() <= 10000, "entry limit");
        for i in 0..zip.len() {
            let f = zip.by_index(i)?;
            total = total.checked_add(f.size()).context("size overflow")?;
            ensure!(
                total <= 2 * LIMIT && names.insert(f.name()?.into_owned()),
                "package size or duplicate part"
            );
        }
        let book = names.contains("xl/workbook.xml");
        ensure!(
            names.contains("[Content_Types].xml") && book != names.contains("ppt/presentation.xml"),
            "unknown or ambiguous package"
        );
        if book {
            sheet::xlsx(data)?
        } else {
            pptx::read(&mut zip)?
        }
    } else {
        bail!("unknown container");
    };
    out["scope"] = json!("partial");
    Ok(out)
}
