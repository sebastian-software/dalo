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
    /// with `:` or a digit (`ruby -W:no-deprecated`): such a value is the
    /// rest of the cluster, not more letters. Whether the letter is known
    /// otherwise follows the other letter lists.
    pub(super) optional_letters: &'static str,
    /// Short option letters with an optional module attached after `:` or
    /// `=`, also after a `t` (`perl -d:Trace`, `-dt=Trace`): the module is
    /// the rest of the cluster, and `check_value` gives the finding for it
    /// like for a code letter's value. Without such a module the letter
    /// follows the other letter lists.
    pub(super) module_letters: &'static str,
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
    /// Subcommand whose operand rules also apply when no subcommand is given.
    pub(super) default_subcommand: Option<&'static str>,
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
        module_letters: "",
        long_script: &[],
        long_values: &[],
        long_code: &[],
        long_flags: &[],
        long_flag_prefixes: &[],
        script_subcommands: &[],
        subcommands: &[],
        default_subcommand: None,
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
    /// npm:pkg`): the subcommand, the operand's position and the earliest
    /// unknown option before it whose other reading (see [`Alternative`])
    /// the scan did not meet again, with its position: it may have taken
    /// the operand or an argument before it as its value.
    Specifier {
        subcommand: &'a str,
        index: usize,
        unknown: Option<(&'a str, usize)>,
    },
    /// A script file, or nothing at all.
    Nothing,
}

/// The other reading of an unknown option: the one in which it took a
/// value, so the options go on at `resume` (after the next argument, or
/// after the rest of its cluster). The scan follows the reading in which
/// the option took no value; the other reading is scanned on its own
/// unless the scan arrives at `resume` in the same subcommand, where both
/// readings meet again.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Alternative<'a> {
    /// The argument that holds the unknown option.
    option: &'a str,
    /// Its position.
    index: usize,
    /// Where the options go on in the other reading.
    resume: usize,
    /// The subcommand whose options were being scanned.
    subcommand: Option<&'a str>,
}

/// The other readings of the unknown options of one reading: those still
/// open, and those the scan did not meet again, which are scanned on their
/// own.
struct Readings<'a, 'u> {
    open: Vec<Alternative<'a>>,
    unsettled: &'u mut Vec<Alternative<'a>>,
}

impl<'a> Readings<'a, '_> {
    /// Adds the other reading of an unknown option.
    fn push(&mut self, alternative: Alternative<'a>) {
        if !self.open.contains(&alternative) {
            self.open.push(alternative);
        }
    }

    /// Settles the open alternatives at the top of the scan of the argument
    /// at `index`: one that resumes here in the same subcommand meets the
    /// scan again and is dropped; one the scan went past, or that resumes
    /// here in another subcommand, is unsettled.
    fn settle(&mut self, index: usize, subcommand: Option<&'a str>) {
        let mut kept = Vec::new();
        for alternative in std::mem::take(&mut self.open) {
            if alternative.resume > index {
                kept.push(alternative);
            } else if alternative.resume < index || alternative.subcommand != subcommand {
                self.unsettled.push(alternative);
            }
        }
        self.open = kept;
    }

    /// At the first operand or the end of the options, every open
    /// alternative is unsettled.
    fn finish(&mut self) {
        self.unsettled.append(&mut self.open);
    }

    /// The earliest unknown option whose other reading is unsettled, with
    /// its position.
    fn unknown(&self) -> Option<(&'a str, usize)> {
        self.unsettled
            .iter()
            .min_by_key(|alternative| alternative.index)
            .map(|alternative| (alternative.option, alternative.index))
    }
}

/// The first operand at `index` (or the end of the arguments): after a
/// subcommand it is a module specifier.
fn operand<'a>(
    spec: &OptionSpec,
    args: &'a [String],
    index: usize,
    readings: &mut Readings<'a, '_>,
    subcommand: Option<&'a str>,
) -> Scanned<'a> {
    readings.finish();
    match subcommand.or(spec.default_subcommand) {
        Some(subcommand) if index < args.len() => Scanned::Specifier {
            subcommand,
            index,
            unknown: readings.unknown(),
        },
        _ => Scanned::Nothing,
    }
}

/// The scan of a shell's or an interpreter's leading options: a `-`
/// cluster (getopt-style, or shell-style with `shell`), value options and
/// their values, long options, up to the first operand. An unknown option
/// may take the next argument: when the reading in which it does finds
/// inline code, the unknown option is the finding (fail closed).
///
/// The other readings are scanned from a work list, each start (and
/// subcommand) once, so the work stays quadratic in the arguments and
/// nothing recurses. Code in a reading that only an other reading reaches
/// is a finding for the unknown option of the first scan that led there.
pub(super) fn scan<'a>(spec: &OptionSpec, args: &'a [String]) -> Scanned<'a> {
    let mut unsettled = Vec::new();
    let scanned = scan_from(spec, args, 0, None, &mut unsettled);
    if matches!(scanned, Scanned::Code(..)) {
        return scanned;
    }
    let mut work: Vec<(Alternative<'a>, &'a str)> = unsettled
        .drain(..)
        .map(|alternative| (alternative, alternative.option))
        .collect();
    let mut started = Vec::new();
    let mut next = 0;
    while let Some(&(alternative, origin)) = work.get(next) {
        next += 1;
        let start = (alternative.resume.min(args.len()), alternative.subcommand);
        if started.contains(&start) {
            continue;
        }
        started.push(start);
        if let Scanned::Code(..) = scan_from(spec, args, start.0, start.1, &mut unsettled) {
            return Scanned::Code(
                AuditRule::OpaqueCommand,
                origin.to_owned(),
                vec![origin.to_owned()],
            );
        }
        work.extend(unsettled.drain(..).map(|alternative| (alternative, origin)));
    }
    scanned
}

/// One reading of the options from the argument at `start`, in the options
/// of `subcommand`, up to its first operand: the other readings of its
/// unknown options that it did not meet again go to `unsettled`.
fn scan_from<'a>(
    spec: &OptionSpec,
    args: &'a [String],
    start: usize,
    mut subcommand: Option<&'a str>,
    unsettled: &mut Vec<Alternative<'a>>,
) -> Scanned<'a> {
    let mut index = start;
    let mut readings = Readings {
        open: Vec::new(),
        unsettled,
    };
    while index < args.len() {
        readings.settle(index, subcommand);
        let arg = args[index].as_str();
        if arg == "--" {
            return operand(spec, args, index + 1, &mut readings, subcommand);
        }
        if arg == "-" {
            return operand(spec, args, index, &mut readings, subcommand);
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
            if value.is_none()
                && (spec.long_values.contains(&name) || spec.long_code.contains(&name))
            {
                index += 2;
            } else {
                if value.is_none() && !is_long_flag(spec, name) {
                    readings.push(Alternative {
                        option: arg,
                        index,
                        resume: index + 2,
                        subcommand,
                    });
                }
                index += 1;
            }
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
            return operand(spec, args, index, &mut readings, subcommand);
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
            index += 1 + values;
            continue;
        }
        let mut used = 1;
        for (position, letter) in letters.char_indices() {
            let rest = &letters[position + letter.len_utf8()..];
            // The value of a value letter: the rest of the cluster, or the
            // next argument when it is last.
            let value = if rest.is_empty() {
                args.get(index + 1).map(String::as_str)
            } else {
                Some(rest)
            };
            let module = spec
                .module_letters
                .contains(letter)
                .then(|| attached_module(rest))
                .flatten();
            let rule = if spec.script_letters.contains(letter) {
                Some(AuditRule::OpaqueCommand)
            } else if spec.code_letters.contains(letter) {
                value.and_then(spec.check_value)
            } else {
                module.and_then(spec.check_value)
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
                readings.finish();
                return match value {
                    Some(module) if spec.runner_modules.contains(&module) => {
                        Scanned::Runner(module, index + used)
                    }
                    _ => Scanned::Nothing,
                };
            }
            if spec.value_letters.contains(letter) || spec.code_letters.contains(letter) {
                if rest.is_empty() {
                    used = 2;
                }
                break;
            }
            if module.is_some()
                || (spec.optional_letters.contains(letter) && is_attached_value(rest))
            {
                // `-d:Trace`, `-W:no-deprecated`: the rest is the letter's
                // value.
                break;
            }
            if !spec.flag_letters.contains(letter) {
                // Unknown: it might take the rest of the cluster or the next
                // argument as its value, but a later letter might still run
                // code; keep scanning the cluster.
                readings.push(Alternative {
                    option: arg,
                    index,
                    resume: index + if rest.is_empty() { 2 } else { 1 },
                    subcommand,
                });
            }
        }
        index += used;
    }
    operand(spec, args, args.len(), &mut readings, subcommand)
}

/// Whether the rest of a cluster after a letter with an optional value is
/// that value: it starts with `:` or a digit.
fn is_attached_value(rest: &str) -> bool {
    rest.starts_with(|character: char| character == ':' || character.is_ascii_digit())
}

/// The module attached to a module letter: the rest of the cluster after
/// `:` or `=`, also after a `t` (Perl's `-dt:Module`); `None` without one.
fn attached_module(rest: &str) -> Option<&str> {
    let rest = rest
        .strip_prefix('t')
        .filter(|rest| rest.starts_with([':', '=']))
        .unwrap_or(rest);
    rest.strip_prefix([':', '='])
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
