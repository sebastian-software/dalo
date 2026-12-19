//! The callback URL a person copies from the browser, and its delivery to
//! the harness that waits for it on this machine.
//!
//! The URL carries the authorization code. It is read from stdin only, is
//! never printed or stored, and no error quotes it.

use std::fmt;
use std::io::{self, IsTerminal, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use rustix::process::{Signal, getpid, kill_process};
use rustix::termios::{
    LocalModes, OptionalActions, SpecialCodeIndex, Termios, tcgetattr, tcsetattr,
};

use super::record::{CallbackAddress, Pending};
use super::url;

/// The longest callback URL.
const MAX_URL: usize = 8 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// For the answer of the harness.
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// For the rest of an answer whose status is known.
const REST_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a terminal has to be quiet after the line, in tenths of a second.
const QUIET: u8 = 2;
/// Upper bound for discarding input after the line.
const MAX_DISCARD: Duration = Duration::from_secs(1);
/// The part of an answer that is read.
const MAX_ANSWER: usize = 64 * 1024;

/// A callback URL that is well formed, not yet compared with a login.
pub(super) struct CallbackUrl(String);

impl fmt::Debug for CallbackUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CallbackUrl(<redacted>)")
    }
}

/// Reads the callback URL from stdin: everything, or one line of a terminal.
pub(super) fn read_stdin() -> io::Result<Vec<u8>> {
    let stdin = io::stdin().lock();
    if !stdin.is_terminal() {
        return read_capped(stdin);
    }
    // Not a warning: it belongs to the terminal, not to the report.
    let _ = write!(io::stderr(), "Callback URL (not shown): ");
    let line = read_hidden(&stdin);
    let _ = writeln!(io::stderr());
    match line? {
        Some(line) => Ok(line),
        None => {
            // What Ctrl-C does outside of the hidden input.
            let _ = kill_process(getpid(), Signal::INT);
            Err(io::ErrorKind::Interrupted.into())
        }
    }
}

/// Restores the terminal when the hidden input ends, with a line, an error or
/// Ctrl-C. A process that SIGTERM or SIGKILL ends restores nothing.
///
/// Before that it drops what arrives after the line until the terminal has
/// been quiet for [`QUIET`], for [`MAX_DISCARD`] at most, so the rest of a
/// paste is not left for the shell. Later input is the shell's.
struct Hidden<'a, T: AsFd> {
    terminal: &'a T,
    original: Termios,
    hidden: Termios,
}

impl<T: AsFd> Drop for Hidden<'_, T> {
    fn drop(&mut self) {
        // A read ends without input after a time in tenths of a second.
        self.hidden.special_codes[SpecialCodeIndex::VMIN] = 0;
        self.hidden.special_codes[SpecialCodeIndex::VTIME] = QUIET;
        if tcsetattr(self.terminal, OptionalActions::Now, &self.hidden).is_ok() {
            let end = Instant::now() + MAX_DISCARD;
            let mut buffer = [0u8; 256];
            while Instant::now() < end {
                match rustix::io::read(self.terminal, &mut buffer) {
                    Ok(0) => break,
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(_) => break,
                }
            }
        }
        let _ = tcsetattr(self.terminal, OptionalActions::Flush, &self.original);
    }
}

/// Reads one line of a terminal without showing it; `None` after Ctrl-C.
///
/// A terminal in line mode cuts a line off at about 1024 bytes on macOS and
/// would show the authorization code. Without line mode the interrupt key is
/// read as a byte, so the terminal can be restored before the process ends
/// itself with SIGINT.
fn read_hidden<T: AsFd>(terminal: &T) -> io::Result<Option<Vec<u8>>> {
    let original = tcgetattr(terminal)?;
    let mut hidden = original.clone();
    hidden
        .local_modes
        .remove(LocalModes::ICANON | LocalModes::ECHO | LocalModes::ISIG | LocalModes::IEXTEN);
    hidden.special_codes[SpecialCodeIndex::VMIN] = 1;
    hidden.special_codes[SpecialCodeIndex::VTIME] = 0;
    let restore = Hidden {
        terminal,
        original,
        hidden,
    };
    tcsetattr(terminal, OptionalActions::Now, &restore.hidden)?;
    let mut line = Vec::new();
    let mut buffer = [0u8; 256];
    loop {
        let read = match rustix::io::read(terminal, &mut buffer) {
            Ok(0) => return Ok(Some(line)),
            Ok(read) => read,
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        };
        for byte in &buffer[..read] {
            match byte {
                // Ctrl-C and Ctrl-\.
                0x03 | 0x1c => return Ok(None),
                // Enter and Ctrl-D.
                b'\r' | b'\n' | 0x04 => return Ok(Some(line)),
                // Backspace and Ctrl-U.
                0x08 | 0x7f => {
                    line.pop();
                }
                0x15 => line.clear(),
                // One byte more than the limit marks the line as too long.
                byte if line.len() <= MAX_URL => line.push(*byte),
                _ => {}
            }
        }
    }
}

fn read_capped(input: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // Room for a line end and for noticing that the input is too long.
    input.take(MAX_URL as u64 + 3).read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl CallbackUrl {
    /// Checks the shape of a pasted callback URL; the error says what is
    /// wrong without quoting it.
    pub(super) fn parse(input: &[u8]) -> Result<Self, &'static str> {
        let input = input.strip_suffix(b"\n").unwrap_or(input);
        let input = input.strip_suffix(b"\r").unwrap_or(input);
        if input.is_empty() {
            return Err("stdin is empty");
        }
        if input.len() > MAX_URL {
            return Err("it is too long");
        }
        if !input.iter().all(|byte| (0x21..=0x7e).contains(byte)) {
            return Err("it is not a single URL");
        }
        let text = String::from_utf8(input.to_vec()).map_err(|_| "it is not a single URL")?;
        let parts = url::split(&text)
            .ok_or("it is not a complete URL, or it has user information or a fragment")?;
        if parts.scheme != "http" {
            return Err("it does not start with http://");
        }
        Ok(Self(text))
    }

    /// Whether this URL is the callback of the waiting login.
    pub(super) fn check(&self, pending: &Pending) -> Result<(), &'static str> {
        let parts = url::split(&self.0).ok_or("it is not a complete URL")?;
        let expected = &pending.callback;
        if parts.host != expected.host
            || parts.port != Some(expected.port)
            || parts.path != expected.path
        {
            return Err("its address is not the one this login waits on");
        }
        match url::values(parts.query, "state").as_deref() {
            Some([state]) if *state == pending.oauth_state => {}
            Some([_]) => return Err("its `state` belongs to another login"),
            _ => return Err("it needs exactly one `state`"),
        }
        let count = |name| url::values(parts.query, name).map(|values| values.len());
        match (count("code"), count("error")) {
            (Some(1), Some(0)) | (Some(0), Some(1)) => Ok(()),
            _ => Err("it needs exactly one `code` or `error`"),
        }
    }

    /// The path and query to request.
    fn target(&self) -> String {
        url::split(&self.0).map_or_else(
            || "/".to_owned(),
            |parts| match parts.query {
                "" => parts.path.to_owned(),
                query => format!("{}?{query}", parts.path),
            },
        )
    }
}

/// What happened to a delivered callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivery {
    /// The harness answered with this HTTP status.
    Answered(u16),
    /// The callback was sent, but no readable answer came.
    Unanswered,
    /// Nothing listens on the callback address.
    Unreachable,
}

/// Requests a checked callback URL from the harness, directly and without
/// following a redirect. Connects to loopback addresses only.
pub(super) fn deliver(url: &CallbackUrl, address: &CallbackAddress) -> Delivery {
    let Some(addresses) = url::loopback(&address.host) else {
        return Delivery::Unreachable;
    };
    let stream = addresses.into_iter().find_map(|ip| {
        TcpStream::connect_timeout(&SocketAddr::new(ip, address.port), CONNECT_TIMEOUT).ok()
    });
    let Some(mut stream) = stream else {
        return Delivery::Unreachable;
    };
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}:{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        url.target(),
        address.host,
        address.port
    );
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
    if stream.write_all(request.as_bytes()).is_err() {
        return Delivery::Unanswered;
    }
    read_status(&mut stream).map_or(Delivery::Unanswered, Delivery::Answered)
}

/// Reads the answer to its end, so the harness can finish it, but waits only
/// briefly once the status is known.
fn read_status(stream: &mut TcpStream) -> Option<u16> {
    let mut deadline = Instant::now() + READ_TIMEOUT;
    let mut answer = Vec::new();
    let mut status = None;
    let mut buffer = [0u8; 4096];
    while answer.len() < MAX_ANSWER {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || stream.set_read_timeout(Some(remaining)).is_err() {
            break;
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => answer.extend_from_slice(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        if status.is_none() {
            status = status_of(&answer);
            if status.is_some() {
                deadline = deadline.min(Instant::now() + REST_TIMEOUT);
            }
        }
    }
    status
}

/// The status of a complete status line.
fn status_of(answer: &[u8]) -> Option<u16> {
    let end = answer.iter().position(|byte| *byte == b'\n')?;
    let line = std::str::from_utf8(&answer[..end]).ok()?;
    let (version, rest) = line.split_once(' ')?;
    version
        .starts_with("HTTP/")
        .then(|| rest.get(..3)?.parse().ok())?
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn pending(port: u16) -> Pending {
        Pending {
            authorization_url: "https://a.test/".into(),
            oauth_state: "s+1".into(),
            callback: CallbackAddress {
                host: "localhost".into(),
                port,
                path: "/callback".into(),
            },
        }
    }

    fn check(url: &str) -> Result<(), &'static str> {
        CallbackUrl::parse(url.as_bytes())?.check(&pending(4711))
    }

    #[test]
    fn only_the_callback_of_the_waiting_login_should_pass() {
        for accepted in [
            "http://localhost:4711/callback?code=c&state=s%2B1",
            "http://localhost:4711/callback?state=s%2b1&code=c%2Fd&iss=https://a.test/\r\n",
            "http://LOCALHOST:4711/callback?error=access_denied&state=s%2B1\n",
        ] {
            assert_eq!(check(accepted), Ok(()), "{accepted}");
        }
        for refused in [
            "",
            "\n",
            "CANARY",
            "https://localhost:4711/callback?code=CANARY&state=s%2B1",
            "http://127.0.0.1:4711/callback?code=CANARY&state=s%2B1",
            "http://localhost:4712/callback?code=CANARY&state=s%2B1",
            "http://localhost/callback?code=CANARY&state=s%2B1",
            "http://localhost:4711/callback/?code=CANARY&state=s%2B1",
            "http://localhost:4711/callback?code=CANARY&state=s+1",
            "http://localhost:4711/callback?code=CANARY",
            "http://localhost:4711/callback?code=CANARY&state=s%2B1&state=s%2B1",
            "http://localhost:4711/callback?code=CANARY&code=b&state=s%2B1",
            "http://localhost:4711/callback?code=CANARY&error=b&state=s%2B1",
            "http://localhost:4711/callback?state=s%2B1",
            "http://localhost:4711/callback?code=CANARY&state=s%2B1#x",
            "http://me@localhost:4711/callback?code=CANARY&state=s%2B1",
            "http://localhost:4711/callback?code=CANARY&state=s%2B1\nHost: x",
            "http://localhost:4711/callback?code=CANARY &state=s%2B1",
        ] {
            let error = check(refused).expect_err(refused);
            assert!(!error.contains("CANARY"));
        }
        let long = format!(
            "http://localhost:4711/callback?code={}",
            "x".repeat(MAX_URL)
        );
        assert_eq!(check(&long), Err("it is too long"));
        let url = CallbackUrl::parse(b"http://localhost:1/?code=CANARY").unwrap();
        assert!(!format!("{url:?}").contains("CANARY"));
    }

    #[test]
    fn the_request_should_keep_the_query_with_and_without_a_path() {
        for (url, target) in [
            ("http://localhost:1?code=c&state=s", "/?code=c&state=s"),
            (
                "http://localhost:1?code=c&iss=https://a.test/t",
                "/?code=c&iss=https://a.test/t",
            ),
            (
                "http://localhost:1/cb?iss=https://a.test/t?x&code=c",
                "/cb?iss=https://a.test/t?x&code=c",
            ),
            ("http://[::1]:1/cb", "/cb"),
        ] {
            assert_eq!(CallbackUrl::parse(url.as_bytes()).unwrap().target(), target);
        }
    }

    /// Types `input` into a terminal once its line mode is off.
    fn type_hidden(input: &[u8]) -> Option<Vec<u8>> {
        let (master, user) = crate::process::open_terminal().unwrap();
        let before = tcgetattr(&user).unwrap().local_modes;
        assert!(before.contains(LocalModes::ICANON | LocalModes::ECHO));
        let mut master = std::fs::File::from(master);
        let line = thread::scope(|scope| {
            let reader = scope.spawn(|| read_hidden(&user).unwrap());
            while tcgetattr(&user)
                .unwrap()
                .local_modes
                .contains(LocalModes::ICANON)
            {
                thread::sleep(Duration::from_millis(1));
            }
            // In pieces: the buffer of a terminal is smaller than a URL.
            for piece in input.chunks(512) {
                master.write_all(piece).unwrap();
                thread::sleep(Duration::from_millis(2));
            }
            reader.join().unwrap()
        });
        assert_eq!(tcgetattr(&user).unwrap().local_modes, before, "restored");
        line
    }

    #[test]
    fn input_shortly_after_the_line_should_not_be_left_for_the_shell() {
        // A pause that a busy machine stretched beyond the quiet time proves
        // nothing and is repeated. The pause is well below the quiet time so
        // a loaded CI machine still has room to oversleep.
        for _ in 0..30 {
            let (master, user) = crate::process::open_terminal().unwrap();
            let mut master = std::fs::File::from(master);
            let (line, pause) = thread::scope(|scope| {
                let reader = scope.spawn(|| read_hidden(&user).unwrap());
                while tcgetattr(&user)
                    .unwrap()
                    .local_modes
                    .contains(LocalModes::ICANON)
                {
                    thread::sleep(Duration::from_millis(1));
                }
                let start = Instant::now();
                master.write_all(b"first\n").unwrap();
                thread::sleep(Duration::from_millis(50));
                master.write_all(b"second\n").unwrap();
                let pause = start.elapsed();
                (reader.join().unwrap(), pause)
            });
            assert_eq!(line.as_deref(), Some(&b"first"[..]));
            if pause >= Duration::from_millis(180) {
                continue;
            }
            // What a shell would read now, without waiting for more.
            let mut settings = tcgetattr(&user).unwrap();
            assert!(settings.local_modes.contains(LocalModes::ICANON));
            settings.local_modes.remove(LocalModes::ICANON);
            settings.special_codes[SpecialCodeIndex::VMIN] = 0;
            settings.special_codes[SpecialCodeIndex::VTIME] = 0;
            tcsetattr(&user, OptionalActions::Now, &settings).unwrap();
            assert_eq!(rustix::io::read(&user, &mut [0u8; 16]).unwrap(), 0);
            return;
        }
        panic!("the machine is too slow for this test");
    }

    #[test]
    fn a_terminal_should_take_a_long_line_hidden_and_be_restored() {
        let long = vec![b'x'; 6000];
        assert_eq!(type_hidden(&[&long[..], b"\r"].concat()), Some(long));
        assert_eq!(type_hidden(b"no\x15ab\x7fc\n").as_deref(), Some(&b"ac"[..]));
        assert_eq!(type_hidden(b"abc\x03"), None);
        let line = type_hidden(&[&vec![b'x'; MAX_URL + 500][..], b"\r"].concat()).unwrap();
        assert_eq!(CallbackUrl::parse(&line).err(), Some("it is too long"));
    }

    #[test]
    fn input_should_be_read_up_to_a_cap() {
        let read = read_capped(io::repeat(b'x')).unwrap();
        assert!(CallbackUrl::parse(&read).is_err());
    }

    fn answer(text: &'static str) -> (Delivery, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            stream.write_all(text.as_bytes()).unwrap();
            String::from_utf8(request).unwrap()
        });
        let url = format!("http://localhost:{port}/callback?code=a%2Fb&state=s%2B1");
        let url = CallbackUrl::parse(url.as_bytes()).unwrap();
        let delivery = deliver(&url, &pending(port).callback);
        (delivery, server.join().unwrap())
    }

    #[test]
    fn delivery_should_send_the_query_unchanged_and_follow_no_redirect() {
        let (delivery, request) =
            answer("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\n\r\n");
        assert_eq!(delivery, Delivery::Answered(302));
        assert!(request.starts_with("GET /callback?code=a%2Fb&state=s%2B1 HTTP/1.1\r\n"));
        assert!(request.contains("\r\nHost: localhost:"));
        assert_eq!(answer("nonsense\n").0, Delivery::Unanswered);
        assert_eq!(answer("").0, Delivery::Unanswered);
    }

    #[test]
    fn delivery_should_fail_when_nothing_listens_or_the_host_is_not_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut address = pending(listener.local_addr().unwrap().port()).callback;
        drop(listener);
        let url = CallbackUrl::parse(b"http://localhost:1/callback").unwrap();
        assert_eq!(deliver(&url, &address), Delivery::Unreachable);
        address.host = "192.0.2.1".into();
        assert_eq!(deliver(&url, &address), Delivery::Unreachable);
    }
}
