//! POSIX shell quoting of a header helper command line.
//!
//! Claude Code and Codex run the helper value as a shell string (verified
//! with Claude Code 2.1.346 and codex-cli 0.177.4), so Dalo writes the
//! command and its arguments as one string in which every word is quoted to
//! reach the helper verbatim: no expansion, no globbing, no word splitting.
//! [`split`] reads such a string back. It accepts only the quoting subset
//! that cannot expand anything, so a value it splits means exactly the words
//! it returns; anything else (`$`, a backquote, a glob or an operator outside
//! single quotes) is refused rather than guessed.

/// Characters a word may hold without quotes.
fn is_safe(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
}

/// Characters a shell would interpret outside quotes; [`split`] refuses them.
const SPECIAL: &[char] = &[
    '|', '&', ';', '<', '>', '(', ')', '$', '`', '*', '?', '[', ']', '{', '}', '~', '#', '!',
];

/// Quotes one word: unchanged when it holds only safe characters, otherwise
/// in single quotes with each `'` written as `'\''`.
pub fn quote(word: &str) -> String {
    if !word.is_empty() && word.chars().all(is_safe) {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// Joins words into one shell string, each word quoted.
pub fn join<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    words.into_iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// Splits a shell string into its words, or `None` when the string uses
/// anything beyond literal words, single quotes, double quotes without
/// expansion and backslash escapes, or holds a control character.
pub fn split(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c if c.is_control() => return None,
                        c => current.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            c @ ('$' | '`' | '"' | '\\') => current.push(c),
                            c if c.is_control() => return None,
                            c => {
                                current.push('\\');
                                current.push(c);
                            }
                        },
                        '$' | '`' => return None,
                        c if c.is_control() => return None,
                        c => current.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                match chars.next()? {
                    c if c.is_control() => return None,
                    c => current.push(c),
                }
            }
            c if c.is_control() || SPECIAL.contains(&c) => return None,
            c => {
                in_word = true;
                current.push(c);
            }
        }
    }
    if in_word {
        words.push(current);
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_should_round_trip_every_word() {
        let cases: &[&[&str]] = &[
            &["/usr/local/bin/helper"],
            &["/opt/my helper/run", "--alias", "stellara knowledge"],
            &[
                "/bin/h", "it's", "$HOME", "${TOKEN}", "`id`", "*.json", "[a]", "~/x", "#c",
            ],
            &[
                "/bin/h",
                "",
                "a;b",
                "a|b",
                "a&&b",
                "\"q\"",
                "back\\slash",
                "op://vault/item/field",
            ],
            &["/bin/h", "--flag=value", "a,b", "100%", "user@host:1"],
        ];
        for words in cases {
            let joined = join(words.iter().copied());
            let split = split(&joined).unwrap_or_else(|| panic!("{joined}"));
            assert_eq!(split, *words, "{joined}");
        }
    }

    #[test]
    fn quoting_should_leave_safe_words_bare() {
        assert_eq!(
            join(["/opt/helper", "--alias", "x"]),
            "/opt/helper --alias x"
        );
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote("$HOME"), "'$HOME'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("a b"), "'a b'");
    }

    #[test]
    fn split_should_read_hand_written_forms() {
        assert_eq!(split("/opt/h").unwrap(), ["/opt/h"]);
        assert_eq!(split("  /opt/h   a  ").unwrap(), ["/opt/h", "a"]);
        assert_eq!(
            split(r#""/opt/my h" "x\"y" "a\$b""#).unwrap(),
            ["/opt/my h", "x\"y", "a$b"]
        );
        assert_eq!(split(r"/opt/my\ h").unwrap(), ["/opt/my h"]);
        assert_eq!(split(r#""a\nb""#).unwrap(), [r"a\nb"]);
        assert_eq!(split("").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn split_should_refuse_anything_a_shell_would_expand() {
        for text in [
            "/opt/h $TOKEN",
            "/opt/h \"$TOKEN\"",
            "/opt/h `id`",
            "/opt/h \"`id`\"",
            "/opt/h *.json",
            "/opt/h a;b",
            "/opt/h | tee",
            "~/h",
            "/opt/h # c",
            "/opt/h 'open",
            "/opt/h \"open",
            "/opt/h \\",
            "/opt/h\nx",
            "/opt/h {a,b}",
        ] {
            assert_eq!(split(text), None, "{text}");
        }
    }
}
