//! A fake `codex` for the login tests (built as the `fake_codex` test target
//! without the libtest harness, and installed by `tests/mcp/common/mod.rs`
//! into a temporary `PATH` directory). `fake-codex.sh` covers every other
//! command. When cargo runs it as a test, without a `mcp` argument, it exits
//! at once and touches nothing.
//!
//! `mcp login --no-browser -- <name>` works as described in `fake_login.rs`.
//! Like Codex it also runs without a terminal, and a callback with a wrong
//! `state` ends the login. `mcp list --json` lists the OAuth servers `linear`
//! and `oauthy` with the `auth_status` in `<root>/fake-codex-auth` (`o_auth`
//! when there is none); the value `garbage` prints text that is no JSON.
//! Every call that reaches a command is logged to `<root>/fake-codex.log` as
//! one JSON object with its arguments. It refuses to run (exit 97) unless `CODEX_HOME` lies in a
//! directory marked by `.dalo-mcp-test-root` inside the system temp
//! directory.

#[path = "fake_login.rs"]
mod fake_login;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::json;

fn test_root() -> Option<PathBuf> {
    let home = fs::canonicalize(std::env::var_os("CODEX_HOME")?).ok()?;
    let temp = fs::canonicalize(std::env::temp_dir()).ok()?;
    home.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(&temp) && *dir != temp)
        .find(|dir| dir.join(".dalo-mcp-test-root").is_file())
        .map(PathBuf::from)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("mcp") {
        return ExitCode::SUCCESS;
    }
    let Some(root) = test_root() else {
        eprintln!("fake codex refuses to run: CODEX_HOME is not inside a test root");
        return ExitCode::from(97);
    };
    log(&root, &args);
    match args.get(1).map(String::as_str) {
        Some("login") => {}
        Some("list") if args[2..] == ["--json"] => return list(&root),
        _ => return ExitCode::from(98),
    }
    fake_login::run(
        &root,
        &args,
        &fake_login::Style {
            host: "127.0.0.1",
            path: "/callback/x1",
            hyperlink: false,
            wrong_state_ends: true,
        },
    )
}

fn log(root: &Path, args: &[String]) {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("fake-codex.log"))
        .expect("open the fake codex log");
    writeln!(file, "{}", json!({"args": args})).expect("write the fake codex log");
}

/// `mcp list --json`: the listing of the configured OAuth servers.
fn list(root: &Path) -> ExitCode {
    let status = fs::read_to_string(root.join("fake-codex-auth")).unwrap_or_default();
    let status = status.trim();
    if status == "garbage" {
        println!("this is not a listing");
        return ExitCode::SUCCESS;
    }
    let status = if status.is_empty() { "o_auth" } else { status };
    let servers: Vec<_> = ["linear", "oauthy"]
        .iter()
        .map(|name| {
            json!({
                "name": name,
                "transport": {"type": "streamable_http"},
                "auth_status": status,
            })
        })
        .collect();
    println!("{}", serde_json::Value::Array(servers));
    ExitCode::SUCCESS
}
