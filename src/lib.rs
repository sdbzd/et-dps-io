//! Read-only, content-detected document inspection.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::io::{Cursor, Read};
use std::path::Path;

mod charts;
mod navigation;
mod ppt;
mod pptx;
mod sheet;
mod worksheet;
mod xmltext;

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
            let mut book = sheet::xls(data, &stream(&mut c, name)?)?;
            sheet::pivot::attach(&mut c, &mut book)?;
            book
        } else {
            let pictures = if c.is_stream("/Pictures") {
                stream(&mut c, "/Pictures")?
            } else {
                Vec::new()
            };
            let mut deck = ppt::read(
                &stream(&mut c, "/PowerPoint Document")?,
                &stream(&mut c, "/Current User")?,
                &pictures,
            )?;
            deck["pictures"] = ppt::pictures(&pictures)?;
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
            let mut book = sheet::xlsx(data)?;
            charts::workbook(&mut zip, &mut book)?;
            book
        } else {
            pptx::read(&mut zip)?
        }
    } else {
        bail!("unknown container");
    };
    out["scope"] = json!("partial");
    Ok(out)
}

/// Extract only raster images linked by current slide or master shapes.
/// The caller supplies a new directory. Never overwrite a previous export.
pub fn extract_images(source: impl AsRef<Path>, directory: impl AsRef<Path>) -> Result<Value> {
    use std::collections::BTreeMap;
    use std::fs::{self, File};
    use std::io::Write;
    let mut data = Vec::new();
    File::open(source)?.take(LIMIT + 1).read_to_end(&mut data)?;
    let deck = inspect(&data)?;
    ensure!(deck["format"] == "PPT", "requires a binary DPS, DPT or PPT");
    let mut compound = cfb::CompoundFile::open(Cursor::new(data.as_slice()))?;
    let raw = if compound.is_stream("/Pictures") {
        stream(&mut compound, "/Pictures")?
    } else {
        vec![]
    };
    let mut linked: BTreeMap<usize, Vec<Value>> = BTreeMap::new();
    let mut unresolved = vec![];
    for list in ["slides", "masters"] {
        for (page_number, page) in deck[list].as_array().context("pages")?.iter().enumerate() {
            for shape in page["shapes"].as_array().context("shapes")? {
                if let Some(refs) = shape["picture_refs"].as_array() {
                    for item in refs {
                        let usage = json!({"collection":list,"number":page_number+1,"id":page["id"],
                            "shape":shape["id"],"role":item["role"],"slot":item["slot"]});
                        if let Some(i) = item["picture_index"].as_u64() {
                            linked.entry(i as usize).or_default().push(usage);
                        } else {
                            unresolved.push(usage);
                        }
                    }
                }
            }
        }
    }
    let root = directory.as_ref();
    fs::create_dir(root).context("supply a new output directory")?;
    let mut items = vec![];
    let mut exported = 0;
    for (index, uses) in linked {
        let meta = &deck["pictures"][index];
        let mut item = json!({"picture_index":index,"uses":uses,"encoding":meta["encoding"]});
        if let (Some(start), Some(size)) = (
            meta["payload_offset"].as_u64(),
            meta["payload_size"].as_u64(),
        ) {
            let bytes = raw
                .get(start as usize..(start + size) as usize)
                .context("bad picture bounds")?;
            let suffix = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                Some("png")
            } else if bytes.starts_with(&[255, 216, 255]) {
                Some("jpg")
            } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
                Some("gif")
            } else {
                None
            };
            if let Some(suffix) = suffix {
                let name = format!("image-{:04}.{suffix}", index + 1);
                File::create_new(root.join(&name))?.write_all(bytes)?;
                item["file"] = json!(name);
                item["bytes"] = json!(size);
                exported += 1;
            }
        }
        items.push(item);
    }
    let manifest = json!({"exported":exported,"images":items,"unresolved":unresolved});
    serde_json::to_writer_pretty(File::create_new(root.join("manifest.json"))?, &manifest)?;
    Ok(manifest)
}
