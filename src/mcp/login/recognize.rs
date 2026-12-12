//! Finds the authorization URL in the terminal output of a harness login.
//!
//! The output arrives in pieces of any size, so a URL counts only once the
//! character that ends it has been read. Colour sequences are skipped; every
//! other terminal sequence ends a word, because it can move the cursor. The
//! target of a terminal hyperlink is read as well.

use super::record::{CallbackAddress, Pending};
use super::url;

/// The longest word kept; a longer one is not an authorization URL.
const MAX_WORD: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Text.
    Text,
    /// After `ESC`.
    Escape,
    /// In a control sequence, up to its final byte.
    Control,
    /// In an operating-system command, up to `BEL` or `ESC \`.
    Command,
    /// In another string sequence, whose content is ignored.
    Ignored,
}

/// The incremental recognizer.
pub(super) struct Recognizer {
    mode: Mode,
    word: Vec<u8>,
    command: Vec<u8>,
}

impl Recognizer {
    pub(super) fn new() -> Self {
        Self {
            mode: Mode::Text,
            word: Vec::new(),
            command: Vec::new(),
        }
    }

    /// Reads the next piece of output and returns the first authorization
    /// URL that ends in it.
    pub(super) fn feed(&mut self, bytes: &[u8]) -> Option<Pending> {
        bytes.iter().find_map(|byte| self.byte(*byte))
    }

    fn byte(&mut self, byte: u8) -> Option<Pending> {
        match self.mode {
            Mode::Text => match byte {
                0x1b => self.mode = Mode::Escape,
                b'"' | b'<' | b'>' | b'`' | b'\\' => return self.end_word(),
                0x21..=0x7e => push(&mut self.word, byte),
                _ => return self.end_word(),
            },
            Mode::Escape => {
                self.mode = match byte {
                    b'[' => Mode::Control,
                    b']' => Mode::Command,
                    b'P' | b'X' | b'^' | b'_' => Mode::Ignored,
                    _ => Mode::Text,
                };
                if self.mode == Mode::Command {
                    self.command.clear();
                }
                // `ESC [` may start a colour, which does not end a word.
                if self.mode != Mode::Control {
                    return self.end_word();
                }
            }
            Mode::Control => match byte {
                b'm' => self.mode = Mode::Text,
                0x40..=0x7e => {
                    self.mode = Mode::Text;
                    return self.end_word();
                }
                0x1b => {
                    self.mode = Mode::Escape;
                    return self.end_word();
                }
                _ => {}
            },
            Mode::Command => match byte {
                0x07 | 0x1b => {
                    // The `\` after `ESC` is read as a two-byte sequence.
                    self.mode = if byte == 0x1b {
                        Mode::Escape
                    } else {
                        Mode::Text
                    };
                    return self.end_command();
                }
                _ => push(&mut self.command, byte),
            },
            Mode::Ignored => match byte {
                0x07 => self.mode = Mode::Text,
                0x1b => self.mode = Mode::Escape,
                _ => {}
            },
        }
        None
    }

    fn end_word(&mut self) -> Option<Pending> {
        let found = in_word(&self.word);
        self.word.clear();
        found
    }

    /// The target of `8;<parameters>;<URL>`.
    fn end_command(&mut self) -> Option<Pending> {
        let command = std::mem::take(&mut self.command);
        if command.len() > MAX_WORD {
            return None;
        }
        let text = std::str::from_utf8(&command).ok()?;
        let (_, target) = text.strip_prefix("8;")?.split_once(';')?;
        authorization(target)
    }
}

/// Keeps one byte more than the limit, which marks the text as too long.
fn push(buffer: &mut Vec<u8>, byte: u8) {
    if buffer.len() <= MAX_WORD {
        buffer.push(byte);
    }
}

/// An authorization URL in a word of output, without the punctuation of the
/// sentence around it.
fn in_word(word: &[u8]) -> Option<Pending> {
    if word.len() > MAX_WORD {
        return None;
    }
    let word = std::str::from_utf8(word).ok()?;
    let start = [word.find("https://"), word.find("http://")]
        .into_iter()
        .flatten()
        .min()?;
    authorization(word[start..].trim_end_matches([')', ']', '}', '\'', ',', '.', ';']))
}

/// Accepts an authorization URL: `https`, or `http` on loopback, with one
/// `state` and one `redirect_uri` that is `http` on loopback with a port.
/// Every character is visible ASCII, so the URL can be printed as it is.
pub(super) fn authorization(text: &str) -> Option<Pending> {
    if !text.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return None;
    }
    let parts = url::split(text)?;
    let trusted =
        parts.scheme == "https" || (parts.scheme == "http" && url::loopback(&parts.host).is_some());
    if !trusted {
        return None;
    }
    let oauth_state = url::single(parts.query, "state")?;
    let redirect = url::single(parts.query, "redirect_uri")?;
    let redirect = url::split(&redirect)?;
    if redirect.scheme != "http" || url::loopback(&redirect.host).is_none() {
        return None;
    }
    Some(Pending {
        authorization_url: text.to_owned(),
        oauth_state,
        callback: CallbackAddress {
            port: redirect.port?,
            path: redirect.path.to_owned(),
            host: redirect.host,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://auth.example.test/authorize?client_id=c&state=s%2B1&redirect_uri=http%3A%2F%2Flocalhost%3A4711%2Fcallback&scope=a+b";

    fn whole(text: &str) -> Option<Pending> {
        Recognizer::new().feed(text.as_bytes())
    }

    #[test]
    fn a_url_should_be_found_in_every_form_however_the_output_is_split() {
        for output in [
            format!("Open this URL:\r\n{URL}\r\nWaiting"),
            format!("\u{1b}[1mOpen\u{1b}[0m \u{1b}[4;34m{URL}\u{1b}[0m\r\n"),
            format!("Open ({URL}).\n"),
            format!("URL:{URL}\u{1b}[K\r\n"),
            format!("\u{1b}]8;;{URL}\u{1b}\\click here\u{1b}]8;;\u{1b}\\\r\n"),
            format!("\u{1b}]8;id=1;{URL}\u{7}https://auth.exa\u{2026}\u{1b}]8;;\u{7}\r\n"),
            format!("\u{1b}]0;a title\u{7}\u{1b}P+q\u{1b}\\\u{1b}(B{URL} "),
            format!("https://docs.example.test/help \u{2192} {URL}\u{a0}"),
        ] {
            let bytes = output.as_bytes();
            for split in 0..=bytes.len() {
                let mut recognizer = Recognizer::new();
                let found = recognizer
                    .feed(&bytes[..split])
                    .or_else(|| recognizer.feed(&bytes[split..]))
                    .unwrap_or_else(|| panic!("not found in {output:?} split at {split}"));
                assert_eq!(found.authorization_url, URL, "{output:?} split at {split}");
                assert_eq!(found.oauth_state, "s+1");
                assert_eq!(found.callback.host, "localhost");
                assert_eq!(found.callback.port, 4711);
                assert_eq!(found.callback.path, "/callback");
            }
        }
    }

    #[test]
    fn a_url_should_count_only_after_its_end_was_read() {
        let mut recognizer = Recognizer::new();
        assert!(recognizer.feed(URL.as_bytes()).is_none());
        assert!(recognizer.feed(b"\x1b[0m").is_none());
        let found = recognizer.feed(b"&resource=r\n").unwrap();
        assert_eq!(found.authorization_url, format!("{URL}&resource=r"));
    }

    #[test]
    fn other_urls_should_be_refused() {
        let redirect = "redirect_uri=http%3A%2F%2Flocalhost%3A1%2Fcb";
        for url in [
            "https://a.test/authorize".to_owned(),
            format!("https://a.test/?{redirect}"),
            "https://a.test/?state=s".to_owned(),
            format!("https://a.test/?state=s&state=t&{redirect}"),
            format!("https://a.test/?state=s&{redirect}&{redirect}"),
            format!("http://a.test/?state=s&{redirect}"),
            format!("https://me@a.test/?state=s&{redirect}"),
            "https://a.test/?state=s&redirect_uri=https%3A%2F%2Flocalhost%3A1%2Fcb".to_owned(),
            "https://a.test/?state=s&redirect_uri=http%3A%2F%2Flocalhost%2Fcb".to_owned(),
            "https://a.test/?state=s&redirect_uri=http%3A%2F%2Fa.test%3A1%2Fcb".to_owned(),
            format!(
                "https://a.test/?state=s&{redirect}&x={}",
                "y".repeat(MAX_WORD)
            ),
        ] {
            assert!(whole(&format!("{url}\n")).is_none(), "{url}");
        }
        assert!(whole(&format!("http://127.0.0.1:9/a?state=s&{redirect}\n")).is_some());
    }
}
