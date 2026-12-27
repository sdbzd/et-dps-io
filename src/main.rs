use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;

const HELP: &str = "ET & DPS IO  表格与演示文稿只读解析器

使用方法
  et-dps-io [--] FILE [FILE ...]
  et-dps-io --extract-images NEW_DIRECTORY FILE
  et-dps-io --version
  et-dps-io --help

读取 ET、ETT、XLS、XLSX、DPS、DPT、PPT、PPTX。每个文件输出一行 UTF-8 JSON。
文件名与选项相同时，在文件列表前加 --。批量读取中遇到坏文件会继续。
图片导出仅支持二进制 DPS、DPT、PPT。请指定尚不存在的目录。
退出码 0 表示成功，1 表示读取或写入失败，2 表示参数有误。";

fn usage() -> ExitCode {
    let _ = writeln!(io::stderr().lock(), "{HELP}");
    ExitCode::from(2)
}

// Explicitly flush each record. Broken pipes and full disks are output
// errors, not panics, and a consumer can read one file at a time.
fn record(out: &mut impl Write, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

fn summary(manifest: Value) -> Result<Value> {
    let unresolved = manifest["unresolved"].as_array().context("image report")?;
    Ok(json!({"exported":manifest["exported"],"unresolved":unresolved.len()}))
}

fn run(args: &[OsString], out: &mut impl Write) -> Result<ExitCode> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(usage());
    };
    if first == "--version" || first == "--help" {
        if !rest.is_empty() {
            return Ok(usage());
        }
        if first == "--version" {
            writeln!(out, "et-dps-io {}", env!("CARGO_PKG_VERSION"))?;
        } else {
            writeln!(out, "{HELP}")?;
        }
        out.flush()?;
        return Ok(ExitCode::SUCCESS);
    }
    if first == "--extract-images" {
        let [dir, source] = rest else {
            return Ok(usage());
        };
        let result = et_dps_io::extract_images(source, dir).and_then(summary);
        return match result {
            Ok(report) => {
                record(out, &report)?;
                Ok(ExitCode::SUCCESS)
            }
            Err(error) => {
                record(out, &json!({"error":format!("{error:#}")}))?;
                Ok(ExitCode::FAILURE)
            }
        };
    }
    let files = if first == "--" {
        if rest.is_empty() {
            return Ok(usage());
        }
        rest
    } else if first.as_encoded_bytes().starts_with(b"--") {
        return Ok(usage());
    } else {
        args
    };
    let mut status = ExitCode::SUCCESS;
    for file in files {
        let mut result = et_dps_io::read(file).unwrap_or_else(|error| {
            status = ExitCode::FAILURE;
            json!({"error":format!("{error:#}")})
        });
        result["file"] = json!(file.to_string_lossy());
        record(out, &result)?;
    }
    Ok(status)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut out = io::BufWriter::new(io::stdout().lock());
    run(&args, &mut out).unwrap_or_else(|error| {
        let _ = writeln!(io::stderr().lock(), "写入输出失败（{error}）");
        ExitCode::FAILURE
    })
}
