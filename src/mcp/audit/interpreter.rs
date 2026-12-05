//! Interpreters that run inline code from an argument (`python -c`,
//! `node -e`, `deno eval`, `cmd /c`, ...): like a shell's `-c` script, the
//! code is opaque to the audit.

use std::borrow::Cow;

use super::scan::{OptionSpec, Scanned, option_spec, scan};
use super::spec::{check_deno_modules, check_deno_specifier, is_data_url, is_deno_audited};
use super::{AuditRule, Finding};

const PYTHON: OptionSpec = OptionSpec {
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
    ..option_spec()
};

const NODE: OptionSpec = OptionSpec {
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
    check_value: inline_data_url,
    underscores: true,
    ..option_spec()
};

const BUN: OptionSpec = OptionSpec {
    script_letters: "ep",
    value_letters: "r",
    long_script: &["--eval", "--print"],
    long_values: &["--preload", "--cwd", "--env-file", "--config"],
    long_flags: &["--bun", "--watch", "--hot", "--silent", "--smol"],
    ..option_spec()
};

// Deno's options with an optional value take it only after `=`
// (`--allow-net=host`, `--watch=dir`), so they are flags here. The modules
// that `--preload` and `--require` run before the main module are checked
// like it; Deno documents their value as "a list", without saying how it
// is separated, so the check reads it whole and split at commas (fail
// closed). `deno x` (and its `dx` alias) runs a package binary like `npx`:
// its operand is a package, an npm one when it names no scheme.
const DENO: OptionSpec = OptionSpec {
    value_letters: "cL",
    flag_letters: "qAPrRWNESI",
    long_values: &[
        "--config",
        "--import-map",
        "--cert",
        "--location",
        "--seed",
        "--ext",
        "--conditions",
        "--log-level",
        "--node-modules-linker",
        "--min-dep-age",
        "--port",
        "--host",
    ],
    long_code: &["--preload", "--require"],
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
        "--open",
        "--parallel",
        "--reload",
        "--vendor",
        "--watch",
        "--watch-exclude",
        "--watch-hmr",
    ],
    long_flag_prefixes: &["--allow-", "--deny-", "--unstable-"],
    long_script: &["--eval"],
    script_subcommands: &["eval"],
    subcommands: &["run", "serve", "repl", "x"],
    default_subcommand: Some("run"),
    check_value: check_deno_modules,
    ..option_spec()
};

// A letter missing from both the value and the flag letters is unknown:
// an inline-code option after it is still found (fail closed). Letters
// with an optional attached value (`ruby -x[dir]`, `perl -l[octal]`) are
// left unknown on purpose. Only a value that starts with `:` or a digit
// (`ruby -W:no-deprecated`) ends the cluster, for the letters that take
// such a value; Perl's `-d:Module` is a module letter (see `PERL`).

const RUBY: OptionSpec = OptionSpec {
    script_letters: "e",
    value_letters: "ICEr",
    flag_letters: "acdhlnpsSvwWy",
    optional_letters: "W",
    long_flags: &[
        "--version",
        "--verbose",
        "--help",
        "--disable-gems",
        "--jit",
    ],
    long_values: &[
        "--encoding",
        "--enable",
        "--disable",
        "--dump",
        "--backtrace-limit",
    ],
    ..option_spec()
};

// Perl turns a `-M`/`-m` value into a `use` statement and runs it, and so
// the module of `-d:Module` (also `-d=Module`, `-dt:Module`) into `use
// Devel::Module`, with `=` an import list: only a plain module name with an
// optional import list is no code. A `-d` without a module is unknown.
const PERL: OptionSpec = OptionSpec {
    script_letters: "eE",
    value_letters: "I",
    code_letters: "Mm",
    flag_letters: "acfhnpsStTuUvwWX",
    module_letters: "d",
    check_value: perl_code,
    ..option_spec()
};

const PHP: OptionSpec = OptionSpec {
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
    ..option_spec()
};

const LUA: OptionSpec = OptionSpec {
    script_letters: "e",
    value_letters: "l",
    flag_letters: "iEvW",
    ..option_spec()
};

const RSCRIPT: OptionSpec = OptionSpec {
    script_letters: "e",
    long_flags: &["--vanilla", "--verbose", "--default-packages", "--version"],
    ..option_spec()
};

const OSASCRIPT: OptionSpec = OptionSpec {
    script_letters: "e",
    value_letters: "l",
    ..option_spec()
};

/// A Node module specifier that is a `data:` URL is inline code.
fn inline_data_url(specifier: &str) -> Option<AuditRule> {
    is_data_url(specifier).then_some(AuditRule::OpaqueCommand)
}

/// A `perl -M`/`-m` value or `-d:` module is code unless it is a plain
/// module.
fn perl_code(value: &str) -> Option<AuditRule> {
    (!is_perl_module(value)).then_some(AuditRule::OpaqueCommand)
}

/// Whether a `perl -M`/`-m` value or `-d:` module is a plain module:
/// `[-]Name(::Name)*`, optionally with `=` and an import list of letters,
/// digits, `_`, `,`, `:`, `.` and `-`.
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

/// Matches the base name or a numeric version suffix such as php8.3.
fn versioned(program: &str, name: &str) -> bool {
    program.strip_prefix(name).is_some_and(|version| {
        version.is_empty()
            || version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

fn interpreter(program: &str) -> Option<&'static OptionSpec> {
    if is_python(program) {
        return Some(&PYTHON);
    }
    Some(match program {
        "node" | "nodejs" => &NODE,
        "bun" => &BUN,
        "deno" => &DENO,
        "jruby" | "truffleruby" => &RUBY,
        _ if versioned(program, "ruby") => &RUBY,
        _ if versioned(program, "perl") => &PERL,
        _ if versioned(program, "php") => &PHP,
        "lua" | "luajit" => &LUA,
        "rscript" => &RSCRIPT,
        "osascript" => &OSASCRIPT,
        _ => return None,
    })
}

/// Audits an interpreter: inline code (`python -c`, `--import data:`,
/// `deno eval`, `cmd /c`) is `opaque_command`, a runner module (`python -m
/// pipx run ...`) is audited as that runner, and a module specifier
/// (`deno run npm:pkg`) is checked like a runner's spec. Returns whether
/// the arguments did any of this; `false` when the interpreter runs a file
/// or `program` (the normalized basename) is no interpreter this table
/// knows.
pub(super) fn audit(program: &str, args: &[String], findings: &mut Vec<Finding>) -> bool {
    if program == "dx" {
        // `dx ...` is `deno x ...`.
        let deno_args: Vec<String> = std::iter::once("x".to_owned())
            .chain(args.iter().cloned())
            .collect();
        return audit("deno", &deno_args, findings);
    }
    let scanned = match program {
        "cmd" => cmd_command(args).map_or(Scanned::Nothing, |(o, f)| {
            Scanned::Code(AuditRule::OpaqueCommand, o, f)
        }),
        "powershell" | "pwsh" => powershell_command(program, args)
            .map_or(Scanned::Nothing, |(o, f)| {
                Scanned::Code(AuditRule::OpaqueCommand, o, f)
            }),
        _ => match interpreter(program) {
            Some(spec) => scan(spec, args),
            None => Scanned::Nothing,
        },
    };
    match scanned {
        Scanned::Code(rule, option, found) => {
            findings.push(Finding::new(rule, format!("{program} {option}"), found));
        }
        Scanned::Runner(module, start) => {
            super::audit_into(module, &args[start..], true, findings);
        }
        Scanned::Specifier {
            subcommand,
            index,
            unknown,
        } => {
            let launcher = format!("{program} {subcommand}");
            if let Some((unknown, from)) = unknown
                && args[from..]
                    .iter()
                    .any(|arg| is_deno_audited(&deno_operand(subcommand, arg)))
            {
                // The unknown option may have taken the operand: the
                // specifier is unknown (fail closed).
                findings.push(Finding::new(
                    AuditRule::UnparsedLauncher,
                    launcher,
                    vec![unknown.to_owned()],
                ));
            } else if let Some(rule) = check_deno_specifier(&deno_operand(subcommand, &args[index]))
            {
                findings.push(Finding::new(rule, launcher, vec![args[index].clone()]));
            }
        }
        Scanned::Nothing => return false,
    }
    true
}

/// The module specifier of a Deno subcommand's operand. `deno x` runs a
/// package: a name without a scheme or a path is an npm package (`deno x
/// pkg@1.2.3` runs `npm:pkg@1.2.3`).
fn deno_operand<'a>(subcommand: &str, operand: &'a str) -> Cow<'a, str> {
    if subcommand != "x" || operand.contains(':') || operand.starts_with(['.', '/', '\\']) {
        Cow::Borrowed(operand)
    } else {
        Cow::Owned(format!("npm:{operand}"))
    }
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
