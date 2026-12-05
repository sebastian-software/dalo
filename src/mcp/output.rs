//! Output: bare JSON reports, text rendering and warnings.
//!
//! With `--json`, a command prints one bare report object on stdout, as core
//! commands do: the command's fields plus `schema_version` and `problems`
//! (always an array).
//!
//! ```json
//! { "schema_version": 1, "store": "/home/me/.dalo/mcp", "servers": [], "problems": [] }
//! ```
//!
//! Warnings become `warning` problems of that report, so stderr stays empty
//! on success. A failure prints nothing on stdout and returns the error,
//! which the core renders as [`crate::error::DaloError::Mcp`]: the JSON error
//! envelope on stderr, or `error: <message>` in text mode. A partial result
//! prints its report first, which marks the failed entries and carries an
//! `error` problem, so stdout alone shows that it is incomplete; the error
//! follows on stderr and decides the exit code.
//!
//! Text output is plain, except the fixed labels (`error`, `warning`,
//! `next`), which are styled through [`crate::term`] and honour `--color`.
//! Characters in text output that `escape_debug` would escape (from file
//! names, for example) are printed as `\u{…}` or `\n`-style escapes, so a
//! name cannot inject terminal escape sequences, reorder the line with a
//! bidirectional control, or hide text behind an invisible format
//! character; JSON output escapes control characters itself and keeps every
//! other character as it is.

use std::io::Write;

use serde_json::{Map, Value, json};

use crate::error::{DaloError, DaloResult};
use crate::mcp::error::Error;
use crate::mcp::resolver::Problem;

/// Schema version of every `dalo mcp` JSON report.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// The result of a command.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The command's report fields, a JSON object.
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

/// Builds the bare JSON report: the fields of `report.data`, then
/// `schema_version` and `problems`. `warnings` follow the report's problems
/// as `warning` problems, and the error of a partial result follows as an
/// `error` problem.
pub fn report_json(report: &Report, warnings: &[String], error: Option<&Error>) -> Value {
    debug_assert!(report.data.is_object(), "a report is a JSON object");
    let mut document = Map::new();
    document.insert("schema_version".to_owned(), json!(REPORT_SCHEMA_VERSION));
    if let Value::Object(fields) = &report.data {
        for (key, value) in fields {
            document.insert(key.clone(), value.clone());
        }
    }
    let mut problems = report.problems.clone();
    problems.extend(warnings.iter().cloned().map(Problem::warning));
    if let Some(error) = error {
        problems.push(Problem::error(error.reason(), error.message()));
    }
    document.insert("problems".to_owned(), json!(problems));
    Value::Object(document)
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

/// Styles a fixed label at the start of a text line (after its
/// indentation): `next`, `error` and `warning`. The line is already
/// escaped, so the styling is the only escape sequence in it.
fn style_line(line: &str) -> String {
    let body = line.trim_start_matches(' ');
    let indent = &line[..line.len() - body.len()];
    for label in ["next", "error", "warning"] {
        if let Some(rest) = body
            .strip_prefix(label)
            .and_then(|rest| rest.strip_prefix(": "))
        {
            let styled = if label == "next" {
                crate::term::next_label(label)
            } else {
                crate::term::stdout_label(label)
            };
            return format!("{indent}{styled}: {rest}");
        }
    }
    line.to_owned()
}

/// The terminal: stdout, stderr and the output mode.
pub struct Ui<'a> {
    json: bool,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    warnings: Vec<String>,
}

impl<'a> Ui<'a> {
    /// Creates a UI over the given streams.
    pub fn new(json: bool, out: &'a mut dyn Write, err: &'a mut dyn Write) -> Self {
        Self {
            json,
            out,
            err,
            warnings: Vec::new(),
        }
    }

    /// Reports a warning. With `--json` it becomes a `warning` problem of
    /// the report, so stderr stays free; otherwise it is a `warning:` line
    /// on stderr. Control characters are escaped in text.
    pub fn warn(&mut self, message: &str) {
        if self.json {
            self.warnings.push(message.to_owned());
        } else {
            // A warning that cannot reach stderr is dropped; the result
            // does not depend on it.
            let _ = writeln!(
                self.err,
                "{}: {}",
                crate::term::warning_label("warning"),
                escape_control(message, &[])
            );
        }
    }

    /// Prints the report on stdout and returns the error of a partial
    /// result, for the core to render. A failure to write stdout for a
    /// reason other than a broken pipe is an error with exit 1, unless the
    /// command failed itself; its error wins.
    pub fn finish(self, report: &Report, error: Option<Error>) -> DaloResult<()> {
        let printed = if self.json {
            crate::cli::print_json_to(
                self.out,
                &report_json(report, &self.warnings, error.as_ref()),
            )
        } else {
            crate::cli::write_output(self.out, text_report(report).as_bytes())
        };
        match error {
            Some(error) => Err(DaloError::Mcp(error)),
            None => printed,
        }
    }
}

/// The text rendering of a report: its text, then its problems, with every
/// character escaped except the layout's line breaks and tabs, and the
/// fixed labels styled.
fn text_report(report: &Report) -> String {
    let mut text = String::new();
    if !report.text.is_empty() {
        // Line breaks and tab separators belong to the layout.
        let escaped = escape_control(&report.text, &['\n', '\t']);
        for line in escaped.split('\n') {
            text.push_str(&style_line(line));
            text.push('\n');
        }
    }
    if !report.problems.is_empty() {
        text.push_str("problems:\n");
        for problem in &report.problems {
            text.push_str(&format!("  {}\n", problem_line(problem)));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use std::io;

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
            reason: None,
        }
    }

    fn finish(
        json: bool,
        report: &Report,
        warnings: &[&str],
        error: Option<Error>,
    ) -> (DaloResult<()>, String, String) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut ui = Ui::new(json, &mut out, &mut err);
        for warning in warnings {
            ui.warn(warning);
        }
        let result = ui.finish(report, error);
        (
            result,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn report_json_should_be_a_bare_object_with_schema_version_and_problems() {
        let report = Report::new(json!({"x": 1}), String::new());
        assert_eq!(
            report_json(&report, &[], None),
            json!({"schema_version": 1, "x": 1, "problems": []})
        );
    }

    #[test]
    fn warnings_should_become_problems_under_json() {
        let mut report = Report::new(json!({"a": 1}), "done".into());
        report.problems.push(problem());
        let (result, out, err) = finish(true, &report, &["careful"], None);
        assert!(result.is_ok());
        assert_eq!(err, "", "stderr stays empty with --json");
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["a"], 1);
        assert_eq!(parsed["schema_version"], 1);
        assert_eq!(parsed["problems"][0]["code"], "invalid-definition");
        assert_eq!(parsed["problems"][1]["code"], "warning");
        assert_eq!(parsed["problems"][1]["message"], "careful");
        assert!(parsed.get("data").is_none() && parsed.get("ok").is_none());
    }

    #[test]
    fn text_should_print_the_report_and_warnings_on_stderr() {
        let mut report = Report::new(json!({}), "done".into());
        report.problems.push(problem());
        let (result, out, err) = finish(false, &report, &["careful"], None);
        assert!(result.is_ok());
        assert!(out.starts_with("done\nproblems:\n  invalid-definition: "));
        assert!(out.contains("(line 3, column 5, field `env.X.value`)"));
        assert_eq!(err, "warning: careful\n");
    }

    #[test]
    fn partial_results_should_print_the_report_and_return_the_error() {
        let report = Report::new(json!({"harnesses": []}), "text".into());
        let error = Error::SyncBlocked { count: 1 };
        let (result, out, err) = finish(true, &report, &[], Some(error.clone()));
        let Err(DaloError::Mcp(returned)) = result else {
            panic!("the partial result returns its error")
        };
        assert_eq!(returned.reason(), "sync_blocked");
        assert_eq!(err, "", "the core renders the error");
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["harnesses"], json!([]));
        let problem = &parsed["problems"][0];
        assert_eq!(problem["code"], "error");
        assert_eq!(problem["reason"], "sync_blocked");
        assert_eq!(problem["message"], error.message());
        let (result, out, _) = finish(false, &report, &[], Some(error));
        assert!(result.is_err());
        assert_eq!(out, "text\n");
    }

    #[test]
    fn write_failures_should_fail_with_exit_1_except_a_broken_pipe() {
        let report = Report::new(json!({}), "x".into());
        let mut out = Failing(io::ErrorKind::StorageFull);
        let mut err = Vec::new();
        let result = Ui::new(false, &mut out, &mut err).finish(&report, None);
        let error = result.unwrap_err();
        assert!(matches!(error, DaloError::OutputWrite(_)), "{error:?}");
        assert_eq!(error.exit_code() as u8, 1);
        let mut out = Failing(io::ErrorKind::StorageFull);
        let result = Ui::new(true, &mut out, &mut err).finish(&report, None);
        assert_eq!(result.unwrap_err().exit_code() as u8, 1);
        let mut out = Failing(io::ErrorKind::BrokenPipe);
        assert!(
            Ui::new(true, &mut out, &mut err)
                .finish(&report, None)
                .is_ok()
        );
        // The command's own error wins over a write failure.
        let mut out = Failing(io::ErrorKind::StorageFull);
        let result =
            Ui::new(true, &mut out, &mut err).finish(&report, Some(Error::PriorityInvalid));
        assert!(matches!(
            result,
            Err(DaloError::Mcp(Error::PriorityInvalid))
        ));
    }

    #[test]
    fn control_characters_are_escaped_in_text_output() {
        let mut p = problem();
        p.file = Some("servers/\u{1b}[31mred.toml".into());
        p.message = "servers/\u{1b}[31mred.toml in source `local` breaks rule `secret-hex`".into();
        let line = problem_line(&p);
        assert!(!line.contains('\u{1b}'), "{line}");
        assert!(line.contains("servers/\\u{1b}[31mred.toml"), "{line}");
        let mut report = Report::new(json!({}), "a\tb\nc\u{7}d".into());
        report.problems.push(p.clone());
        let (_, out, err) = finish(false, &report, &["bad\u{1b}name\nnext"], None);
        assert!(out.starts_with("a\tb\nc\\u{7}d\n"), "{out:?}");
        assert!(!out.contains('\u{1b}'), "{out:?}");
        assert_eq!(err, "warning: bad\\u{1b}name\\nnext\n");
        // JSON output keeps the real value; serde_json escapes it.
        let mut report = Report::new(json!({}), String::new());
        report.problems.push(p);
        let (_, text, _) = finish(true, &report, &[], None);
        assert!(!text.contains('\u{1b}'));
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["problems"][0]["file"], "servers/\u{1b}[31mred.toml");
    }

    #[test]
    fn style_line_should_leave_labels_plain_without_color() {
        // Tests run without `--color always`, and their stdout is no
        // terminal, so the labels stay plain.
        assert_eq!(style_line("next: dalo mcp sync"), "next: dalo mcp sync");
        assert_eq!(style_line("  error: x"), "  error: x");
        assert_eq!(style_line("nextish: x"), "nextish: x");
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
        let mut report = Report::new(json!({}), "a\u{202e}b\nc".into());
        let mut p = problem();
        p.message = "m\u{e0041}n".into();
        report.problems.push(p);
        let (result, out, err) = finish(false, &report, &["x\u{202e}y\u{2028}z"], None);
        assert!(result.is_ok());
        assert_eq!(err, "warning: x\\u{202e}y\\u{2028}z\n");
        assert!(out.starts_with("a\\u{202e}b\nc\n"), "{out:?}");
        assert!(out.contains("m\\u{e0041}n"), "{out:?}");
    }
}
