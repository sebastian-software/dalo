//! A fake `codex` for the login tests (built as the `fake_codex` test target
//! without the libtest harness, and installed by `tests/mcp/common/mod.rs`
//! into a temporary `PATH` directory). `fake-codex.sh` covers every other
//! command. When cargo runs it as a test, without a `mcp` argument, it exits
//! at once and touches nothing.
//!
//! Only `mcp login --no-browser -- <name>` works, see `fake_login.rs`. Like
//! Codex it also runs without a terminal, and a callback with a wrong `state`
//! ends the login. It refuses to run (exit 97) unless `CODEX_HOME` lies in a
//! directory marked by `.dalo-mcp-test-root` inside the system temp
//! directory.

#[path = "fake_login.rs"]
mod fake_login;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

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
    if args.get(1).map(String::as_str) != Some("login") {
        return ExitCode::from(98);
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
