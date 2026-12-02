//! "Did you mean" suggestions for a mistyped server name, source id or entry
//! reference.
//!
//! Suggestions never change behavior: a command that fails keeps its error
//! code and exit code, and `select` keeps selecting an unoffered name. They
//! are computed only from names dalo mcp already read for the command; no Git,
//! network or harness CLI call is made for them.
//!
//! The similarity is the optimal string alignment distance (Levenshtein plus
//! the swap of two adjacent characters as one edit), compared
//! case-insensitively. A candidate qualifies when its distance to the typed
//! value is at most `max(1, len / 3)` (`len` in characters of the typed
//! value), or when the shorter of the two is at least
//! [`MIN_PREFIX_CHARS`] characters long and a case-insensitive prefix of the
//! other. Qualifying candidates are ranked by distance, then by name, and at
//! most [`MAX_SUGGESTIONS`] are returned.
//!
//! [`likely_typo`] is narrower: only an edit within the limit that does not
//! just extend or shorten the other name. `next` uses it to decide whether
//! an unoffered selection ranks early; every shown suggestion keeps the
//! full rule.

use std::collections::BTreeSet;

/// The most suggestions a hint or a document names.
pub const MAX_SUGGESTIONS: usize = 3;

/// The shortest value that counts as a prefix of the other, so `gh` does
/// not suggest every `gh*` name.
pub const MIN_PREFIX_CHARS: usize = 3;

/// The optimal string alignment distance between `a` and `b`, by
/// characters: insertions, deletions, substitutions and swaps of two
/// adjacent characters each count as one edit. Case-sensitive; callers
/// lowercase first.
#[must_use]
pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let width = b.len() + 1;
    // The full matrix: the swap needs the row before the previous one.
    let mut table = vec![0usize; (a.len() + 1) * width];
    for (i, cell) in table.iter_mut().step_by(width).enumerate() {
        *cell = i;
    }
    for (j, cell) in table.iter_mut().take(width).enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (table[(i - 1) * width + j] + 1)
                .min(table[i * width + j - 1] + 1)
                .min(table[(i - 1) * width + j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(table[(i - 2) * width + j - 2] + 1);
            }
            table[i * width + j] = best;
        }
    }
    table[a.len() * width + b.len()]
}

/// The distance of `candidate` to `typed` when it qualifies as a
/// suggestion (see the module documentation), compared case-insensitively.
fn score(typed: &str, candidate: &str) -> Option<usize> {
    let typed = typed.to_lowercase();
    let candidate = candidate.to_lowercase();
    let edits = distance(&typed, &candidate);
    let limit = (typed.chars().count() / 3).max(1);
    let (shorter, longer) = if typed.chars().count() <= candidate.chars().count() {
        (&typed, &candidate)
    } else {
        (&candidate, &typed)
    };
    let prefix =
        shorter.chars().count() >= MIN_PREFIX_CHARS && longer.starts_with(shorter.as_str());
    (edits <= limit || prefix).then_some(edits)
}

/// Whether `candidate` qualifies as a suggestion for `typed`.
#[cfg(test)]
fn qualifies(typed: &str, candidate: &str) -> bool {
    candidate != typed && score(typed, candidate).is_some()
}

/// Whether `typed` looks like a typo of `candidate`, a narrower test than
/// a suggestion: the distance is within the edit limit (see the module
/// documentation), compared case-insensitively, and neither name only
/// extends the other. A prefix-only match (`github-enterprise` next to
/// `github`) or a name that only adds or drops characters at the end
/// (`linear2` next to `linear`) reads as a deliberate variant, not a typo.
#[must_use]
pub fn likely_typo(typed: &str, candidate: &str) -> bool {
    if candidate == typed {
        return false;
    }
    let typed = typed.to_lowercase();
    let candidate = candidate.to_lowercase();
    let extends = typed != candidate
        && (typed.starts_with(candidate.as_str()) || candidate.starts_with(typed.as_str()));
    !extends && distance(&typed, &candidate) <= (typed.chars().count() / 3).max(1)
}

/// Up to [`MAX_SUGGESTIONS`] candidates similar to `typed`, ranked by
/// distance, then by name. A candidate equal to `typed` and duplicates are
/// left out.
#[must_use]
pub fn suggest<I, S>(typed: &str, candidates: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let unique: BTreeSet<String> = candidates
        .into_iter()
        .map(|candidate| candidate.as_ref().to_owned())
        .filter(|candidate| candidate != typed)
        .collect();
    let mut scored: Vec<(usize, String)> = unique
        .into_iter()
        .filter_map(|candidate| score(typed, &candidate).map(|edits| (edits, candidate)))
        .collect();
    scored.sort();
    scored
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, candidate)| candidate)
        .collect()
}

/// The hint suffix that names the suggestions: `` (did you mean `a`, `b`?)``
/// with a leading space, or an empty string without suggestions.
#[must_use]
pub fn did_you_mean(suggestions: &[String]) -> String {
    if suggestions.is_empty() {
        return String::new();
    }
    let names: Vec<String> = suggestions.iter().map(|name| format!("`{name}`")).collect();
    format!(" (did you mean {}?)", names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_counts_each_kind_of_edit_once() {
        assert_eq!(distance("github", "github"), 0);
        assert_eq!(distance("githb", "github"), 1, "insertion");
        assert_eq!(distance("githubb", "github"), 1, "deletion");
        assert_eq!(distance("gothub", "github"), 1, "substitution");
        assert_eq!(distance("gihtub", "github"), 1, "transposition");
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("abc", ""), 3);
        assert_eq!(
            distance("ca", "abc"),
            3,
            "optimal string alignment, not Damerau"
        );
        assert_eq!(distance("über", "uber"), 1, "characters, not bytes");
    }

    #[test]
    fn transposition_insertion_and_deletion_qualify() {
        assert_eq!(suggest("gihtub", ["github", "linear"]), ["github"]);
        assert_eq!(suggest("githb", ["github", "linear"]), ["github"]);
        assert_eq!(suggest("githubb", ["github", "linear"]), ["github"]);
        assert_eq!(suggest("locl", ["local", "team"]), ["local"]);
    }

    #[test]
    fn comparison_is_case_insensitive() {
        assert_eq!(suggest("GitHub", ["github"]), ["github"]);
        assert!(qualifies("GITHB", "github"));
    }

    #[test]
    fn prefixes_need_three_characters() {
        assert_eq!(suggest("lin", ["linear", "notion"]), ["linear"]);
        assert_eq!(suggest("linear", ["lin"]), ["lin"]);
        // `gh` is within one edit of `gh1` only; the prefix rule does not
        // reach `ghost` or `github`.
        assert_eq!(suggest("gh", ["github", "ghost", "gh1"]), ["gh1"]);
        assert!(!qualifies("gi", "github"));
        assert!(qualifies("git", "github"));
    }

    #[test]
    fn short_values_allow_one_edit() {
        assert!(qualifies("a", "b"));
        assert!(!qualifies("ab", "cd"));
        // Six characters allow two edits, five only one.
        assert!(qualifies("gthbub", "github"));
        assert!(!qualifies("gthbu", "github"));
    }

    #[test]
    fn nothing_similar_gives_no_suggestion() {
        assert!(suggest("zzz", ["github", "linear"]).is_empty());
        assert!(suggest("github", Vec::<String>::new()).is_empty());
        assert!(suggest("github", ["github"]).is_empty(), "an exact match");
    }

    #[test]
    fn ties_sort_by_name_and_at_most_three_are_returned() {
        assert_eq!(
            suggest("tool", ["toolc", "toola", "toold", "toolb", "tool"]),
            ["toola", "toolb", "toolc"]
        );
        assert_eq!(
            suggest("github", ["gitlab-hub", "githubs", "githu", "github"]),
            ["githu", "githubs"],
            "distance first"
        );
        assert_eq!(suggest("a1", ["a2", "a2", "a3"]), ["a2", "a3"]);
    }

    #[test]
    fn only_an_edit_that_does_not_extend_a_name_is_a_likely_typo() {
        for (typed, candidate) in [
            ("githb", "github"),
            ("gihtub", "github"),
            ("gothub", "github"),
            ("GitHub", "github"),
            ("lniear", "linear"),
        ] {
            assert!(likely_typo(typed, candidate), "{typed} / {candidate}");
        }
        for (typed, candidate) in [
            ("linear2", "linear"),
            ("github-enterprise", "github"),
            ("lin", "linear"),
            ("github", "github"),
            ("zzzz", "github"),
        ] {
            assert!(!likely_typo(typed, candidate), "{typed} / {candidate}");
        }
        // Both still qualify as suggestions.
        assert!(qualifies("linear2", "linear"));
        assert!(qualifies("github-enterprise", "github"));
    }

    #[test]
    fn the_hint_suffix_names_every_suggestion() {
        assert_eq!(did_you_mean(&[]), "");
        assert_eq!(
            did_you_mean(&["github".to_owned()]),
            " (did you mean `github`?)"
        );
        assert_eq!(
            did_you_mean(&["a".to_owned(), "b".to_owned()]),
            " (did you mean `a`, `b`?)"
        );
    }
}
