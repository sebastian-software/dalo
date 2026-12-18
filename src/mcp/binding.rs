//! `bindings.toml`: machine-local credential bindings (ADR 0015). A binding
//! connects a team-managed HTTP server to a local header helper the user
//! owns; Dalo renders it natively into Claude Code (`headersHelper`) and
//! Codex (`http_headers_helper`) and never runs it.
//!
//! ```toml
//! schema_version = 1
//!
//! [[binding]]
//! server = "stellara-knowledge"
//! targets = ["default-claude", "default-codex"]
//! command = "/Users/me/.codex/helpers/stellara-knowledge-headers"
//! args = ["--alias", "stellara"]
//! origin = "https://knowledge.example:443"
//! created = 1793462400
//! updated = 1793462400
//! ```
//!
//! - A binding is keyed by server and target; a (server, target) pair has
//!   at most one binding. One binding may serve several targets with the
//!   same helper; `bind --target` splits them when the helpers differ.
//! - `origin` is the scheme, host and effective port of the definition's URL
//!   the binding was confirmed for ([`origin_of`]). When the definition's URL
//!   moves to another origin, sync blocks the entry
//!   ([`ORIGIN_CHANGED`]) until the user binds again.
//! - The binding holds no timeout: both clients give the helper a fixed
//!   [`HELPER_TIME_LIMIT_SECONDS`].
//! - A binding never enters a definition hash and never bypasses approval:
//!   only a resolved, approved definition is rendered at all.
//! - `command` and `args` can hold secret-manager references. They are shown
//!   only in the previews of `bind`, `unbind` and adoption (the second
//!   documented exception of [`crate::mcp::redact`]); [`HeaderHelper`] and
//!   [`Binding`] redact them from their `Debug` form. `status`, `inventory`
//!   and `doctor` show a binding only through [`CredentialBindingView`]:
//!   its kind, origin and targets, and a helper problem by its code.
//!
//! The file follows the store rules: created on the first write, written
//! atomically under the store lock with mode `0600`, parsed strictly. Any
//! deviation, an unknown key or a duplicate (server, target) pair included,
//! makes it corrupt (`bindings_corrupt`), and it is never rewritten. [`save`]
//! refuses to write what [`Bindings::parse`] would reject.

pub(crate) mod capture;
mod command;
pub mod shell;

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use toml_edit::{Array, ArrayOfTables, DocumentMut, Table, value};

use crate::mcp::adapter::{Adapter, Gap, Rendered};
use crate::mcp::config::Harness;
use crate::mcp::definition::{Auth, Definition, Transport, is_valid_name};
use crate::mcp::error::{Error, Result};
use crate::mcp::spanned::{self, Corrupt, Entry, NodeKind, Parse, corrupt, find};
use crate::mcp::store::{StoreLock, StorePaths, StoreWarning, write_atomic};

pub use command::{HelperProblem, check_args, check_command, inspect};

/// The schema version of `bindings.toml`.
pub const SCHEMA_VERSION: i64 = 1;

/// The fixed time both clients give a header helper per connection
/// (measured with Claude Code 2.1.346 and codex-cli 0.177.4; neither
/// `MCP_TIMEOUT`, Claude Code's `timeout` nor Codex's `startup_timeout_sec`
/// changes it).
pub const HELPER_TIME_LIMIT_SECONDS: u32 = 10;

/// The gap field of every credential-binding gap.
pub const GAP_FIELD: &str = "credential_binding";
/// Gap reason: the definition's URL moved to another origin.
pub const ORIGIN_CHANGED: &str = "binding_origin_changed";
/// Gap reason: the harness or the transport cannot carry a header helper.
pub const UNSUPPORTED: &str = "binding_unsupported";
/// Gap reason: the definition authenticates through OAuth.
pub const AUTH_CONFLICT: &str = "binding_auth_conflict";

/// A local header helper: an absolute command and its arguments.
#[derive(Clone, PartialEq, Eq)]
pub struct HeaderHelper {
    /// The absolute path of the helper.
    pub command: String,
    /// Its arguments.
    pub args: Vec<String>,
}

impl HeaderHelper {
    /// The native helper value: the command and its arguments as one
    /// POSIX-shell-quoted string, as both clients run it.
    pub fn shell_command(&self) -> String {
        shell::join(
            std::iter::once(self.command.as_str()).chain(self.args.iter().map(String::as_str)),
        )
    }

    /// Splits a native helper value into an absolute command and its
    /// arguments; `None` when it is not one absolute command with literal
    /// arguments (see [`shell::split`]).
    pub fn from_shell_command(text: &str) -> Option<Self> {
        let mut words = shell::split(text)?.into_iter();
        let command = words.next()?;
        let args: Vec<String> = words.collect();
        (command::valid_syntax(&command) && args.iter().all(|arg| command::valid_arg(arg)))
            .then_some(Self { command, args })
    }
}

impl fmt::Debug for HeaderHelper {
    /// The command and arguments can hold secret-manager references.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HeaderHelper(<redacted>)")
    }
}

/// One credential binding.
#[derive(Clone, PartialEq, Eq)]
pub struct Binding {
    /// The server name.
    pub server: String,
    /// The target ids it serves; never empty.
    pub targets: BTreeSet<String>,
    /// The helper.
    pub helper: HeaderHelper,
    /// The origin it was confirmed for ([`origin_of`]).
    pub origin: String,
    /// When it was created, in Unix epoch seconds.
    pub created: u64,
    /// When it was last changed, in Unix epoch seconds.
    pub updated: u64,
}

impl fmt::Debug for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Binding")
            .field("server", &self.server)
            .field("targets", &self.targets)
            .field("helper", &self.helper)
            .field("origin", &self.origin)
            .field("created", &self.created)
            .field("updated", &self.updated)
            .finish()
    }
}

/// The redacted view of a credential binding that `status`, `inventory` and
/// `doctor` show: never the helper's `command` or `args`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CredentialBindingView {
    /// Always `headers_helper`.
    pub kind: &'static str,
    /// The origin it was confirmed for.
    pub origin: String,
    /// The target ids it serves.
    pub targets: Vec<String>,
    /// Why the helper cannot run here ([`HelperProblem::as_str`]); `null`
    /// when it can. Nothing is run to tell.
    pub problem: Option<&'static str>,
}

impl CredentialBindingView {
    /// The one-line text form: `credential_binding=headers_helper origin=...
    /// targets=...`, and the problem when there is one.
    pub fn text(&self) -> String {
        let mut text = format!(
            "credential_binding={} origin={} targets={}",
            self.kind,
            self.origin,
            self.targets.join(",")
        );
        if let Some(problem) = self.problem {
            text.push_str(&format!(" problem={problem}"));
        }
        text
    }
}

impl Binding {
    /// The redacted view, with the helper inspected on disk (`stat` only).
    pub fn view(&self) -> CredentialBindingView {
        CredentialBindingView {
            kind: "headers_helper",
            origin: self.origin.clone(),
            targets: self.targets.iter().cloned().collect(),
            problem: inspect(&self.helper.command)
                .problem
                .map(HelperProblem::as_str),
        }
    }
}

/// The parsed `bindings.toml`, in canonical order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bindings {
    bindings: Vec<Binding>,
}

/// The canonical origin of a URL: lowercase scheme and host, the effective
/// port, an IPv6 host in brackets; user info, path and query are not part of
/// it. `None` unless it is an `http` or `https` URL.
pub fn origin_of(url: &str) -> Option<String> {
    let shape = crate::mcp::credential::parse_url_shape(url)?;
    let scheme = shape.scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    if shape.host.is_empty() {
        return None;
    }
    let port = match shape.port.filter(|port| !port.is_empty()) {
        Some(port) => port.parse::<u16>().ok()?,
        None => default,
    };
    let host = shape.host.to_ascii_lowercase();
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    Some(format!("{scheme}://{host}:{port}"))
}

impl Bindings {
    /// Every binding, in canonical order.
    pub fn iter(&self) -> impl Iterator<Item = &Binding> {
        self.bindings.iter()
    }

    /// The binding of a server for a target.
    pub fn get(&self, server: &str, target: &str) -> Option<&Binding> {
        self.bindings
            .iter()
            .find(|binding| binding.server == server && binding.targets.contains(target))
    }

    /// Binds a server for one target and returns the binding it replaces.
    /// A binding of the same server with the same helper and origin takes
    /// the target in; otherwise a new binding is created. Binding a target
    /// again to the helper and origin it already has changes nothing, keeps
    /// `created` and `updated`, and replaces nothing.
    pub fn bind(
        &mut self,
        server: &str,
        target: &str,
        helper: &HeaderHelper,
        origin: &str,
        now: u64,
    ) -> Option<Binding> {
        if self
            .get(server, target)
            .is_some_and(|binding| binding.helper == *helper && binding.origin == origin)
        {
            return None;
        }
        let previous = self.unbind(server, target);
        match self.bindings.iter_mut().find(|binding| {
            binding.server == server && binding.helper == *helper && binding.origin == origin
        }) {
            Some(binding) => {
                binding.targets.insert(target.to_owned());
                binding.updated = now;
            }
            None => self.bindings.push(Binding {
                server: server.to_owned(),
                targets: [target.to_owned()].into(),
                helper: helper.clone(),
                origin: origin.to_owned(),
                created: now,
                updated: now,
            }),
        }
        self.sort();
        previous
    }

    /// Removes the binding of a server for one target and returns it as it
    /// was (with all its targets). A binding left without targets is
    /// dropped.
    pub fn unbind(&mut self, server: &str, target: &str) -> Option<Binding> {
        let index = self
            .bindings
            .iter()
            .position(|binding| binding.server == server && binding.targets.contains(target))?;
        let previous = self.bindings[index].clone();
        self.bindings[index].targets.remove(target);
        if self.bindings[index].targets.is_empty() {
            self.bindings.remove(index);
        }
        // The order is by targets, so a binding that lost one may move.
        self.sort();
        Some(previous)
    }

    fn sort(&mut self) {
        self.bindings
            .sort_by(|a, b| (&a.server, &a.targets).cmp(&(&b.server, &b.targets)));
    }

    /// Parses `bindings.toml` text.
    pub fn parse(text: &str, path: &Path) -> Result<Self> {
        parse(text)
            .map_err(|failure| spanned::versioned_error(text, path, failure, bindings_corrupt))
    }

    /// Renders the canonical text.
    pub fn render(&self) -> String {
        let mut document = DocumentMut::new();
        document["schema_version"] = value(SCHEMA_VERSION);
        if !self.bindings.is_empty() {
            let mut array = ArrayOfTables::new();
            for binding in &self.bindings {
                let mut table = Table::new();
                table["server"] = value(binding.server.as_str());
                let mut targets = Array::new();
                for target in &binding.targets {
                    targets.push(target.as_str());
                }
                table["targets"] = value(targets);
                table["command"] = value(binding.helper.command.as_str());
                if !binding.helper.args.is_empty() {
                    let mut args = Array::new();
                    for arg in &binding.helper.args {
                        args.push(arg.as_str());
                    }
                    table["args"] = value(args);
                }
                table["origin"] = value(binding.origin.as_str());
                table["created"] = value(i64::try_from(binding.created).unwrap_or(i64::MAX));
                table["updated"] = value(i64::try_from(binding.updated).unwrap_or(i64::MAX));
                array.push(table);
            }
            document["binding"] = toml_edit::Item::ArrayOfTables(array);
        }
        document.to_string()
    }
}

fn bindings_corrupt(path: PathBuf, line: usize, column: usize, field: String) -> Error {
    Error::BindingsCorrupt {
        path,
        line,
        column,
        field,
    }
}

/// `Err(Ok(version))` for an unsupported schema version.
fn parse(text: &str) -> std::result::Result<Bindings, std::result::Result<i64, Corrupt>> {
    let root = spanned::parse_versioned(text, SCHEMA_VERSION)?;
    parse_tables(&root).map_err(Err)
}

/// One `[[binding]]` table, with its field path.
struct Item<'e> {
    base: String,
    entries: &'e [Entry],
    offset: Option<usize>,
}

impl<'e> Item<'e> {
    fn field(&self, key: &str) -> String {
        format!("{}.{key}", self.base)
    }

    fn entry(&self, key: &str) -> Parse<&'e Entry> {
        find(self.entries, key).map_or_else(|| corrupt(self.field(key), self.offset), Ok)
    }

    fn string(&self, key: &str, valid: impl Fn(&str) -> bool) -> Parse<String> {
        let entry = self.entry(key)?;
        match &entry.value.kind {
            NodeKind::String(text) if valid(text) => Ok(text.clone()),
            _ => corrupt(self.field(key), entry.value_offset()),
        }
    }

    fn strings(
        &self,
        entry: &Entry,
        key: &str,
        valid: impl Fn(&str) -> bool,
    ) -> Parse<Vec<String>> {
        let NodeKind::Array(nodes) = &entry.value.kind else {
            return corrupt(self.field(key), entry.value_offset());
        };
        nodes
            .iter()
            .map(|node| match &node.kind {
                NodeKind::String(text) if valid(text) => Ok(text.clone()),
                _ => corrupt(self.field(key), node.offset()),
            })
            .collect()
    }

    fn time(&self, key: &str) -> Parse<u64> {
        let entry = self.entry(key)?;
        match &entry.value.kind {
            NodeKind::Integer(time) => u64::try_from(*time)
                .map_or_else(|_| corrupt(self.field(key), entry.value_offset()), Ok),
            _ => corrupt(self.field(key), entry.value_offset()),
        }
    }
}

fn parse_tables(root: &[Entry]) -> Parse<Bindings> {
    const TOP: [&str; 2] = ["schema_version", "binding"];
    const KEYS: [&str; 7] = [
        "server", "targets", "command", "args", "origin", "created", "updated",
    ];
    if let Some(entry) = root.iter().find(|entry| !TOP.contains(&entry.key.as_str())) {
        return corrupt("", entry.key_offset());
    }
    let mut bindings = Bindings::default();
    let Some(entry) = find(root, "binding") else {
        return Ok(bindings);
    };
    let NodeKind::Array(nodes) = &entry.value.kind else {
        return corrupt("binding", entry.value_offset());
    };
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    for (position, node) in nodes.iter().enumerate() {
        let base = format!("binding[{position}]");
        let NodeKind::Table(entries) = &node.kind else {
            return corrupt(base, node.offset());
        };
        let item = Item {
            base,
            entries,
            offset: node.offset(),
        };
        if let Some(entry) = entries
            .iter()
            .find(|entry| !KEYS.contains(&entry.key.as_str()))
        {
            return corrupt(item.base, entry.key_offset());
        }
        let server = item.string("server", is_valid_name)?;
        let targets_entry = item.entry("targets")?;
        let list = item.strings(targets_entry, "targets", is_valid_name)?;
        let targets: BTreeSet<String> = list.iter().cloned().collect();
        if targets.is_empty() || targets.len() != list.len() {
            return corrupt(item.field("targets"), targets_entry.value_offset());
        }
        let command = item.string("command", command::valid_syntax)?;
        let args = match find(entries, "args") {
            Some(entry) => item.strings(entry, "args", command::valid_arg)?,
            None => Vec::new(),
        };
        let origin = item.string("origin", |text| origin_of(text).as_deref() == Some(text))?;
        let binding = Binding {
            targets,
            helper: HeaderHelper { command, args },
            origin,
            created: item.time("created")?,
            updated: item.time("updated")?,
            server,
        };
        for target in &binding.targets {
            if !seen.insert((binding.server.clone(), target.clone())) {
                return corrupt(item.field("targets"), targets_entry.value_offset());
            }
        }
        bindings.bindings.push(binding);
    }
    bindings.sort();
    Ok(bindings)
}

/// Loads `bindings.toml`; a missing file has no bindings.
pub fn load(paths: &StorePaths) -> Result<Bindings> {
    match spanned::read_store_file(&paths.bindings, bindings_corrupt)? {
        Some(text) => Bindings::parse(&text, &paths.bindings),
        None => Ok(Bindings::default()),
    }
}

/// Writes `bindings.toml` atomically with mode `0600`. Call only while
/// holding the lock. The rendered text must parse back to `bindings`, so a
/// write can never turn the file corrupt: text the parser rejects fails as
/// `bindings_corrupt`, text that parses to other bindings (a broken
/// internal invariant) as an `io_error` with `InvalidData`.
pub fn save(
    paths: &StorePaths,
    _lock: &StoreLock,
    bindings: &Bindings,
) -> Result<Option<StoreWarning>> {
    let text = bindings.render();
    match Bindings::parse(&text, &paths.bindings) {
        Ok(parsed) if parsed == *bindings => {}
        // Parsed but different: the in-memory bindings broke the canonical
        // order or another internal invariant. Nothing on disk is corrupt,
        // so this is no `bindings_corrupt`; nothing is written.
        Ok(_) => {
            return Err(Error::Io {
                operation: "verify the rendered",
                path: paths.bindings.clone(),
                kind: std::io::ErrorKind::InvalidData,
            });
        }
        Err(error) => return Err(error),
    }
    write_atomic(&paths.bindings, text.as_bytes())
}

/// The bindings that apply to one scoped store view: those of its target,
/// or of each harness's compatibility target without one.
#[derive(Clone, Copy)]
pub(crate) struct BindingLookup<'a> {
    bindings: &'a Bindings,
    target: Option<&'a str>,
}

impl<'a> BindingLookup<'a> {
    /// The lookup for the store view of `paths`.
    pub(crate) fn new(bindings: &'a Bindings, paths: &'a StorePaths) -> Self {
        Self {
            bindings,
            target: paths.target.as_ref().map(|target| target.id.as_str()),
        }
    }

    /// The binding of a server for a harness in this view.
    pub(crate) fn get(&self, server: &str, harness: Harness) -> Option<&'a Binding> {
        self.bindings.get(server, self.target_id(harness))
    }

    /// The target whose bindings apply to `harness` in this view.
    pub(crate) fn target_id(&self, harness: Harness) -> &'a str {
        self.target
            .unwrap_or_else(|| crate::mcp::target::default_id(harness))
    }
}

/// The code of a gap [`blocking_gap`] gave (`ORIGIN_CHANGED`,
/// `AUTH_CONFLICT` or `UNSUPPORTED`); `None` for any other gap.
pub(crate) fn blocking_code(gap: &Gap) -> Option<&'static str> {
    if gap.field != GAP_FIELD || gap.severity != crate::mcp::adapter::GapSeverity::Important {
        return None;
    }
    [ORIGIN_CHANGED, AUTH_CONFLICT, UNSUPPORTED]
        .into_iter()
        .find(|code| gap.reason.starts_with(&format!("`{code}`")))
}

/// How the `bind` of a hint names the helper ([`rebind_hint`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RebindHelper {
    /// `--from-harness`: the held entry carries exactly the stored helper
    /// ([`capture::holds_bound_helper`]), so capturing re-confirms it.
    FromHarness,
    /// `--headers-helper <path>` with one `--arg` placeholder for each of
    /// the stored helper's `args` arguments, since capturing would take
    /// another helper, or none, from the entry.
    Explicit {
        /// How many arguments the stored helper has.
        args: usize,
    },
}

impl RebindHelper {
    /// The form for `binding`, given whether the held entry carries exactly
    /// its helper.
    pub(crate) fn for_binding(holds_bound_helper: bool, binding: &Binding) -> Self {
        if holds_bound_helper {
            Self::FromHarness
        } else {
            Self::explicit(&binding.helper)
        }
    }

    /// The explicit form for `helper`: one `--arg` placeholder per argument.
    pub(crate) fn explicit(helper: &HeaderHelper) -> Self {
        Self::Explicit {
            args: helper.args.len(),
        }
    }

    /// The words that name the helper in the command. The placeholders
    /// never show the stored helper's `command` or `args`: hints may be
    /// shared, and arguments can select a profile.
    pub(crate) fn words(self) -> String {
        match self {
            Self::FromHarness => "--from-harness".to_owned(),
            Self::Explicit { args: 0 } => "--headers-helper <path>".to_owned(),
            Self::Explicit { args: 1 } => "--headers-helper <path> --arg <arg>".to_owned(),
            Self::Explicit { args } => {
                let mut words = "--headers-helper <path>".to_owned();
                for index in 1..=args {
                    words.push_str(&format!(" --arg <arg-{index}>"));
                }
                words
            }
        }
    }
}

/// The command, for a hint, that confirms the binding of `server` on
/// `target` for a moved origin, through `recovery`, naming the helper as
/// `helper` says ([`RebindHelper`]). `--dry-run` is appended for a preview.
pub(crate) fn rebind_hint(
    server: &str,
    target: &str,
    helper: RebindHelper,
    dry_run: bool,
    recovery: &crate::mcp::next::Recovery,
) -> String {
    let target = crate::error::shell_quote_argument(target);
    let helper = helper.words();
    let dry_run = if dry_run { " --dry-run" } else { "" };
    recovery.untargeted().hint(&format!(
        "bind {server} {helper} --target {target}{dry_run}"
    ))
}

/// What resolves the blocking binding gap among `gaps`, for a notice: the
/// `bind` that confirms a moved origin ([`rebind_hint`]), or the `unbind` of
/// a binding that no longer applies, each through `recovery` (the user's
/// store) and on the binding's own `target`, so it cannot touch the bindings
/// of other targets or another store. `helper` tells how the `bind` names
/// the helper ([`RebindHelper`]); it is asked only for a moved origin.
/// `None` without such a gap.
pub(crate) fn gap_hint(
    gaps: &[Gap],
    server: &str,
    target: &str,
    helper: impl FnOnce() -> RebindHelper,
    recovery: &crate::mcp::next::Recovery,
) -> Option<String> {
    let code = gaps.iter().find_map(blocking_code)?;
    let unbind = recovery.untargeted().hint(&format!(
        "unbind {server} --target {}",
        crate::error::shell_quote_argument(target)
    ));
    Some(if code == ORIGIN_CHANGED {
        format!(
            "run {} to confirm the new origin, or {unbind} to remove the binding",
            rebind_hint(server, target, helper(), false, recovery)
        )
    } else {
        format!("run {unbind} to remove the credential binding")
    })
}

/// The important gap that blocks a bound definition: it is no longer HTTP,
/// it switched to OAuth, or its URL moved to another origin.
pub(crate) fn blocking_gap(definition: &Definition, binding: &Binding) -> Option<Gap> {
    let reason = match &definition.transport {
        Transport::Stdio { .. } => format!(
            "`{UNSUPPORTED}`: the credential binding needs an HTTP server, and the definition is no longer one"
        ),
        Transport::Http {
            auth: Auth::OAuth { .. },
            ..
        } => format!(
            "`{AUTH_CONFLICT}`: the definition now authenticates through OAuth, which the header helper cannot replace"
        ),
        Transport::Http { url, .. }
            if origin_of(url).as_deref() != Some(binding.origin.as_str()) =>
        {
            format!(
                "`{ORIGIN_CHANGED}`: the origin of the definition's URL changed since the credential binding was confirmed; the entry is not written until the binding is confirmed for the new origin"
            )
        }
        Transport::Http { .. } => return None,
    };
    Some(Gap::important(GAP_FIELD, reason))
}

/// Renders a definition with its binding, if any: a binding that no longer
/// fits blocks the entry with an important gap and is not rendered.
pub(crate) fn render(
    adapter: &dyn Adapter,
    definition: &Definition,
    binding: Option<&Binding>,
) -> Rendered {
    let Some(binding) = binding else {
        return adapter.render(definition, None);
    };
    match blocking_gap(definition, binding) {
        Some(gap) => {
            let mut rendered = adapter.render(definition, None);
            rendered.gaps.push(gap);
            rendered
        }
        None => adapter.render(definition, Some(&binding.helper)),
    }
}

#[cfg(test)]
mod tests;
