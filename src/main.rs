use serde_json::json;
use std::process::ExitCode;
fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_none() {
        eprintln!("usage: et-dps-io FILE ...");
        return ExitCode::from(2);
    }
    if args.peek().is_some_and(|x| x == "--extract-images") {
        args.next();
        let (Some(dir), Some(source), None) = (args.next(), args.next(), args.next()) else {
            eprintln!("usage: et-dps-io --extract-images NEW_DIRECTORY FILE");
            return ExitCode::from(2);
        };
        return match et_dps_io::extract_images(source, dir) {
            Ok(m) => {
                println!(
                    "{}",
                    json!({"exported":m["exported"],"unresolved":m["unresolved"].as_array().unwrap().len()})
                );
                ExitCode::SUCCESS
            }
            Err(e) => {
                println!("{}", json!({"error":format!("{e:#}")}));
                ExitCode::FAILURE
            }
        };
    }
    let mut failed = false;
    for file in args {
        let mut result = et_dps_io::read(&file).unwrap_or_else(|error| {
            failed = true;
            json!({"error":format!("{error:#}")})
        });
        result["file"] = json!(file.to_string_lossy());
        println!("{result}");
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
