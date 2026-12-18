//! The approval commands: `approve`, `accept-risk`, `revoke` and
//! `select --all-from`.
//!
//! Each takes no prompt and supports `--dry-run` and `--json`. The preview
//! (a dry run, or the report of an applied run) shows a Git-source
//! definition through the approval view ([`crate::mcp::redact::approval_view`]),
//! with its `definition_hash` and audit findings. Applying binds to the
//! preview: `approve` and `accept-risk` need `--expect <definition_hash>`;
//! under the store lock everything is read again and a mismatch is
//! `approval-changed` (exit 3) with nothing written.
//!
//! The preview shows the complete Codex tool approval policy of every
//! definition (`approval_policy` in the view), and in text the `approve`
//! warning below every policy that contains `approve`. Approval replaces
//! all older hashes for the same source and server. The preview and apply
//! both report those hashes in `dropped_hashes`.
//!
//! `new_allows` lists tools granted a neutral `allow` on a client beyond
//! the active approved definition. A legacy multi-hash record or an
//! unresolved earlier definition vouches for no tools.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::mcp::approval::{
    self, AcceptedRisk, ApprovalKey, Approvals, DroppedHash, GuardPolicy, MAX_REASON_CHARS,
};
use crate::mcp::audit::findings_hash;
use crate::mcp::config::{Config, HarnessSet, LOCAL_SOURCE_ID, Selection, SourceEntry};
use crate::mcp::credential::secret_value_heuristic;
use crate::mcp::definition::{Definition, is_valid_name};
use crate::mcp::error::{Error, Result};
use crate::mcp::hashkey;
use crate::mcp::next::Recovery;
use crate::mcp::output::{Report, Ui};
use crate::mcp::redact::{ToolPolicyView, approval_view};
use crate::mcp::resolver::{FileEntry, FileProblem, GateVerdict, SourceSnapshot};
use crate::mcp::source::history;
use crate::mcp::source::inherited::unavailable_error;
use crate::mcp::source::{load_snapshots, offered_names, prepare_snapshots};
use crate::mcp::state;
use crate::mcp::store::{Environment, StoreLock, StorePaths};
use crate::mcp::suggest::suggest;

use super::{mutate, prefix};

/// The store read for an approval command: config, lock and approvals, and
/// the validated and gated snapshots.
struct Loaded {
    paths: StorePaths,
    config: Config,
    approvals: Approvals,
    snapshots: Vec<SourceSnapshot>,
}

impl Loaded {
    fn read(paths: &StorePaths) -> Result<Self> {
        let config = paths.load_config()?;
        let approvals = approval::load(paths)?;
        let mut snapshots = load_snapshots(paths, &config);
        prepare_snapshots(&mut snapshots, &config, &approvals);
        Ok(Self {
            paths: paths.clone(),
            config,
            approvals,
            snapshots,
        })
    }

    /// The ids of the registered Git sources, the candidates of a
    /// source-id suggestion where only a Git source is accepted.
    fn git_ids(&self) -> impl Iterator<Item = &str> {
        git_ids(&self.config)
    }

    /// The names the Git sources offer, the candidates of a server-name
    /// suggestion when no source offers the server.
    fn git_offered(&self) -> Vec<String> {
        self.snapshots
            .iter()
            .filter(|snapshot| self.needs_approval(&snapshot.id))
            .flat_map(offered_names)
            .collect()
    }

    /// Whether `id` is a configured source whose definitions need approval.
    fn needs_approval(&self, id: &str) -> bool {
        self.config
            .source(id)
            .is_some_and(SourceEntry::needs_approval)
    }

    fn snapshot(&self, id: &str) -> Option<&SourceSnapshot> {
        self.snapshots.iter().find(|snapshot| snapshot.id == id)
    }
}

/// The (source, server) an approval command acts on, and its file.
struct Target<'a> {
    key: ApprovalKey,
    /// The URL of the configured source, shown next to its id; `None` when
    /// the source is no longer configured. Display only: the source id is
    /// the approval binding.
    url: Option<String>,
    file: Option<&'a FileEntry>,
}

impl Target<'_> {
    fn definition(&self) -> Option<&Definition> {
        self.file.and_then(|file| file.outcome.as_ref().ok())
    }

    fn findings(&self) -> &[crate::mcp::audit::Finding] {
        self.file.map_or(&[], |file| file.findings.as_slice())
    }

    fn definition_hash(&self) -> Option<String> {
        self.definition().map(Definition::definition_hash)
    }

    fn problem(&self) -> Option<&FileProblem> {
        self.file.and_then(|file| file.outcome.as_ref().err())
    }
}

/// Checks the server name and source id arguments against the name rule
/// before anything is read, so an invalid name never reaches
/// `approvals.toml` or `config.toml`.
fn check_names(server: Option<&str>, source: Option<&str>) -> Result<()> {
    if server.is_some_and(|server| !is_valid_name(server)) {
        return Err(Error::InvalidName {
            what: "server name",
        });
    }
    if source.is_some_and(|source| !is_valid_name(source)) {
        return Err(Error::InvalidName { what: "source id" });
    }
    Ok(())
}

/// The ids of the registered Git sources of `config`.
fn git_ids(config: &Config) -> impl Iterator<Item = &str> {
    config
        .sources
        .iter()
        .filter(|source| source.needs_approval())
        .map(|source| source.id.as_str())
}

fn not_needed(server: &str, what: &'static str, why: &'static str) -> Error {
    Error::ApprovalNotNeeded {
        server: server.to_owned(),
        what,
        why,
        suggestions: Vec::new(),
    }
}

/// [`not_needed`] when no source offers the server, with the similar names
/// the Git sources offer.
fn not_offered(loaded: &Loaded, server: &str, what: &'static str) -> Error {
    Error::ApprovalNotNeeded {
        server: server.to_owned(),
        what,
        why: "no source offers it",
        suggestions: suggest(server, loaded.git_offered()),
    }
}

/// Finds the target: with `source`, that source's file for `server`;
/// otherwise the highest-priority available file for `server`, which must
/// come from a Git source. A source that does not offer the server is
/// refused (`inherited_source_unavailable` when it cannot be read,
/// `server_not_offered` otherwise), except for `revoke`
/// (`require_file` false) when `approvals.toml` already holds an entry for
/// that (source, server); the same holds for a source id that is no longer
/// configured, refused as `source_not_found`. So a mistyped name or id
/// never records a permanent marker. When no available source offers the
/// server and nothing selects a source, the source the server was synced
/// or approved from is used when it cannot be read
/// ([`unreadable_sources`]), so the same rules report `inherited_source_unavailable`.
/// Several offering sources or conflicting saved affiliations without `--source` are
/// `source-selection-required`; `has_source_option` is false for a command
/// without `--source` (`accept-risk`), whose hint then names `select`.
fn find_target<'a>(
    loaded: &'a Loaded,
    server: &str,
    source: Option<&str>,
    what: &'static str,
    require_file: bool,
    has_source_option: bool,
) -> Result<Target<'a>> {
    let offered = |snapshot: &'a SourceSnapshot| {
        snapshot
            .files
            .iter()
            .find(|file| file.key.as_deref() == Some(server))
    };
    let selection_required = |offers: Vec<String>| Error::SourceSelectionRequired {
        server: server.to_owned(),
        offers,
        select_first: !has_source_option,
    };
    let inherited_offer = loaded
        .snapshots
        .iter()
        .any(|snapshot| snapshot.inherited && offered(snapshot).is_some());
    let (shared_source, native_source, mut recorded) = if source.is_none() {
        let registry = crate::mcp::target::Registry::load(&loaded.paths)?;
        let (shared_source, native_source) = registry.affiliation(server)?;
        let recorded = if shared_source.is_none() && inherited_offer {
            crate::mcp::target::TargetState::load(&loaded.paths, &registry)?
                .recorded_sources(server)
        } else {
            BTreeSet::new()
        };
        (shared_source, native_source, recorded)
    } else {
        (None, None, BTreeSet::new())
    };
    if recorded.len() > 1 {
        return Err(selection_required(recorded.into_iter().collect()));
    }
    let remembered = recorded
        .pop_first()
        .or(if inherited_offer { native_source } else { None });
    let source = source
        .or(shared_source.as_deref())
        .or(remembered.as_deref());
    let (id, file) = match source {
        Some(id) => {
            if id != LOCAL_SOURCE_ID && loaded.config.source(id).is_none() {
                let key = ApprovalKey::new(id, server);
                if !require_file && loaded.approvals.has_entry(&key) {
                    return Ok(Target {
                        key,
                        url: None,
                        file: None,
                    });
                }
                let aliases = crate::mcp::source::inherited::aliases(&loaded.config);
                return Err(Error::SourceNotFound {
                    id: id.to_owned(),
                    suggestions: suggest(id, loaded.git_ids().chain(aliases)),
                });
            }
            (id, loaded.snapshot(id).and_then(offered))
        }
        None => {
            let mut ordered: Vec<&SourceSnapshot> = loaded
                .snapshots
                .iter()
                .filter(|snapshot| snapshot.available)
                .collect();
            ordered.sort_by(|a, b| {
                (Reverse(a.priority), a.id.as_str()).cmp(&(Reverse(b.priority), b.id.as_str()))
            });
            let offers: Vec<(&SourceSnapshot, &FileEntry)> = ordered
                .into_iter()
                .filter_map(|snapshot| offered(snapshot).map(|file| (snapshot, file)))
                .collect();
            if inherited_offer && offers.len() > 1 {
                return Err(selection_required(
                    offers
                        .iter()
                        .map(|(snapshot, _)| snapshot.id.clone())
                        .collect(),
                ));
            }
            match offers.first() {
                Some((snapshot, file)) => (snapshot.id.as_str(), Some(*file)),
                None => {
                    // No available source offers it: a source it was synced
                    // or approved from may be one that cannot be read now.
                    let remembered = unreadable_sources(loaded, server)?;
                    if remembered.len() > 1 {
                        return Err(selection_required(
                            remembered.into_iter().map(str::to_owned).collect(),
                        ));
                    }
                    let Some(id) = remembered.first() else {
                        return Err(not_offered(loaded, server, what));
                    };
                    (*id, None)
                }
            }
        }
    };
    if !loaded.needs_approval(id) {
        return Err(not_needed(
            server,
            what,
            "its definition comes from a directory source",
        ));
    }
    let key = ApprovalKey::new(id, server);
    if file.is_none() && (require_file || !loaded.approvals.has_entry(&key)) {
        if let Some(error) = loaded.snapshot(id).and_then(unavailable_error) {
            return Err(error);
        }
        return Err(Error::ServerNotOffered {
            server: server.to_owned(),
            source_id: id.to_owned(),
        });
    }
    Ok(Target {
        key,
        url: loaded
            .config
            .source(id)
            .and_then(SourceEntry::url)
            .map(str::to_owned),
        file,
    })
}

/// The configured Git sources that cannot be read now (held, or
/// unavailable for another reason) and that `server` was synced from (a
/// state record names it) or has an entry for in `approvals.toml`, sorted
/// by id. Without a selection, these are the sources the approval
/// commands act on when no available source offers the server.
fn unreadable_sources<'a>(loaded: &'a Loaded, server: &str) -> Result<Vec<&'a str>> {
    let recorded: BTreeSet<String> = state::load(&loaded.paths)?
        .records
        .into_iter()
        .filter(|(key, _)| key.name == server)
        .filter_map(|(_, record)| record.meta.source)
        .collect();
    Ok(loaded
        .snapshots
        .iter()
        .filter(|snapshot| loaded.needs_approval(&snapshot.id))
        .filter(|snapshot| unavailable_error(snapshot).is_some())
        .filter(|snapshot| {
            recorded.contains(&snapshot.id)
                || loaded
                    .approvals
                    .has_entry(&ApprovalKey::new(&snapshot.id, server))
        })
        .map(|snapshot| snapshot.id.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

/// The preview fields every single-server command shares.
fn target_json(target: &Target<'_>) -> Value {
    let findings = target.findings();
    json!({
        "server": target.key.server,
        "source": target.key.source,
        "url": target.url,
        "file": target.file.map(|file| file.file.as_str()),
        "definition_hash": target.definition_hash(),
        "view": target.definition().map(approval_view),
        "findings": findings,
        "findings_hash": (!findings.is_empty()).then(|| findings_hash(findings)),
        "problem": target.problem().map(problem_json),
    })
}

fn problem_json(problem: &FileProblem) -> Value {
    json!({
        "rule": problem.rule,
        "field": problem.field,
        "line": problem.line,
        "column": problem.column,
    })
}

/// The text lines of a target preview.
fn target_text(target: &Target<'_>) -> String {
    let mut text = String::new();
    if let Some(hash) = target.definition_hash() {
        text.push_str(&format!("\n  definition_hash: {hash}"));
    }
    if let Some(definition) = target.definition() {
        let view = approval_view(definition);
        text.push_str(&format!("\n  view: {}", view.text()));
        if let Some(warning) = view.view.approve_warning() {
            text.push_str(&format!("\n  {warning}"));
        }
        for line in view
            .view
            .tool_policy
            .iter()
            .flat_map(ToolPolicyView::note_lines)
        {
            text.push_str(&format!("\n  {line}"));
        }
    }
    if let Some(problem) = target.problem() {
        text.push_str(&format!("\n  invalid: rule `{}`", problem.rule));
    }
    for finding in target.findings() {
        text.push_str(&format!(
            "\n  finding: {} ({}) {}",
            finding.rule.as_str(),
            finding.launcher,
            serde_json::to_string(&finding.args).unwrap_or_default()
        ));
    }
    text
}

/// Adds the conflicting manual permission rules of a definition whose
/// `tool_policy` reaches Claude Code to the preview
/// (`permission_rule_conflicts`, see [`crate::mcp::sync::preview_conflicts`]);
/// every other preview is unchanged.
fn add_conflicts(
    paths: &StorePaths,
    env: &Environment,
    target: &Target<'_>,
    data: &mut Value,
    text: &mut String,
) {
    let Some(conflicts) = target
        .definition()
        .and_then(|definition| crate::mcp::sync::preview_conflicts(paths, env, definition))
    else {
        return;
    };
    for line in conflicts.text() {
        text.push_str(&format!("\n  {line}"));
    }
    data["permission_rule_conflicts"] = json!(conflicts);
}

/// Takes the lock, creates a missing `.hash-key`, and reports its warning.
fn lock(paths: &StorePaths, ui: &mut Ui<'_>) -> Result<StoreLock> {
    let lock = paths.acquire_lock()?;
    if let Some(warning) = hashkey::ensure_under_lock(paths, &lock)? {
        ui.warn(&warning.to_string());
    }
    Ok(lock)
}

fn save(
    paths: &StorePaths,
    ui: &mut Ui<'_>,
    lock: &StoreLock,
    approvals: &Approvals,
) -> Result<()> {
    if let Some(warning) = approval::save(paths, lock, approvals)? {
        ui.warn(&warning.to_string());
    }
    Ok(())
}

/// Why a target cannot be approved: `invalid_definition` or
/// `risk_not_accepted`.
fn blocked_reason(target: &Target<'_>, approvals: &Approvals) -> Option<&'static str> {
    let Some(hash) = target.definition_hash() else {
        return Some("invalid_definition");
    };
    (!approvals.risk_accepted(&target.key, &hash, target.findings())).then_some("risk_not_accepted")
}

/// The policy the rollback guard compares: the valid parts of the
/// definition's neutral and native policy ([`GuardPolicy::of`]).
fn definition_policy(definition: Option<&Definition>) -> GuardPolicy {
    definition.map(GuardPolicy::of).unwrap_or_default()
}

/// Resolves the policies of the hashes this approval replaces.
fn earlier_policies(
    paths: &StorePaths,
    env: &Environment,
    approvals: &Approvals,
    key: &ApprovalKey,
    hash: &str,
) -> BTreeMap<String, GuardPolicy> {
    let wanted: BTreeSet<String> = approvals.guarded_hashes(key, hash);
    history::approved_policies(paths, env, &key.source, &key.server, &wanted)
}

/// The tools granted a neutral `allow` beyond the active approval.
/// Empty when `hash` is already approved.
fn new_allows(
    approvals: &Approvals,
    key: &ApprovalKey,
    hash: &str,
    approved: &GuardPolicy,
    earlier: &BTreeMap<String, GuardPolicy>,
) -> Vec<String> {
    if approvals.is_approved(key, hash) {
        return Vec::new();
    }
    approved.new_allows(
        earlier
            .iter()
            .filter(|(hash, _)| approvals.is_approved(key, hash))
            .map(|(_, policy)| policy),
    )
}

/// What the rollback guard would drop when `hash` is approved, and the new
/// neutral allows (a dry run).
fn preview_drops(
    paths: &StorePaths,
    env: &Environment,
    approvals: &Approvals,
    key: &ApprovalKey,
    hash: &str,
    approved: &GuardPolicy,
) -> (Vec<DroppedHash>, Vec<String>) {
    let earlier = earlier_policies(paths, env, approvals, key, hash);
    (
        approvals.rollback_drops(key, hash, approved, &earlier),
        new_allows(approvals, key, hash, approved, &earlier),
    )
}

/// The warning line of each new neutral `allow`.
fn new_allows_text(allows: &[String], indent: &str) -> String {
    allows
        .iter()
        .map(|tool| format!("\n{indent}{}", crate::mcp::redact::new_allow_warning(tool)))
        .collect()
}

/// The text lines of the hashes the rollback guard drops.
fn dropped_text(dropped: &[DroppedHash], dry_run: bool, indent: &str) -> String {
    dropped
        .iter()
        .map(|item| {
            format!(
                "\n{indent}{} earlier approved hash {}: {}; a rollback to it needs a new approval",
                if dry_run { "would drop" } else { "dropped" },
                item.definition_hash,
                item.reason.describe()
            )
        })
        .collect()
}

/// Checks `--expect` against the current hash.
fn check_expect(server: &str, expect: Option<&str>, current: Option<&str>) -> Result<()> {
    match expect {
        Some(expect) if Some(expect) != current => Err(Error::ApprovalChanged {
            server: server.to_owned(),
        }),
        _ => Ok(()),
    }
}

/// `approve <server> [--source <id>] --expect <definition_hash>`.
#[allow(clippy::too_many_arguments)]
pub(super) fn approve(
    paths: &StorePaths,
    env: &Environment,
    ui: &mut Ui<'_>,
    recovery: &Recovery,
    server: &str,
    source: Option<&str>,
    expect: Option<&str>,
    dry_run: bool,
) -> Result<(Report, Option<Error>)> {
    paths.require_initialized()?;
    check_names(Some(server), source)?;
    let loaded = Loaded::read(paths)?;
    let target = find_target(&loaded, server, source, "approval", true, true)?;
    let hash = target.definition_hash();
    if !dry_run && expect.is_none() {
        return Err(Error::ExpectRequired {
            command: "approve",
            value: "definition_hash",
        });
    }
    let blocked = blocked_reason(&target, &loaded.approvals);
    if blocked.is_none() {
        check_expect(server, expect, hash.as_deref())?;
    }
    let mut newly = !hash
        .as_deref()
        .is_some_and(|hash| loaded.approvals.is_approved(&target.key, hash));
    let mut dropped = Vec::new();
    let mut allows = Vec::new();
    if let (None, true, Some(hash)) = (blocked, dry_run, hash.as_deref()) {
        (dropped, allows) = preview_drops(
            paths,
            env,
            &loaded.approvals,
            &target.key,
            hash,
            &definition_policy(target.definition()),
        );
    }
    if blocked.is_none() && !dry_run {
        let lock = lock(paths, ui)?;
        let locked = Loaded::read(paths)?;
        let current = find_target(&locked, server, source, "approval", true, true)?;
        let current_hash = current.definition_hash();
        check_expect(server, expect, current_hash.as_deref())?;
        if current.key != target.key || blocked_reason(&current, &locked.approvals).is_some() {
            return Err(Error::ApprovalChanged {
                server: server.to_owned(),
            });
        }
        let mut approvals = locked.approvals.clone();
        let hash = current_hash.unwrap_or_default();
        let approved = definition_policy(current.definition());
        let earlier = earlier_policies(paths, env, &approvals, &current.key, &hash);
        allows = new_allows(&approvals, &current.key, &hash, &approved, &earlier);
        (newly, dropped) = approvals.approve_guarded(&current.key, &hash, &approved, &earlier);
        // Also when only a revoked marker was cleared.
        if approvals != locked.approvals {
            save(paths, ui, &lock, &approvals)?;
        }
    }
    let mut data = target_json(&target);
    // After the command; in a dry run, whether it is approved already.
    data["approved"] = json!(blocked.is_none() && (!dry_run || !newly));
    data["newly_approved"] = json!(blocked.is_none() && newly);
    data["blocked"] = json!(blocked);
    data["dropped_hashes"] = json!(dropped);
    data["dry_run"] = json!(dry_run);
    let mut text = match blocked {
        Some(reason) => format!(
            "`{server}` from source `{}` is blocked from approval ({reason})",
            target.key.source
        ),
        None if dry_run => format!(
            "Dry run: would have approved `{server}` from source `{}`; apply with {} --expect {}",
            target.key.source,
            super::source_flag(&target.key.source),
            hash.as_deref().unwrap_or_default()
        ),
        None if newly => format!("Approved `{server}` from source `{}`", target.key.source),
        None => format!(
            "`{server}` from source `{}` is already approved",
            target.key.source
        ),
    };
    text.push_str(&target_text(&target));
    if target
        .definition()
        .is_some_and(|definition| definition.tool_policy.is_some())
    {
        data["new_allows"] = json!(allows);
        text.push_str(&new_allows_text(&allows, "  "));
    }
    add_conflicts(paths, env, &target, &mut data, &mut text);
    text.push_str(&dropped_text(&dropped, dry_run, "  "));
    if blocked == Some("risk_not_accepted") {
        text.push_str(&format!(
            "\n  accept the findings first: {}",
            store_command(
                recovery,
                &format!(
                    "accept-risk {server} --reason <text> --expect {}",
                    hash.as_deref().unwrap_or_default()
                )
            )
        ));
    }
    let error = blocked.map(|_| Error::ApprovalBlocked { count: 1 });
    Ok((Report::new(data, text), error))
}

/// A store-level command (`approve` and `accept-risk` take no `--target`)
/// with the user's store flag, as the text output prints it: only when it
/// prints as itself on one line.
fn store_command(recovery: &Recovery, words: &str) -> String {
    recovery
        .untargeted()
        .printable(words)
        .unwrap_or_else(|| crate::term::UNPRINTABLE_COMMAND.to_owned())
}

/// Checks a risk-acceptance reason without ever echoing it.
fn check_reason(reason: &str) -> Result<()> {
    let why = if reason.trim().is_empty() {
        "it is empty"
    } else if reason.chars().count() > MAX_REASON_CHARS {
        "it is longer than 500 characters"
    } else if reason.chars().any(char::is_control) {
        "it contains control characters (use one line)"
    } else if secret_value_heuristic(reason).is_some() {
        "it looks like it contains a secret"
    } else {
        return Ok(());
    };
    Err(Error::ReasonInvalid { why })
}

/// `accept-risk <server> --reason <text> --expect <definition_hash>`.
pub(super) fn accept_risk(
    paths: &StorePaths,
    ui: &mut Ui<'_>,
    recovery: &Recovery,
    server: &str,
    reason: &str,
    expect: Option<&str>,
    dry_run: bool,
) -> Result<Report> {
    paths.require_initialized()?;
    check_names(Some(server), None)?;
    check_reason(reason)?;
    let loaded = Loaded::read(paths)?;
    let target = find_target(&loaded, server, None, "risk acceptance", true, false)?;
    let Some(hash) = target.definition_hash() else {
        return Err(Error::ApprovalBlocked { count: 1 });
    };
    if target.findings().is_empty() {
        return Err(not_needed(
            server,
            "risk acceptance",
            "it has no audit findings",
        ));
    }
    if !dry_run && expect.is_none() {
        return Err(Error::ExpectRequired {
            command: "accept-risk",
            value: "definition_hash",
        });
    }
    check_expect(server, expect, Some(&hash))?;
    let mut approvals = loaded.approvals.clone();
    if !dry_run {
        let lock = lock(paths, ui)?;
        let locked = Loaded::read(paths)?;
        let current = find_target(&locked, server, None, "risk acceptance", true, false)?;
        if current.key != target.key
            || current.definition_hash().as_deref() != Some(hash.as_str())
            || current.findings() != target.findings()
        {
            return Err(Error::ApprovalChanged {
                server: server.to_owned(),
            });
        }
        approvals = locked.approvals.clone();
        approvals.accept_risk(
            &current.key,
            AcceptedRisk {
                definition_hash: hash.clone(),
                findings_hash: findings_hash(current.findings()),
                reason: reason.to_owned(),
                accepted_at: state::now(),
            },
        );
        save(paths, ui, &lock, &approvals)?;
    }
    let verdict = approvals.verdict(&target.key, &hash, target.findings());
    let mut data = target_json(&target);
    data["approved"] = json!(!dry_run && verdict == GateVerdict::Approved);
    data["dry_run"] = json!(dry_run);
    let mut text = format!(
        "{}{} the audit findings of `{server}` from source `{}`",
        prefix(dry_run),
        if dry_run { "accepted" } else { "Accepted" },
        target.key.source
    );
    text.push_str(&target_text(&target));
    if dry_run {
        text.push_str(&format!("\n  apply with --expect {hash}"));
    }
    if verdict != GateVerdict::Approved {
        text.push_str(&format!(
            "\n  this does not approve it: {}",
            store_command(
                recovery,
                &format!(
                    "approve {server} {} --expect {hash}",
                    super::source_flag(&target.key.source)
                )
            )
        ));
    }
    Ok(Report::new(data, text))
}

/// `revoke <server> [--source <id>]`.
pub(super) fn revoke(
    paths: &StorePaths,
    ui: &mut Ui<'_>,
    server: &str,
    source: Option<&str>,
    dry_run: bool,
) -> Result<Report> {
    paths.require_initialized()?;
    check_names(Some(server), source)?;
    let loaded = Loaded::read(paths)?;
    let target = find_target(&loaded, server, source, "approval", false, true)?;
    let mut had_approval = loaded.approvals.approval(&target.key).is_some();
    if !dry_run {
        let lock = lock(paths, ui)?;
        let locked = Loaded::read(paths)?;
        let current = find_target(&locked, server, source, "approval", false, true)?;
        if current.key != target.key {
            return Err(Error::ApprovalChanged {
                server: server.to_owned(),
            });
        }
        let mut approvals = locked.approvals.clone();
        had_approval = approvals.revoke(&current.key);
        if approvals != locked.approvals {
            save(paths, ui, &lock, &approvals)?;
        }
    }
    let text = format!(
        "{}{} `{server}` from source `{}`{}",
        prefix(dry_run),
        if dry_run { "revoked" } else { "Revoked" },
        target.key.source,
        if had_approval {
            "; the next sync removes its managed entries"
        } else {
            " (it had no approval)"
        }
    );
    Ok(Report::new(
        json!({
            "server": server,
            "source": target.key.source,
            "url": target.url,
            "had_approval": had_approval,
            "dry_run": dry_run,
        }),
        text,
    ))
}

/// `select --all-from <source>`: selects every server the source offers
/// that is not selected yet, for all harnesses. It never unselects or
/// changes an existing selection.
pub(super) fn select_all_from(
    paths: &StorePaths,
    ui: &mut Ui<'_>,
    id: &str,
    dry_run: bool,
) -> Result<Report> {
    paths.require_initialized()?;
    check_names(None, Some(id))?;
    let (offered, selected) = mutate(paths, ui, dry_run, StorePaths::save_config, |config| {
        if id != LOCAL_SOURCE_ID && config.source(id).is_none() {
            let ids = config.sources.iter().map(|source| source.id.as_str());
            let aliases = crate::mcp::source::inherited::aliases(config);
            return Err(Error::SourceNotFound {
                id: id.to_owned(),
                suggestions: suggest(id, ids.chain(aliases).chain([LOCAL_SOURCE_ID])),
            });
        }
        approval::load(paths)?;
        let mut offered: Vec<String> = load_snapshots(paths, config)
            .iter()
            .find(|snapshot| snapshot.id == id)
            .map(offered_names)
            .unwrap_or_default();
        offered.sort();
        offered.dedup();
        let registry = crate::mcp::target::Registry::load(paths)?;
        let full = crate::mcp::target::TargetState::load(paths, &registry)?;
        let mut selected = Vec::new();
        for name in &offered {
            if config.selection(name).is_none() {
                let (source, _) = registry.affiliation(name)?;
                if source.as_deref().is_some_and(|source| source != id)
                    || full
                        .recorded_sources(name)
                        .iter()
                        .any(|source| source != id)
                {
                    return Err(Error::Target(
                        crate::mcp::error::TargetError::SourceHandoffRequired,
                    ));
                }
                crate::mcp::sync::release::guard(paths, &[name.clone()].into(), &BTreeSet::new())?;
                config.select(Selection {
                    native_source: None,
                    source: Some(id.to_owned()),
                    server: name.clone(),
                    harnesses: HarnessSet::All,
                });
                selected.push(name.clone());
            }
        }
        Ok((offered, selected))
    })?;
    if offered.is_empty() {
        ui.warn(&format!(
            "source `{id}` offers no servers (or is unavailable)"
        ));
    }
    let already: Vec<&String> = offered
        .iter()
        .filter(|name| !selected.contains(name))
        .collect();
    let mut text = format!(
        "{}{} {} {} from source `{id}` for all",
        prefix(dry_run),
        if dry_run { "selected" } else { "Selected" },
        selected.len(),
        if selected.len() == 1 {
            "server"
        } else {
            "servers"
        },
    );
    if !selected.is_empty() {
        text.push_str(&format!(": {}", selected.join(", ")));
    }
    if !already.is_empty() {
        text.push_str(&format!(
            "\n  already selected: {}",
            already
                .iter()
                .map(|name| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(Report::new(
        json!({
            "source": id,
            "selected": selected,
            "already_selected": already,
            "dry_run": dry_run,
        }),
        text,
    ))
}
