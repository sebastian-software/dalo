//! Terminal styling helpers.

use std::io::IsTerminal;
use std::sync::OnceLock;

use crate::cli::ColorChoice;

/// Output stream used for color decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// Process-wide `--color` choice; unset behaves as `auto`.
static COLOR_CHOICE: OnceLock<ColorChoice> = OnceLock::new();

/// Record the `--color` choice for every styling decision that follows.
///
/// Call it once, right after argument parsing. Later calls are ignored.
pub fn set_color_choice(choice: ColorChoice) {
    let _ = COLOR_CHOICE.set(choice);
}

/// Return whether ANSI color should be emitted for the given stream.
#[must_use]
pub fn color_enabled(stream: Stream) -> bool {
    let is_tty = match stream {
        Stream::Stdout => std::io::stdout().is_terminal(),
        Stream::Stderr => std::io::stderr().is_terminal(),
    };
    color_enabled_for_choice(
        COLOR_CHOICE.get().copied().unwrap_or(ColorChoice::Auto),
        std::env::var_os("NO_COLOR").is_some(),
        std::env::var_os("TERM").as_deref() == Some(std::ffi::OsStr::new("dumb")),
        is_tty,
    )
}

fn color_enabled_for_choice(
    choice: ColorChoice,
    no_color: bool,
    term_dumb: bool,
    is_tty: bool,
) -> bool {
    match choice {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => color_enabled_for(no_color, term_dumb, is_tty),
    }
}

fn color_enabled_for(no_color: bool, term_dumb: bool, is_tty: bool) -> bool {
    !no_color && !term_dumb && is_tty
}

/// Style the lead label of the next action (`Next`) for stdout in bold.
#[must_use]
pub fn next_label(label: &str) -> String {
    bold_for(color_enabled(Stream::Stdout), label)
}

fn bold_for(enabled: bool, label: &str) -> String {
    if !enabled || label.is_empty() || !label.bytes().all(is_safe_label_byte) {
        return label.to_owned();
    }
    format!("\x1b[1m{label}\x1b[0m")
}

/// Style an error label for stderr.
#[must_use]
pub fn error_label(label: &str) -> String {
    emphasize(Stream::Stderr, label)
}

/// Style a warning label for stderr.
#[must_use]
pub fn warning_label(label: &str) -> String {
    emphasize(Stream::Stderr, label)
}

/// Style a fixed status label (`error`, `warning`) inside stdout text.
#[must_use]
pub fn stdout_label(label: &str) -> String {
    emphasize(Stream::Stdout, label)
}

/// Style a doctor severity label for stdout.
#[must_use]
pub fn doctor_severity(label: &str) -> String {
    emphasize(Stream::Stdout, label)
}

/// Style a fixed materialization status for stdout.
#[must_use]
pub fn operation_status(label: &str) -> String {
    emphasize(Stream::Stdout, label)
}

/// Escape untrusted text for a single human-readable terminal field.
#[must_use]
pub fn terminal_safe_text(value: &str) -> String {
    escape_control(value, &[])
}

/// `command` when it prints as itself on one line, `None` when it holds a
/// character the text output escapes (a newline or an escape sequence in a
/// store path): an escaped copy is not the command, so it is not shown.
#[must_use]
pub fn printable_command(command: &str) -> Option<&str> {
    (terminal_safe_text(command) == command).then_some(command)
}

/// What the text output shows in place of a command [`printable_command`]
/// refuses.
pub const UNPRINTABLE_COMMAND: &str = "(no copyable command for this store path)";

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
pub(crate) fn escape_control(text: &str, keep: &[char]) -> String {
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

fn emphasize(stream: Stream, label: &str) -> String {
    emphasize_for(color_enabled(stream), label)
}

fn emphasize_for(enabled: bool, label: &str) -> String {
    if !enabled || !label.bytes().all(is_safe_label_byte) {
        return label.to_owned();
    }
    let code = match label.trim() {
        "error" => Some("31;1"),
        "warning" | "blocked" | "conflict" => Some("33;1"),
        "ok" | "created" | "applied" | "existing" | "noop" => Some("32"),
        _ => None,
    };
    code.map_or_else(
        || label.to_owned(),
        |code| format!("\x1b[{code}m{label}\x1b[0m"),
    )
}

const fn is_safe_label_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_should_require_tty_and_absent_no_color_or_dumb_terminal() {
        assert!(color_enabled_for(false, false, true));
        assert!(!color_enabled_for(true, false, true));
        assert!(!color_enabled_for(false, true, true));
        assert!(!color_enabled_for(false, false, false));
    }

    #[test]
    fn color_choice_should_override_the_environment_only_when_explicit() {
        assert!(color_enabled_for_choice(
            ColorChoice::Always,
            true,
            true,
            false
        ));
        assert!(!color_enabled_for_choice(
            ColorChoice::Never,
            false,
            false,
            true
        ));
        assert_eq!(
            color_enabled_for_choice(ColorChoice::Auto, true, false, true),
            color_enabled_for(true, false, true)
        );
        assert_eq!(
            color_enabled_for_choice(ColorChoice::Auto, false, false, true),
            color_enabled_for(false, false, true)
        );
    }

    #[test]
    fn bold_should_style_only_safe_labels_when_enabled() {
        assert_eq!(bold_for(true, "Next"), "\x1b[1mNext\x1b[0m");
        assert_eq!(bold_for(false, "Next"), "Next");
        assert_eq!(bold_for(true, "\x1b[31mNext"), "\x1b[31mNext");
        assert_eq!(bold_for(true, ""), "");
    }

    #[test]
    fn emphasis_should_style_fixed_statuses_without_styling_control_input() {
        assert_eq!(emphasize_for(true, "error"), "\x1b[31;1merror\x1b[0m");
        assert_eq!(emphasize_for(true, "warning"), "\x1b[33;1mwarning\x1b[0m");
        assert_eq!(emphasize_for(true, "ok"), "\x1b[32mok\x1b[0m");
        assert_eq!(emphasize_for(true, "blocked"), "\x1b[33;1mblocked\x1b[0m");
        assert_eq!(emphasize_for(true, "existing"), "\x1b[32mexisting\x1b[0m");
        assert_eq!(emphasize_for(true, "\x1b[31merror"), "\x1b[31merror");
        assert_eq!(emphasize_for(false, "error"), "error");
    }

    #[test]
    fn terminal_safe_text_should_escape_controls_without_hiding_unicode() {
        assert_eq!(
            terminal_safe_text("über\u{1b}[2J-skill"),
            "über\\u{1b}[2J-skill"
        );
        assert_eq!(
            terminal_safe_text("mu\u{308}nchen\u{202e}a\u{200c}\u{2028}b"),
            "mu\u{308}nchen\\u{202e}a\\u{200c}\\u{2028}b"
        );
        assert_eq!(
            escape_control("first\nsecond\tfield\u{202e}", &['\n', '\t']),
            "first\nsecond\tfield\\u{202e}"
        );
    }
}
