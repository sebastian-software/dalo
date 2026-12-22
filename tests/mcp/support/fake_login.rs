//! `mcp login --no-browser -- <name>` of the fake harness CLIs: a real
//! loopback listener, an authorization URL in terminal output, and an exit
//! when the callback arrives.
//!
//! Every call is logged to `<root>/fake-login.log` as JSON lines: one
//! `start` with the process IDs, one `connection` per accepted connection and
//! one `request` per callback with its raw target and `Host`. Directives in `<root>/fake-login-mode`, one per line:
//!
//! - `fail`: exit 1 before any URL;
//! - `exit-zero`: exit 0 without a URL;
//! - `no-url`: show no URL and keep running;
//! - `give-up <millis>`: exit 1 that long after the URL;
//! - `succeed <millis>`: exit 0 that long after the URL, without a callback,
//!   as after a sign-in in a browser on the same machine;
//! - `delay-exit <millis>`: end that much later after answering a callback;
//! - `close-listener`: keep running, but stop listening;
//! - `reject`: answer a valid callback with 400 and keep waiting;
//! - `hang`: take a callback without ever answering or ending;
//! - `fail-after-callback`: answer it and exit 1;
//! - `redirect`: answer it with a redirect to its own address and listen for
//!   a moment longer, so a followed redirect is logged;
//! - `wrapper`: do all this in a child process, as the npm launcher of a
//!   harness does;
//! - `linger`: leave a process behind that keeps the terminal open.
//!
//! The output holds canary strings that must never reach Dalo's output or
//! store. No process outlives [`LIFETIME`].

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Upper bound for every fake process, in case a test fails to end it.
const LIFETIME: Duration = Duration::from_secs(60);
const CHILD: &str = "FAKE_LOGIN_CHILD";

/// How a harness differs from the other.
pub struct Style {
    /// The host of the redirect address.
    pub host: &'static str,
    /// The path of the redirect address.
    pub path: &'static str,
    /// Whether the URL is a terminal hyperlink with a shortened label.
    pub hyperlink: bool,
    /// Whether a callback with a wrong `state` ends the login.
    pub wrong_state_ends: bool,
}

fn log(root: &Path, line: &Value) {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("fake-login.log"))
        .expect("open the fake login log");
    // In one write: a login that is ended kills this process at any time.
    file.write_all(format!("{line}\n").as_bytes())
        .expect("write the fake login log");
}

/// Runs the login; `args` are the arguments after the program name.
pub fn run(root: &Path, args: &[String], style: &Style) -> ExitCode {
    let mode = fs::read_to_string(root.join("fake-login-mode")).unwrap_or_default();
    let has = |directive: &str| mode.lines().any(|line| line == directive);
    let child = std::env::var(CHILD).unwrap_or_default();
    if child == "linger" {
        std::thread::sleep(LIFETIME);
        return ExitCode::SUCCESS;
    }
    log(
        root,
        &json!({
            "event": "start",
            "args": args,
            "pid": std::process::id(),
            "parent": std::os::unix::process::parent_id(),
            "cwd": std::env::current_dir().ok(),
            "claude_config_dir": std::env::var("CLAUDE_CONFIG_DIR").ok(),
            "codex_home": std::env::var("CODEX_HOME").ok(),
        }),
    );
    if args.len() != 5 || args[..4] != ["mcp", "login", "--no-browser", "--"] {
        eprintln!("unexpected arguments");
        return ExitCode::from(98);
    }
    let again = |role: &str| {
        Command::new(std::env::current_exe().expect("the fake"))
            .args(args)
            .env(CHILD, role)
            .spawn()
            .expect("start a child")
    };
    if has("wrapper") && child.is_empty() {
        let status = again("wrapped").wait().expect("wait for the child");
        return ExitCode::from(u8::try_from(status.code().unwrap_or(1)).unwrap_or(1));
    }
    if has("linger") {
        log(
            root,
            &json!({"event": "linger", "pid": again("linger").id()}),
        );
    }
    print!("CANARY_FAKE_LOGIN_OUTPUT\r\n");
    if has("fail") {
        return ExitCode::from(1);
    }
    if has("exit-zero") {
        return ExitCode::SUCCESS;
    }
    if has("no-url") {
        std::io::stdout().flush().expect("flush");
        std::thread::sleep(LIFETIME);
        return ExitCode::from(1);
    }
    serve(root, style, &mode)
}

fn serve(root: &Path, style: &Style, mode: &str) -> ExitCode {
    let has = |directive: &str| mode.lines().any(|line| line == directive);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    // Unique per login, with characters that need escaping.
    let state = format!("st+{port}/{}", std::process::id());
    let encoded = state.replace('+', "%2B").replace('/', "%2F");
    let redirect = format!("http://{}:{port}{}", style.host, style.path)
        .replace(':', "%3A")
        .replace('/', "%2F");
    let url = format!(
        "https://auth.example.test/authorize?client_id=c&state={encoded}&redirect_uri={redirect}&scope=read+write"
    );
    print!("See https://docs.example.test/login for help.\r\n\x1b[1mOpen this URL:\x1b[0m\r\n");
    if style.hyperlink {
        print!("\x1b]8;;{url}\x1b\\https://auth.example.test/\u{2026}\x1b]8;;\x1b\\\r\n");
    } else {
        print!("\x1b[4;34m{url}\x1b[0m\r\n");
    }
    std::io::stdout().flush().expect("flush");
    let start = Instant::now();
    let succeed = millis(mode, "succeed");
    let lifetime = succeed
        .or_else(|| millis(mode, "give-up"))
        .map_or(LIFETIME, Duration::from_millis);
    if has("close-listener") {
        drop(listener);
        std::thread::sleep(lifetime);
        return ExitCode::from(1);
    }
    listener.set_nonblocking(true).expect("nonblocking");
    while start.elapsed() < lifetime {
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        };
        log(root, &json!({"event": "connection"}));
        stream.set_nonblocking(false).expect("blocking");
        let Some((target, host)) = request(&mut stream) else {
            continue;
        };
        log(
            root,
            &json!({"event": "request", "target": target, "host": host}),
        );
        if has("hang") {
            std::thread::sleep(lifetime);
            return ExitCode::from(1);
        }
        let expected = target.starts_with(&format!("{}?", style.path))
            && target
                .split(['?', '&'])
                .any(|pair| pair == format!("state={encoded}"));
        if !expected || has("reject") {
            respond(&mut stream, "400 Bad Request", "");
            if !expected && style.wrong_state_ends {
                return ExitCode::from(1);
            }
            continue;
        }
        if has("redirect") {
            let location = format!("Location: http://127.0.0.1:{port}/followed\r\n");
            respond(&mut stream, "302 Found", &location);
            drop(stream);
            let end = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < end {
                if listener.accept().is_ok() {
                    log(root, &json!({"event": "connection"}));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            return ExitCode::SUCCESS;
        } else {
            respond(&mut stream, "200 OK", "");
        }
        // Like the harnesses: the login ends a moment after the answer.
        let delay = millis(mode, "delay-exit").unwrap_or(0);
        std::thread::sleep(Duration::from_millis(50 + delay));
        let denied = target.contains("error=");
        return ExitCode::from(u8::from(denied || has("fail-after-callback")));
    }
    ExitCode::from(u8::from(succeed.is_none()))
}

/// The number of a directive such as `give-up 300`.
fn millis(mode: &str, directive: &str) -> Option<u64> {
    mode.lines().find_map(|line| {
        line.strip_prefix(directive)?
            .strip_prefix(' ')?
            .parse()
            .ok()
    })
}

/// The target and the `Host` of a request.
fn request(stream: &mut TcpStream) -> Option<(String, String)> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    while !bytes.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        bytes.push(byte[0]);
    }
    let text = String::from_utf8(bytes).ok()?;
    let target = text.lines().next()?.split(' ').nth(1)?.to_owned();
    let host = text
        .lines()
        .find_map(|line| line.strip_prefix("Host: "))?
        .to_owned();
    Some((target, host))
}

fn respond(stream: &mut TcpStream, status: &str, headers: &str) {
    let body = "CANARY_FAKE_LOGIN_ANSWER";
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}
