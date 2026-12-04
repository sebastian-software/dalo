//! The one scan of a shell's or an interpreter's leading options: the
//! option specification both tables share, and the getopt-style walk that
//! finds inline code, a runner module or a module specifier.

use std::borrow::Cow;

use super::AuditRule;

/// The leading options of a shell or an interpreter: which ones run
/// code, take a value or end the options.
pub(super) struct OptionSpec {
    /// Short option letters that run the next argument (or the rest of the
    /// cluster) as code.
    pub(super) script_letters: &'static str,
    /// Short option letters that take a value (the rest of the cluster, or
    /// the next argument when it is last).
    pub(super) value_letters: &'static str,
    /// Short option letters that take a value which may be code (`perl
    /// -M`): `check_value` gives the finding for the value.
    pub(super) code_letters: &'static str,
    /// Short option letters that end the interpreter's options: the rest
    /// belongs to the program they name (`python -m module ...`).
    pub(super) stop_letters: &'static str,
    /// Short option letters known to take no value.
    pub(super) flag_letters: &'static str,
    /// Short option letters with an optional attached value that may start
    /// with `:` or a digit (`ruby -W:no-deprecated`, `perl -d:Trace`): such
    /// a value is the rest of the cluster, not more letters. Whether the
    /// letter is known otherwise follows the other letter lists.
    pub(super) optional_letters: &'static str,
    /// Long options that run code (`--eval`).
    pub(super) long_script: &'static [&'static str],
    /// Long options that take the next argument (`--require m`).
    pub(super) long_values: &'static [&'static str],
    /// Long options that take a value which may be code or a module the
    /// audit checks (`node --import data:...`, `deno run --preload
    /// npm:pkg`): `check_value` gives the finding for the value.
    pub(super) long_code: &'static [&'static str],
    /// Long options known to take no value; any other long option might
    /// take the next argument.
    pub(super) long_flags: &'static [&'static str],
    /// Prefixes of long options known to take no value but an `=value`
    /// (`deno run --allow-net`).
    pub(super) long_flag_prefixes: &'static [&'static str],
    /// Subcommands (the first operand) that run code (`deno eval`).
    pub(super) script_subcommands: &'static [&'static str],
    /// Subcommands (the first operand) with options of their own, scanned
    /// like the leading ones; their first operand is a module specifier
    /// the audit checks (`deno run npm:pkg`).
    pub(super) subcommands: &'static [&'static str],
    /// Modules that are runners: `python -m pipx run ...` is audited as
    /// `pipx run ...`.
    pub(super) runner_modules: &'static [&'static str],
    /// The finding for the value of a code option: inline code, or a
    /// module specifier that breaks a pin rule; `None` when it is neither.
    pub(super) check_value: fn(&str) -> Option<AuditRule>,
    /// Whether long option names are compared with `_` read as `-`
    /// (Node accepts `--experimental_loader` for `--experimental-loader`).
    pub(super) underscores: bool,
    /// Shell clusters: `+` clusters are options too, each value letter
    /// takes one following argument (`-eo pipefail`, `-oO a b`), other
    /// letters are flags, and a script letter's code is the argument after
    /// those values.
    pub(super) shell: bool,
}

/// No value is code.
fn never_code(_: &str) -> Option<AuditRule> {
    None
}

/// An empty specification, for `..option_spec()` in the tables.
pub(super) const fn option_spec() -> OptionSpec {
    OptionSpec {
        script_letters: "",
        value_letters: "",
        code_letters: "",
        stop_letters: "",
        flag_letters: "",
        optional_letters: "",
        long_script: &[],
        long_values: &[],
        long_code: &[],
        long_flags: &[],
        long_flag_prefixes: &[],
        script_subcommands: &[],
        subcommands: &[],
        runner_modules: &[],
        check_value: never_code,
        underscores: false,
        shell: false,
    }
}

/// What the scan of the leading options found.
pub(super) enum Scanned<'a> {
    /// Inline code, or a code option's value that breaks a pin rule: the
    /// rule, the option (the launcher suffix) and the matched arguments.
    Code(AuditRule, String, Vec<String>),
    /// A runner module (`python -m pipx`) and where its arguments start.
    Runner(&'a str, usize),
    /// The first operand after a subcommand with options (`deno run
    /// npm:pkg`): the subcommand, the operand's position and the pending
    /// unknown option before it with its position (see [`Pending`]), which
    /// may have taken the operand or an argument before it as its value.
    Specifier {
        subcommand: &'a str,
        index: usize,
        unknown: Option<(&'a str, usize)>,
    },
    /// A script file, or nothing at all.
    Nothing,
}

/// An unknown option that may have taken the next argument as its value.
/// While it is pending, the scan cannot tell which arguments are options:
/// code anywhere after it is a finding (fail closed).
#[derive(Clone, Copy)]
struct Pending<'a> {
    /// The argument that holds the unknown option.
    option: &'a str,
    /// Its position.
    index: usize,
    /// Whether an option after it took a following argument as its value
    /// (`ruby --frob -r -e x`): the reading in which the unknown option
    /// takes a value is then out of step with the scan, which no later
    /// option brings back in step.
    shifted: bool,
}

/// The pending unknown option after the argument at `index`, which used
/// `used` arguments and held the unknown option `unknown`, if any. An
/// argument that used only itself keeps both readings in step: the pending
/// option ends there, and the argument's own unknown option (if any) is
/// the new one. A value in a following argument shifts the readings apart
/// for good: the earlier pending option stays.
fn advance<'a>(
    pending: Option<Pending<'a>>,
    index: usize,
    used: usize,
    unknown: Option<&'a str>,
) -> Option<Pending<'a>> {
    match pending {
        Some(pending) if pending.shifted || used > 1 => Some(Pending {
            shifted: true,
            ..pending
        }),
        _ => unknown.map(|option| Pending {
            option,
            index,
            shifted: used > 1,
        }),
    }
}

/// The first operand at `index` (or the end of the arguments): when an
/// unknown option is pending and code runs anywhere after it, the unknown
/// option is the finding (fail closed); after a subcommand it is a module
/// specifier.
fn operand<'a>(
    spec: &OptionSpec,
    args: &'a [String],
    index: usize,
    pending: Option<Pending<'a>>,
    subcommand: Option<&'a str>,
) -> Scanned<'a> {
    if let Some(pending) = pending
        && (pending.index..args.len()).any(|later| runs_code(spec, args, later))
    {
        return Scanned::Code(
            AuditRule::OpaqueCommand,
            pending.option.to_owned(),
            vec![pending.option.to_owned()],
        );
    }
    match subcommand {
        Some(subcommand) if index < args.len() => Scanned::Specifier {
            subcommand,
            index,
            unknown: pending.map(|pending| (pending.option, pending.index)),
        },
        _ => Scanned::Nothing,
    }
}

/// The scan of a shell's or an interpreter's leading options: a `-`
/// cluster (getopt-style, or shell-style with `shell`), value options and
/// their values, long options, up to the first operand. An unknown option
/// may take the next argument: when an inline-code option follows later,
/// the unknown option is the finding (fail closed).
pub(super) fn scan<'a>(spec: &OptionSpec, args: &'a [String]) -> Scanned<'a> {
    let mut index = 0;
    // The unknown option that may have taken the next argument.
    let mut pending: Option<Pending> = None;
    // The subcommand whose options are being scanned (`deno run`).
    let mut subcommand: Option<&str> = None;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" {
            return operand(spec, args, index + 1, pending, subcommand);
        }
        if arg == "-" {
            return operand(spec, args, index, pending, subcommand);
        }
        if arg.starts_with("--") {
            let (name, value) = long_option(spec, arg);
            let name = name.as_ref();
            let next = args.get(index + 1);
            let rule = if spec.long_script.contains(&name) {
                Some(AuditRule::OpaqueCommand)
            } else if spec.long_code.contains(&name) {
                value
                    .or(next.map(String::as_str))
                    .and_then(spec.check_value)
            } else {
                None
            };
            if let Some(rule) = rule {
                let mut found = vec![arg.to_owned()];
                if value.is_none() {
                    found.extend(next.cloned());
                }
                return Scanned::Code(rule, name.to_owned(), found);
            }
            let (used, unknown) = if value.is_none()
                && (spec.long_values.contains(&name) || spec.long_code.contains(&name))
            {
                (2, None)
            } else {
                (
                    1,
                    (value.is_none() && !is_long_flag(spec, name)).then_some(arg),
                )
            };
            pending = advance(pending, index, used, unknown);
            index += used;
            continue;
        }
        let letters = arg
            .strip_prefix('-')
            .or_else(|| arg.strip_prefix('+').filter(|_| spec.shell));
        let Some(letters) = letters else {
            // The first operand: a script file, or a code subcommand.
            if subcommand.is_none() {
                if spec.script_subcommands.contains(&arg) {
                    let mut found = vec![arg.to_owned()];
                    found.extend(args.get(index + 1).cloned());
                    return Scanned::Code(AuditRule::OpaqueCommand, arg.to_owned(), found);
                }
                if spec.subcommands.contains(&arg) {
                    subcommand = Some(arg);
                    index += 1;
                    continue;
                }
            }
            return operand(spec, args, index, pending, subcommand);
        };
        if spec.shell {
            let values = letters
                .chars()
                .filter(|letter| spec.value_letters.contains(*letter))
                .count();
            if arg.starts_with('-')
                && letters
                    .chars()
                    .any(|letter| spec.script_letters.contains(letter))
            {
                let mut found = vec![arg.to_owned()];
                found.extend(args.get(index + 1 + values).cloned());
                return Scanned::Code(AuditRule::OpaqueCommand, "-c".to_owned(), found);
            }
            pending = advance(pending, index, 1 + values, None);
            index += 1 + values;
            continue;
        }
        let mut used = 1;
        let mut cluster_unknown = None;
        for (position, letter) in letters.char_indices() {
            let rest = &letters[position + letter.len_utf8()..];
            // The value of a value letter: the rest of the cluster, or the
            // next argument when it is last.
            let value = if rest.is_empty() {
                args.get(index + 1).map(String::as_str)
            } else {
                Some(rest)
            };
            let rule = if spec.script_letters.contains(letter) {
                Some(AuditRule::OpaqueCommand)
            } else if spec.code_letters.contains(letter) {
                value.and_then(spec.check_value)
            } else {
                None
            };
            if let Some(rule) = rule {
                let mut found = vec![arg.to_owned()];
                if rest.is_empty() {
                    found.extend(args.get(index + 1).cloned());
                }
                return Scanned::Code(rule, format!("-{letter}"), found);
            }
            if spec.stop_letters.contains(letter) {
                let used = if rest.is_empty() { 2 } else { 1 };
                let pending = advance(pending, index, used, cluster_unknown);
                let scanned = operand(spec, args, index, pending, None);
                return match value {
                    Some(module)
                        if matches!(scanned, Scanned::Nothing)
                            && spec.runner_modules.contains(&module) =>
                    {
                        Scanned::Runner(module, index + used)
                    }
                    _ => scanned,
                };
            }
            if spec.value_letters.contains(letter) || spec.code_letters.contains(letter) {
                if rest.is_empty() {
                    used = 2;
                }
                break;
            }
            if spec.optional_letters.contains(letter) && is_attached_value(rest) {
                // `-W:no-deprecated`: the rest is the letter's value.
                break;
            }
            if !spec.flag_letters.contains(letter) {
                // Unknown: it might take a value, but a later letter might
                // still run code; keep scanning the cluster.
                cluster_unknown = Some(arg);
            }
        }
        pending = advance(pending, index, used, cluster_unknown);
        index += used;
    }
    operand(spec, args, args.len(), pending, subcommand)
}

/// Whether the rest of a cluster after a letter with an optional value is
/// that value: it starts with `:` or a digit.
fn is_attached_value(rest: &str) -> bool {
    rest.starts_with(|character: char| character == ':' || character.is_ascii_digit())
}

/// The letters of a cluster up to the first letter with an optional value
/// that has one attached (`W` in `-W:no-deprecated`); the rest is that
/// value.
fn cluster_letters<'a>(spec: &OptionSpec, letters: &'a str) -> &'a str {
    letters
        .char_indices()
        .find_map(|(position, letter)| {
            let end = position + letter.len_utf8();
            (spec.optional_letters.contains(letter) && is_attached_value(&letters[end..]))
                .then(|| &letters[..end])
        })
        .unwrap_or(letters)
}

/// A long option's name and its `=value`; with `underscores`, every `_`
/// in the name reads as `-`.
fn long_option<'a>(spec: &OptionSpec, arg: &'a str) -> (Cow<'a, str>, Option<&'a str>) {
    let (name, value) = match arg.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (arg, None),
    };
    let name = if spec.underscores && name.contains('_') {
        Cow::Owned(name.replace('_', "-"))
    } else {
        Cow::Borrowed(name)
    };
    (name, value)
}

/// Whether a long option is known to take no value.
fn is_long_flag(spec: &OptionSpec, name: &str) -> bool {
    spec.long_flags.contains(&name)
        || spec
            .long_flag_prefixes
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// Whether the argument at `index` runs code: a `-` cluster with a script
/// letter or a code letter with a finding for its value, or a long script
/// option or code option with a finding for its value.
fn runs_code(spec: &OptionSpec, args: &[String], index: usize) -> bool {
    let arg = args[index].as_str();
    let next = args.get(index + 1).map(String::as_str);
    if arg.starts_with("--") {
        let (name, value) = long_option(spec, arg);
        let name = name.as_ref();
        return spec.long_script.contains(&name)
            || (spec.long_code.contains(&name)
                && value.or(next).and_then(spec.check_value).is_some());
    }
    arg.strip_prefix('-').is_some_and(|letters| {
        let letters = cluster_letters(spec, letters);
        letters
            .chars()
            .any(|letter| spec.script_letters.contains(letter))
            || letters
                .char_indices()
                .find(|(_, letter)| spec.code_letters.contains(*letter))
                .is_some_and(|(position, letter)| {
                    let rest = &letters[position + letter.len_utf8()..];
                    let value = if rest.is_empty() { next } else { Some(rest) };
                    value.and_then(spec.check_value).is_some()
                })
    })
}
