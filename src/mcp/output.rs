//! Output: the JSON envelope, text rendering and warnings on stderr.
//!
//! With `--json`, stdout carries exactly one JSON document, the envelope:
//!
//! ```json
//! { "schema_version": 1, "ok": true, "data": {}, "problems": [], "error": null }
//! ```
//!
//! Warnings always go to stderr, so stdout stays valid JSON. Text output is
//! plain and does not depend on colour. Characters in text output that
//! `escape_debug` would escape (from file names, for example) are printed
//! as `\u{…}` or `\n`-style escapes, so a name cannot inject terminal escape
//! sequences, reorder the line with a bidirectional control, or hide text
//! behind an invisible format character; JSON output escapes control
//! characters itself and keeps every other character as it is.

use std::io::{self, Write};

use serde_json::{Value, json};

use crate::mcp::error::{EXIT_FAILURE, Error};
use crate::mcp::resolver::Problem;

/// Schema version of the JSON envelope.
pub const ENVELOPE_SCHEMA_VERSION: u32 = 1;

/// The successful result of a command.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The command's `data` document.
    pub data: Value,
    /// Problems to report next to the data.
    pub problems: Vec<Problem>,
    /// The text rendering of `data` (without problems).
    pub text: String,
}

impl Report {
    /// A report without problems.
    pub fn new(data: Value, text: String) -> Self {
        Self {
            data,
            problems: Vec::new(),
            text,
        }
    }
}

/// A path as JSON or text output shows it; non-UTF-8 bytes become U+FFFD.
pub(crate) fn display(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Builds the JSON envelope.
pub fn envelope(data: Option<&Value>, problems: &[Problem], error: Option<&Error>) -> Value {
    json!({
        "schema_version": ENVELOPE_SCHEMA_VERSION,
        "ok": error.is_none(),
        "data": data.cloned().unwrap_or(Value::Null),
        "problems": problems,
        "error": error.map(Error::to_json),
    })
}

/// Escapes `text` for the text output, `escape_debug`-style (`\u{1b}`,
/// `\n`, `\u{202e}`, ...), except the characters in `keep`, quotes and
/// backslashes, which are printed as they are.
///
/// The decision is made per character: a character is escaped when
/// `char::escape_debug` escapes it, except a visible combining mark that
/// follows a character printed as itself. This escapes control characters,
/// bidirectional controls, zero-width and other format characters, line
/// and paragraph separators, Unicode tag characters and spaces other than
/// U+0020, while a combining mark after a letter stays as it is, so a
/// decomposed name (common in macOS paths) stays readable; a combining mark
/// that starts `text` or follows an escaped character is escaped. No text
/// is rebuilt from escaped output, so a backslash followed by `n` in `text`
/// stays those two characters and never becomes a line break.
pub fn escape_control(text: &str, keep: &[char]) -> String {
    let mut escaped = String::with_capacity(text.len());
    // Whether the previous character was printed as itself, so a combining
    // mark after it renders on it instead of standing alone.
    let mut after_plain = false;
    for c in text.chars() {
        let plain = keep.contains(&c)
            || matches!(c, '"' | '\'' | '\\')
            || (after_plain && is_combining_mark(c))
            || c.escape_debug().eq(std::iter::once(c));
        if plain {
            escaped.push(c);
        } else {
            escaped.extend(c.escape_debug());
        }
        after_plain = plain;
    }
    escaped
}

/// Whether `c` is a visible combining mark (the combining diacritical mark
/// blocks), which decomposed names such as macOS paths use after a letter.
/// Invisible grapheme extenders such as U+200C or tag characters are not
/// in these blocks and stay escaped. The rule is spelled out instead of
/// relying on `str::escape_debug`, whose handling of grapheme extenders
/// differs between Rust releases.
fn is_combining_mark(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

/// A field of a text rendering: one value that comes from outside Dalo,
/// such as an entry name, a path, a notice or a hint naming a path from a
/// harness file a cloned repository controls (`.mcp.json`, a project Codex
/// config). The text layouts keep their own line breaks and tab
/// separators, so every character [`escape_control`] escapes is escaped
/// here with no exception: a raw `\n` or `\t` in a name cannot forge a
/// line such as a `managed` entry.
pub(crate) fn escape_field(text: &str) -> String {
    escape_control(text, &[])
}

/// A path as a field of a text rendering (see [`escape_field`]).
pub(crate) fn display_field(path: &std::path::Path) -> String {
    escape_field(&display(path))
}

/// Renders a problem as one text line, with control characters escaped.
pub fn problem_line(problem: &Problem) -> String {
    let code = serde_json::to_value(problem.code)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let prefix = problem
        .target
        .as_ref()
        .map(|target| format!("{target}: "))
        .unwrap_or_default();
    let mut line = format!("{prefix}{code}: {}", problem.message);
    if let (Some(line_number), Some(column)) = (problem.line, problem.column) {
        line.push_str(&format!(" (line {line_number}, column {column}"));
        if let Some(field) = &problem.field {
            line.push_str(&format!(", field `{field}`"));
        }
        line.push(')');
    }
    escape_control(&line, &[])
}

/// The terminal: stdout, stderr and the output mode.
pub struct Ui<'a> {
    json: bool,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    write_failed: bool,
}

impl<'a> Ui<'a> {
    /// Creates a UI over the given streams.
    pub fn new(json: bool, out: &'a mut dyn Write, err: &'a mut dyn Write) -> Self {
        Self {
            json,
            out,
            err,
            write_failed: false,
        }
    }

    fn record(&mut self, result: io::Result<()>) {
        if let Err(error) = result
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            self.write_failed = true;
        }
    }

    /// Writes a warning line to stderr, in both modes. Control characters
    /// are escaped.
    pub fn warn(&mut self, message: &str) {
        let result = writeln!(self.err, "warning: {}", escape_control(message, &[]));
        self.record(result);
    }

    /// Prints a successful report and returns the exit code: 0, or 1 when
    /// stdout could not be written for a reason other than a broken pipe.
    pub fn success(&mut self, report: &Report) -> u8 {
        let result = if self.json {
            let document = envelope(Some(&report.data), &report.problems, None);
            writeln!(self.out, "{document:#}")
        } else {
            self.print_text(report)
        };
        self.record(result);
        if self.write_failed { EXIT_FAILURE } else { 0 }
    }

    fn print_text(&mut self, report: &Report) -> io::Result<()> {
        if !report.text.is_empty() {
            // Line breaks and tab separators belong to the layout.
            writeln!(self.out, "{}", escape_control(&report.text, &['\n', '\t']))?;
        }
        if !report.problems.is_empty() {
            writeln!(self.out, "problems:")?;
            for problem in &report.problems {
                writeln!(self.out, "  {}", problem_line(problem))?;
            }
        }
        Ok(())
    }

    /// Prints a report that may come with an aggregate error, and returns
    /// the exit code: the error's, or as [`Ui::success`] without one. With
    /// `--json` the envelope carries `data` either way, with `ok: false` and
    /// the error when there is one (the `sync` extension of the envelope);
    /// in text mode the report goes to stdout and the error to stderr.
    pub fn finish(&mut self, report: &Report, error: Option<&Error>) -> u8 {
        let Some(error) = error else {
            return self.success(report);
        };
        let result = if self.json {
            let document = envelope(Some(&report.data), &report.problems, Some(error));
            writeln!(self.out, "{document:#}")
        } else {
            self.print_text(report).and_then(|()| {
                writeln!(
                    self.err,
                    "error: {} [{}]",
                    escape_control(&error.hint(), &[]),
                    error.code()
                )
            })
        };
        self.record(result);
        error.exit_code()
    }

    /// Prints an error and returns its exit code. With `--json` the envelope
    /// goes to stdout; otherwise the message goes to stderr.
    pub fn failure(&mut self, error: &Error) -> u8 {
        let result = if self.json {
            let document = envelope(None, &[], Some(error));
            writeln!(self.out, "{document:#}")
        } else {
            writeln!(
                self.err,
                "error: {} [{}]",
                escape_control(&error.hint(), &[]),
                error.code()
            )
        };
        self.record(result);
        error.exit_code()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::resolver::ProblemCode;

    struct Failing(io::ErrorKind);

    impl Write for Failing {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(self.0))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn problem() -> Problem {
        Problem {
            target: None,
            harness: None,
            location: None,
            code: ProblemCode::InvalidDefinition,
            server: Some("a".into()),
            source: Some("local".into()),
            file: Some("servers/a.toml".into()),
            rule: Some(crate::mcp::rule::Rule::SecretHex),
            field: Some("env.X.value".into()),
            line: Some(3),
            column: Some(5),
            message: "servers/a.toml in source `local` breaks rule `secret-hex`".into(),
        }
    }

    #[test]
    fn envelope_shape() {
        let ok = envelope(Some(&json!({"x": 1})), &[], None);
        assert_eq!(
            ok,
            json!({"schema_version": 1, "ok": true, "data": {"x": 1}, "problems": [], "error": null})
        );
        let error = Error::HomeUnset;
        let failed = envelope(None, &[], Some(&error));
        assert_eq!(failed["ok"], false);
        assert_eq!(failed["data"], Value::Null);
        assert_eq!(failed["error"]["code"], "home-unset");
    }

    #[test]
    fn text_and_json_rendering() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut report = Report::new(json!({}), "done".into());
        report.problems.push(problem());
        let mut ui = Ui::new(false, &mut out, &mut err);
        ui.warn("careful");
        assert_eq!(ui.success(&report), 0);
        assert_eq!(ui.failure(&Error::HomeUnset), 4);
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with("done\nproblems:\n  invalid-definition: "));
        assert!(out.contains("(line 3, column 5, field `env.X.value`)"));
        let err = String::from_utf8(err).unwrap();
        assert!(err.starts_with("warning: careful\nerror: HOME is unset"));
        assert!(err.contains("[home-unset]"));

        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut ui = Ui::new(true, &mut out, &mut err);
        assert_eq!(ui.success(&Report::new(json!({"a": 1}), String::new())), 0);
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["data"]["a"], 1);
    }

    #[test]
    fn finish_carries_data_with_an_error() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut ui = Ui::new(true, &mut out, &mut err);
        let report = Report::new(json!({"harnesses": []}), "text".into());
        let error = Error::SyncBlocked { count: 1 };
        assert_eq!(ui.finish(&report, Some(&error)), 1);
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["data"]["harnesses"], json!([]));
        assert_eq!(parsed["error"]["code"], "sync-blocked");
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut ui = Ui::new(false, &mut out, &mut err);
        assert_eq!(ui.finish(&report, Some(&error)), 1);
        assert_eq!(ui.finish(&report, None), 0);
        assert_eq!(String::from_utf8(out).unwrap(), "text\ntext\n");
        assert!(String::from_utf8(err).unwrap().contains("[sync-blocked]"));
    }

    #[test]
    fn write_failures() {
        let mut out = Failing(io::ErrorKind::StorageFull);
        let mut err = Vec::new();
        let mut ui = Ui::new(false, &mut out, &mut err);
        assert_eq!(ui.success(&Report::new(json!({}), "x".into())), 1);
        let mut out = Failing(io::ErrorKind::BrokenPipe);
        let mut ui = Ui::new(true, &mut out, &mut err);
        assert_eq!(ui.success(&Report::new(json!({}), String::new())), 0);
        assert_eq!(ui.failure(&Error::PriorityInvalid), 1);
    }

    #[test]
    fn control_characters_are_escaped_in_text_output() {
        let mut p = problem();
        p.file = Some("servers/\u{1b}[31mred.toml".into());
        p.message = "servers/\u{1b}[31mred.toml in source `local` breaks rule `secret-hex`".into();
        let line = problem_line(&p);
        assert!(!line.contains('\u{1b}'), "{line}");
        assert!(line.contains("servers/\\u{1b}[31mred.toml"), "{line}");
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut report = Report::new(json!({}), "a\tb\nc\u{7}d".into());
        report.problems.push(p.clone());
        let mut ui = Ui::new(false, &mut out, &mut err);
        ui.warn("bad\u{1b}name\nnext");
        assert_eq!(ui.success(&report), 0);
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with("a\tb\nc\\u{7}d\n"), "{out:?}");
        assert!(!out.contains('\u{1b}'), "{out:?}");
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "warning: bad\\u{1b}name\\nnext\n"
        );
        // JSON output keeps the real value; serde_json escapes it.
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut ui = Ui::new(true, &mut out, &mut err);
        let mut report = Report::new(json!({}), String::new());
        report.problems.push(p);
        assert_eq!(ui.success(&report), 0);
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains('\u{1b}'));
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["problems"][0]["file"], "servers/\u{1b}[31mred.toml");
    }

    /// Characters that `escape_debug` escapes after a letter: a
    /// bidirectional override, a line separator, a narrow no-break space, a
    /// newline, and two invisible grapheme extenders (a Unicode tag
    /// character and a zero-width non-joiner).
    const ESCAPED_AFTER_A_LETTER: &[(char, &str)] = &[
        ('\u{202e}', "\\u{202e}"),
        ('\u{2028}', "\\u{2028}"),
        ('\u{202f}', "\\u{202f}"),
        ('\n', "\\n"),
        ('\u{e0041}', "\\u{e0041}"),
        ('\u{200c}', "\\u{200c}"),
    ];

    #[test]
    fn invisible_and_format_characters_are_escaped_after_a_letter() {
        for &(c, expected) in ESCAPED_AFTER_A_LETTER {
            let field = format!("a{c}b");
            assert_eq!(escape_field(&field), format!("a{expected}b"), "{c:?}");
            // The report body keeps line breaks only.
            let body = escape_control(&field, &['\n', '\t']);
            if c == '\n' {
                assert_eq!(body, field);
            } else {
                assert_eq!(body, format!("a{expected}b"), "{c:?}");
            }
        }
    }

    #[test]
    fn combining_marks_stay_after_a_letter_only() {
        // A decomposed `ü` stays readable.
        assert_eq!(escape_field("mu\u{308}nchen"), "mu\u{308}nchen");
        // A lone combining mark at the start of a field is escaped.
        assert_eq!(escape_field("\u{308}x"), "\\u{308}x");
        assert_eq!(escape_field("\u{308}"), "\\u{308}");
    }

    #[test]
    fn backslashes_and_quotes_are_printed_as_they_are() {
        // A literal backslash followed by `n` stays two characters.
        let field = "a\\nb \"q\" 'r'";
        assert_eq!(escape_field(field), field);
        assert!(!escape_field(field).contains('\n'));
        assert_eq!(escape_control(field, &['\n', '\t']), field);
        // An escaped real newline next to a literal one stays distinct.
        assert_eq!(escape_field("\\n\n"), "\\n\\n");
        assert_eq!(escape_field("\\"), "\\");
    }

    #[test]
    fn printable_text_is_unchanged() {
        let text = "Grüße — café → ok\ttab";
        assert_eq!(escape_control(text, &['\n', '\t']), text);
        assert_eq!(escape_field("\u{a0}"), "\\u{a0}");
        assert_eq!(escape_field(""), "");
    }

    #[test]
    fn display_field_escapes_a_path() {
        let path = std::path::Path::new("/h/a\u{202e}b\nc");
        assert_eq!(display_field(path), "/h/a\\u{202e}b\\nc");
    }

    #[test]
    fn warnings_and_errors_use_the_same_rule() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut ui = Ui::new(false, &mut out, &mut err);
        ui.warn("x\u{202e}y\u{2028}z");
        let mut report = Report::new(json!({}), "a\u{202e}b\nc".into());
        let mut p = problem();
        p.message = "m\u{e0041}n".into();
        report.problems.push(p);
        assert_eq!(ui.success(&report), 0);
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "warning: x\\u{202e}y\\u{2028}z\n"
        );
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with("a\\u{202e}b\nc\n"), "{out:?}");
        assert!(out.contains("m\\u{e0041}n"), "{out:?}");
    }
}
