use serde_json::json;
use std::process::ExitCode;
fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_none() {
        eprintln!("usage: et-dps-io FILE ...");
        return ExitCode::from(2);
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
