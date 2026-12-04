//! Interpreters that run inline code from an argument (`python -c`,
//! `node -e`, `deno eval`, `cmd /c`, ...): like a shell's `-c` script, the
//! code is opaque to the audit.

use std::borrow::Cow;

use super::spec::{check_deno_specifier, is_deno_remote};
use super::{AuditRule, Finding};

/// An interpreter whose inline-code options make it opaque.
struct Interpreter {
    /// Short option letters that run the next argument (or the rest of the
    /// cluster) as code.
    script_letters: &'static str,
    /// Short option letters that take a value (the rest of the cluster, or
    /// the next argument when it is last).
    value_letters: &'static str,
    /// Short option letters that take a value which may be code (`perl
    /// -M`): the value runs as code when `is_code` says so.
    code_letters: &'static str,
    /// Short option letters that end the interpreter's options: the rest
    /// belongs to the program they name (`python -m module ...`).
    stop_letters: &'static str,
    /// Short option letters known to take no value.
    flag_letters: &'static str,
    /// Long options that run code (`--eval`).
    long_script: &'static [&'static str],
    /// Long options that take the next argument (`--require m`).
    long_values: &'static [&'static str],
    /// Long options that take a value which may be code (`node --import
    /// data:...`): the value runs as code when `is_code` says so.
    long_code: &'static [&'static str],
    /// Long options known to take no value; any other long option might
    /// take the next argument.
    long_flags: &'static [&'static str],
    /// Prefixes of long options known to take no value but an `=value`
    /// (`deno run --allow-net`).
    long_flag_prefixes: &'static [&'static str],
    /// Subcommands (the first operand) that run code (`deno eval`).
    script_subcommands: &'static [&'static str],
    /// Subcommands (the first operand) with options of their own, scanned
    /// like the leading ones; their first operand is a module specifier
    /// the audit checks (`deno run npm:pkg`).
    subcommands: &'static [&'static str],
    /// Modules that are runners: `python -m pipx run ...` is audited as
    /// `pipx run ...`.
    runner_modules: &'static [&'static str],
    /// Whether the value of a code option is code.
    is_code: fn(&str) -> bool,
    /// Whether long option names are compared with `_` read as `-`
    /// (Node accepts `--experimental_loader` for `--experimental-loader`).
    underscores: bool,
}

/// No value is code.
fn never_code(_: &str) -> bool {
    false
}

const fn interpreter_spec() -> Interpreter {
    Interpreter {
        script_letters: "",
        value_letters: "",
        code_letters: "",
        stop_letters: "",
        flag_letters: "",
        long_script: &[],
        long_values: &[],
        long_code: &[],
        long_flags: &[],
        long_flag_prefixes: &[],
        script_subcommands: &[],
        subcommands: &[],
        runner_modules: &[],
        is_code: never_code,
        underscores: false,
    }
}

const PYTHON: Interpreter = Interpreter {
    script_letters: "c",
    value_letters: "WX",
    stop_letters: "m",
    flag_letters: "bBdEhiIOPqRsSuvVx?0123456789.",
    long_values: &["--check-hash-based-pycs"],
    long_flags: &[
        "--help",
        "--help-env",
        "--help-xoptions",
        "--help-all",
        "--version",
    ],
    runner_modules: &["pipx", "uv"],
    ..interpreter_spec()
};

const NODE: Interpreter = Interpreter {
    script_letters: "ep",
    value_letters: "rC",
    flag_letters: "chiv",
    long_script: &["--eval", "--print"],
    long_values: &[
        "--require",
        "--conditions",
        "--input-type",
        "--title",
        "--env-file",
    ],
    long_code: &["--import", "--loader", "--experimental-loader"],
    long_flags: &[
        "--check",
        "--interactive",
        "--version",
        "--help",
        "--enable-source-maps",
        "--no-warnings",
        "--no-deprecation",
        "--trace-warnings",
        "--experimental-vm-modules",
        "--watch",
        "--inspect",
        "--inspect-brk",
        "--expose-gc",
        "--preserve-symlinks",
        "--experimental-strip-types",
        "--no-experimental-strip-types",
        "--no-strip-types",
        "--experimental-transform-types",
        "--experimental-detect-module",
        "--no-experimental-detect-module",
        "--experimental-require-module",
        "--no-experimental-require-module",
        "--experimental-wasm-modules",
        "--experimental-import-meta-resolve",
        "--experimental-sqlite",
        "--no-experimental-sqlite",
        "--experimental-websocket",
        "--no-experimental-websocket",
        "--experimental-eventsource",
        "--experimental-shadow-realm",
        "--experimental-permission",
        "--permission",
        "--no-experimental-fetch",
        "--pending-deprecation",
        "--throw-deprecation",
        "--trace-deprecation",
        "--trace-uncaught",
        "--trace-exit",
        "--trace-sync-io",
        "--abort-on-uncaught-exception",
        "--frozen-intrinsics",
        "--jitless",
        "--no-addons",
        "--preserve-symlinks-main",
        "--zero-fill-buffers",
        "--insecure-http-parser",
        "--watch-preserve-output",
        "--test",
        "--inspect-wait",
    ],
    is_code: is_data_url,
    underscores: true,
    ..interpreter_spec()
};

const BUN: Interpreter = Interpreter {
    script_letters: "ep",
    value_letters: "r",
    long_script: &["--eval", "--print"],
    long_values: &["--preload", "--cwd", "--env-file", "--config"],
    long_flags: &["--bun", "--watch", "--hot", "--silent", "--smol"],
    ..interpreter_spec()
};

// Deno's options with an optional value take it only after `=`
// (`--allow-net=host`, `--watch=dir`), so they are flags here.
const DENO: Interpreter = Interpreter {
    value_letters: "cL",
    flag_letters: "qAPrRWNESI",
    long_values: &[
        "--config",
        "--import-map",
        "--cert",
        "--location",
        "--seed",
        "--ext",
        "--preload",
        "--require",
        "--conditions",
        "--log-level",
        "--node-modules-linker",
        "--min-dep-age",
    ],
    long_flags: &[
        "--quiet",
        "--unstable",
        "--cached-only",
        "--check",
        "--no-check",
        "--coverage",
        "--env-file",
        "--frozen",
        "--hmr",
        "--inspect",
        "--inspect-brk",
        "--inspect-wait",
        "--lock",
        "--no-clear-screen",
        "--no-code-cache",
        "--no-config",
        "--no-lock",
        "--no-npm",
        "--no-prompt",
        "--no-remote",
        "--node-modules-dir",
        "--reload",
        "--vendor",
        "--watch",
        "--watch-exclude",
    ],
    long_flag_prefixes: &["--allow-", "--deny-", "--unstable-"],
    long_script: &["--eval"],
    script_subcommands: &["eval"],
    subcommands: &["run", "repl"],
    ..interpreter_spec()
};

// A letter missing from both the value and the flag letters is unknown:
// an inline-code option after it is still found (fail closed). Letters
// with an optional attached value (`ruby -x[dir]`, `perl -l[octal]`) are
// left unknown on purpose.

const RUBY: Interpreter = Interpreter {
    script_letters: "e",
    value_letters: "ICEr",
    flag_letters: "acdhlnpsSvwWy",
    long_flags: &[
        "--version",
        "--verbose",
        "--help",
        "--disable-gems",
        "--jit",
    ],
    long_values: &["--encoding"],
    ..interpreter_spec()
};

// Perl turns a `-M`/`-m` value into a `use` statement and runs it: only a
// plain module name with an optional import list is no code.
const PERL: Interpreter = Interpreter {
    script_letters: "eE",
    value_letters: "I",
    code_letters: "Mm",
    flag_letters: "acfhnpsStTuUvwWX",
    is_code: is_perl_code,
    ..interpreter_spec()
};

const PHP: Interpreter = Interpreter {
    script_letters: "rBRE",
    value_letters: "cdzt",
    stop_letters: "f",
    flag_letters: "aChHiqlmnsvwe",
    long_script: &[
        "--run",
        "--process-begin",
        "--process-code",
        "--process-end",
    ],
    long_values: &["--php-ini", "--define", "--zend-extension"],
    long_flags: &["--no-php-ini", "--info", "--modules", "--version", "--help"],
    ..interpreter_spec()
};

const LUA: Interpreter = Interpreter {
    script_letters: "e",
    value_letters: "l",
    flag_letters: "iEvW",
    ..interpreter_spec()
};

const RSCRIPT: Interpreter = Interpreter {
    script_letters: "e",
    long_flags: &["--vanilla", "--verbose", "--default-packages", "--version"],
    ..interpreter_spec()
};

const OSASCRIPT: Interpreter = Interpreter {
    script_letters: "e",
    value_letters: "l",
    ..interpreter_spec()
};

/// Whether a module specifier is a `data:` URL as the WHATWG URL parser
/// reads it: surrounding spaces and control characters and every tab and
/// newline are ignored, and the scheme is case-insensitive.
fn is_data_url(specifier: &str) -> bool {
    let mut scheme = specifier
        .trim_matches(|character: char| character <= ' ')
        .chars()
        .filter(|character| !matches!(character, '\t' | '\n' | '\r'));
    "data:".chars().all(|expected| {
        scheme
            .next()
            .is_some_and(|character| character.eq_ignore_ascii_case(&expected))
    })
}

/// Whether a `perl -M`/`-m` value is code: anything but a plain module.
fn is_perl_code(value: &str) -> bool {
    !is_perl_module(value)
}

/// Whether a `perl -M`/`-m` value is a plain module: `[-]Name(::Name)*`,
/// optionally with `=` and an import list of letters, digits, `_`, `,`,
/// `:`, `.` and `-`.
fn is_perl_module(value: &str) -> bool {
    let value = value.strip_prefix('-').unwrap_or(value);
    let (name, imports) = match value.split_once('=') {
        Some((name, imports)) => (name, imports),
        None => (value, ""),
    };
    let identifier = |part: &str| {
        part.bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    name.split("::").all(identifier)
        && imports
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_,:.-".contains(&byte))
}

/// Whether `program` is a Python launcher: `python`, `python3`,
/// `python3.12`, `python3.13t` (free-threaded), `pythonw`, `pypy3`, `py`.
fn is_python(program: &str) -> bool {
    if program == "py" {
        return true;
    }
    ["python", "pypy"].iter().any(|prefix| {
        program.strip_prefix(prefix).is_some_and(|version| {
            let version = version.strip_suffix('w').unwrap_or(version);
            let version = version.strip_suffix('t').unwrap_or(version);
            version
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
        })
    })
}

fn interpreter(program: &str) -> Option<&'static Interpreter> {
    if is_python(program) {
        return Some(&PYTHON);
    }
    Some(match program {
        "node" | "nodejs" => &NODE,
        "bun" => &BUN,
        "deno" => &DENO,
        "ruby" | "jruby" | "truffleruby" => &RUBY,
        "perl" => &PERL,
        "php" => &PHP,
        "lua" | "luajit" => &LUA,
        "rscript" => &RSCRIPT,
        "osascript" => &OSASCRIPT,
        _ => return None,
    })
}

/// Audits an interpreter: inline code (`python -c`, `--import data:`,
/// `deno eval`, `cmd /c`) is `opaque-command`, a runner module (`python -m
/// pipx run ...`) is audited as that runner, and a module specifier
/// (`deno run npm:pkg`) is checked like a runner's spec. Returns whether
/// the arguments did any of this; `false` when the interpreter runs a file
/// or `program` (the normalized basename) is no interpreter this table
/// knows.
pub(super) fn audit(program: &str, args: &[String], findings: &mut Vec<Finding>) -> bool {
    let scanned = match program {
        "cmd" => cmd_command(args).map_or(Scanned::Nothing, |(o, f)| Scanned::Code(o, f)),
        "powershell" | "pwsh" => {
            powershell_command(program, args).map_or(Scanned::Nothing, |(o, f)| Scanned::Code(o, f))
        }
        _ => match interpreter(program) {
            Some(spec) => scan(spec, args),
            None => Scanned::Nothing,
        },
    };
    match scanned {
        Scanned::Code(option, found) => findings.push(Finding::new(
            AuditRule::OpaqueCommand,
            format!("{program} {option}"),
            found,
        )),
        Scanned::Runner(module, start) => {
            super::audit_into(module, &args[start..], true, findings);
        }
        Scanned::Specifier {
            subcommand,
            index,
            unknown,
        } => {
            let launcher = format!("{program} {subcommand}");
            if let Some(unknown) = unknown
                && args[index..].iter().any(|arg| is_deno_remote(arg))
            {
                // The unknown option may have taken the operand: the
                // specifier is unknown (fail closed).
                findings.push(Finding::new(
                    AuditRule::UnparsedLauncher,
                    launcher,
                    vec![unknown.to_owned()],
                ));
            } else if let Some(rule) = check_deno_specifier(&args[index]) {
                findings.push(Finding::new(rule, launcher, vec![args[index].clone()]));
            }
        }
        Scanned::Nothing => return false,
    }
    true
}

/// What the scan of an interpreter's leading options found.
enum Scanned<'a> {
    /// Inline code: the option (the launcher suffix) and the matched
    /// arguments.
    Code(String, Vec<String>),
    /// A runner module (`python -m pipx`) and where its arguments start.
    Runner(&'a str, usize),
    /// The first operand after a subcommand with options (`deno run
    /// npm:pkg`): the subcommand, the operand's position and the last
    /// unknown option before it, which may have taken it as its value.
    Specifier {
        subcommand: &'a str,
        index: usize,
        unknown: Option<&'a str>,
    },
    /// A script file, or nothing at all.
    Nothing,
}

/// The first operand at `index`: when an unknown option came before it and
/// code runs later, the unknown option is the finding (fail closed);
/// after a subcommand it is a module specifier.
fn operand<'a>(
    spec: &Interpreter,
    args: &'a [String],
    index: usize,
    unknown: Option<&'a str>,
    subcommand: Option<&'a str>,
) -> Scanned<'a> {
    if let Some(unknown) = unknown
        && (index..args.len()).any(|later| runs_code(spec, args, later))
    {
        return Scanned::Code(unknown.to_owned(), vec![unknown.to_owned()]);
    }
    match subcommand {
        Some(subcommand) if index < args.len() => Scanned::Specifier {
            subcommand,
            index,
            unknown,
        },
        _ => Scanned::Nothing,
    }
}

/// The getopt-style scan of an interpreter's leading options. An unknown
/// option may take the next argument: when an inline-code option follows
/// later, the unknown option is the finding (fail closed).
fn scan<'a>(spec: &Interpreter, args: &'a [String]) -> Scanned<'a> {
    let mut index = 0;
    // The last unknown option that may have taken the next argument.
    let mut unknown: Option<&str> = None;
    // The subcommand whose options are being scanned (`deno run`).
    let mut subcommand: Option<&str> = None;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" {
            return operand(spec, args, index + 1, unknown, subcommand);
        }
        if arg == "-" {
            return operand(spec, args, index, unknown, subcommand);
        }
        if arg.starts_with("--") {
            let (name, value) = long_option(spec, arg);
            let name = name.as_ref();
            let next = args.get(index + 1);
            if spec.long_script.contains(&name)
                || (spec.long_code.contains(&name)
                    && value.or(next.map(String::as_str)).is_some_and(spec.is_code))
            {
                let mut found = vec![arg.to_owned()];
                if value.is_none() {
                    found.extend(next.cloned());
                }
                return Scanned::Code(name.to_owned(), found);
            }
            if value.is_none()
                && (spec.long_values.contains(&name) || spec.long_code.contains(&name))
            {
                index += 2;
                unknown = None;
            } else {
                index += 1;
                unknown = (value.is_none() && !is_long_flag(spec, name)).then_some(arg);
            }
            continue;
        }
        let Some(letters) = arg.strip_prefix('-') else {
            // The first operand: a script file, or a code subcommand.
            if subcommand.is_none() {
                if spec.script_subcommands.contains(&arg) {
                    let mut found = vec![arg.to_owned()];
                    found.extend(args.get(index + 1).cloned());
                    return Scanned::Code(arg.to_owned(), found);
                }
                if spec.subcommands.contains(&arg) {
                    subcommand = Some(arg);
                    index += 1;
                    continue;
                }
            }
            return operand(spec, args, index, unknown, subcommand);
        };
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
            if spec.script_letters.contains(letter)
                || (spec.code_letters.contains(letter) && value.is_some_and(spec.is_code))
            {
                let mut found = vec![arg.to_owned()];
                if rest.is_empty() {
                    found.extend(args.get(index + 1).cloned());
                }
                return Scanned::Code(format!("-{letter}"), found);
            }
            if spec.stop_letters.contains(letter) {
                let scanned = operand(spec, args, index, unknown.or(cluster_unknown), None);
                return match value {
                    Some(module)
                        if matches!(scanned, Scanned::Nothing)
                            && spec.runner_modules.contains(&module) =>
                    {
                        Scanned::Runner(module, index + if rest.is_empty() { 2 } else { 1 })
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
            if !spec.flag_letters.contains(letter) {
                // Unknown: it might take a value, but a later letter might
                // still run code; keep scanning the cluster.
                cluster_unknown = Some(arg);
            }
        }
        unknown = cluster_unknown;
        index += used;
    }
    Scanned::Nothing
}

/// A long option's name and its `=value`; with `underscores`, every `_`
/// in the name reads as `-`.
fn long_option<'a>(spec: &Interpreter, arg: &'a str) -> (Cow<'a, str>, Option<&'a str>) {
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
fn is_long_flag(spec: &Interpreter, name: &str) -> bool {
    spec.long_flags.contains(&name)
        || spec
            .long_flag_prefixes
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// Whether the argument at `index` runs code: a `-` cluster with a script
/// letter or a code letter with code as its value, or a long script
/// option or code option with code as its value.
fn runs_code(spec: &Interpreter, args: &[String], index: usize) -> bool {
    let arg = args[index].as_str();
    let next = args.get(index + 1).map(String::as_str);
    if arg.starts_with("--") {
        let (name, value) = long_option(spec, arg);
        let name = name.as_ref();
        return spec.long_script.contains(&name)
            || (spec.long_code.contains(&name) && value.or(next).is_some_and(spec.is_code));
    }
    arg.strip_prefix('-').is_some_and(|letters| {
        letters
            .chars()
            .any(|letter| spec.script_letters.contains(letter))
            || letters
                .char_indices()
                .find(|(_, letter)| spec.code_letters.contains(*letter))
                .is_some_and(|(position, letter)| {
                    let rest = &letters[position + letter.len_utf8()..];
                    let value = if rest.is_empty() { next } else { Some(rest) };
                    value.is_some_and(spec.is_code)
                })
    })
}

/// `cmd /c ...`, `/k` or `/r`: the rest of the command line is a command
/// string cmd parses itself (`&`, `|`, `%VAR%`), opaque like `sh -c`.
fn cmd_command(args: &[String]) -> Option<(String, Vec<String>)> {
    for (index, arg) in args.iter().enumerate() {
        let lower = arg.to_ascii_lowercase();
        let switch = lower.strip_prefix('/')?;
        if let Some(letter) = switch
            .chars()
            .next()
            .filter(|letter| "ckr".contains(*letter))
        {
            return Some((format!("/{letter}"), args[index..].to_vec()));
        }
    }
    None
}

/// PowerShell parameters that take a value, as `(name, shortest prefix)`.
const POWERSHELL_VALUES: &[(&str, usize)] = &[
    ("executionpolicy", 2),
    ("ep", 2),
    ("windowstyle", 1),
    ("outputformat", 1),
    ("inputformat", 2),
    ("configurationname", 4),
    ("workingdirectory", 2),
    ("wd", 2),
    ("version", 1),
    ("psconsolefile", 2),
    ("settingsfile", 2),
    ("custompipename", 2),
];

/// PowerShell's `-Command` (`-c`) and `-EncodedCommand` (`-e`, `-ec`), in
/// any case and abbreviation, with `-`, `--` or `/`. Windows PowerShell
/// (`powershell`) also runs a leading operand as a command; `-File` (`-f`)
/// ends the parameters.
fn powershell_command(program: &str, args: &[String]) -> Option<(String, Vec<String>)> {
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let lower = arg.to_ascii_lowercase();
        let name = lower
            .strip_prefix("--")
            .or_else(|| lower.strip_prefix('-'))
            .or_else(|| lower.strip_prefix('/'));
        let Some(name) = name else {
            // An operand: Windows PowerShell runs it as a command, pwsh as
            // a script file.
            return (program == "powershell")
                .then(|| ("-command".to_owned(), args[index..].to_vec()));
        };
        let name = name.split_once(':').map_or(name, |(name, _)| name);
        let is = |full: &str, shortest: usize| name.len() >= shortest && full.starts_with(name);
        if is("command", 1) || is("encodedcommand", 1) || name == "ec" {
            return Some((format!("-{name}"), args[index..].to_vec()));
        }
        if is("file", 1) {
            return None;
        }
        let takes_value = POWERSHELL_VALUES
            .iter()
            .any(|(full, shortest)| is(full, *shortest));
        index += if takes_value && !lower.contains(':') {
            2
        } else {
            1
        };
    }
    None
}
