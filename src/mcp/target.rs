//! Target registry and the persistence boundary for independent client roots.
//!
//! The existing resolver and per-harness journal operate on a scoped view.
//! This boundary validates the complete persisted store before projecting that
//! view and merges its writes under the existing store lock. Other targets'
//! pending records are never exposed to settlement by the scoped executor.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, value};

use crate::mcp::adapter::adapter_for;
use crate::mcp::config::{Config, Harness, HarnessSet, SCHEMA_VERSION, Selection, parse_sources};
use crate::mcp::definition::is_valid_name;
use crate::mcp::error::{Error, Result, TargetError};
use crate::mcp::spanned::{self, Node, NodeKind};
use crate::mcp::state::State;
use crate::mcp::store::{Environment, StorePaths};

/// A registered configuration-root target. Compatibility roots remain ambient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    /// Stable identity, independent of location.
    pub id: String,
    /// Immutable adapter association.
    pub harness: Harness,
    /// An absolute pinned root, or the legacy environment-based root.
    pub config_dir: Option<PathBuf>,
}

/// The stable compatibility identity for a harness.
pub fn default_id(harness: Harness) -> &'static str {
    match harness {
        Harness::Claude => "default-claude",
        Harness::Codex => "default-codex",
        Harness::Antigravity => "default-antigravity",
    }
}

impl Target {
    /// Bind a named root without changing any other process environment.
    pub fn environment(&self, ambient: &Environment) -> Environment {
        let mut env = ambient.clone();
        if let Some(root) = &self.config_dir {
            match self.harness {
                Harness::Claude => env.claude_config_dir = Some(root.as_os_str().to_owned()),
                Harness::Codex => env.codex_home = Some(root.as_os_str().to_owned()),
                Harness::Antigravity => {
                    env.antigravity_config_dir = Some(root.as_os_str().to_owned());
                }
            }
        }
        env
    }

    /// Resolve the actual adapter file, including Claude's legacy precedence.
    pub fn file(&self, ambient: &Environment) -> Result<PathBuf> {
        let env = self.environment(ambient);
        let adapter = adapter_for(self.harness).expect("registered harness has an adapter");
        Ok(adapter.locate(&env, crate::mcp::adapter::Scope::User)?.file)
    }
}

fn invalid(refusal: TargetError) -> Error {
    Error::Target(refusal)
}

fn version(table: &Table) -> Result<i64> {
    match table.get("schema_version").and_then(Item::as_integer) {
        Some(v @ SCHEMA_VERSION) => Ok(v),
        Some(found) => Err(Error::SchemaUnsupported {
            path: PathBuf::from("MCP store"),
            found,
        }),
        _ => Err(invalid(TargetError::SchemaUnsupported)),
    }
}

fn exact_keys(table: &Table, keys: &[&str]) -> Result<()> {
    if table.iter().any(|(key, _)| !keys.contains(&key)) {
        return Err(invalid(TargetError::StoreCorrupt));
    }
    Ok(())
}

fn string<'a>(table: &'a Table, key: &str) -> Result<&'a str> {
    table
        .get(key)
        .and_then(Item::as_str)
        .ok_or_else(|| invalid(TargetError::StoreCorrupt))
}

fn tables(doc: &Table, key: &str) -> Result<Vec<Table>> {
    match doc.get(key) {
        None => Ok(Vec::new()),
        Some(item) => item
            .as_array_of_tables()
            .map(|a| a.iter().cloned().collect())
            .ok_or_else(|| invalid(TargetError::StoreCorrupt)),
    }
}

fn array_tables(doc: &mut DocumentMut, key: &str, tables: impl IntoIterator<Item = Table>) {
    let mut array = ArrayOfTables::new();
    for table in tables {
        array.push(table);
    }
    doc.remove(key);
    if !array.is_empty() {
        doc[key] = Item::ArrayOfTables(array);
    }
}

fn harness(text: &str) -> Result<Harness> {
    match text {
        "claude" => Ok(Harness::Claude),
        "codex" => Ok(Harness::Codex),
        "antigravity" => Ok(Harness::Antigravity),
        _ => Err(invalid(TargetError::HarnessInvalid)),
    }
}

type SourceAffiliation = (Option<String>, Option<String>);

enum SourceChoice {
    Shared(SourceAffiliation),
    Conflict(BTreeSet<String>),
}

fn choice(rows: &BTreeSet<&SourceAffiliation>) -> SourceChoice {
    let effective: BTreeSet<String> = rows
        .iter()
        .filter_map(|(source, native)| source.as_ref().or(native.as_ref()).cloned())
        .collect();
    if effective.len() > 1 {
        return SourceChoice::Conflict(effective);
    }
    let source = rows.iter().find_map(|(source, _)| source.clone());
    let mut native: BTreeSet<String> = rows
        .iter()
        .filter_map(|(_, native)| native.clone())
        .collect();
    let native = if native.len() == 1 {
        native.pop_first()
    } else {
        None
    };
    SourceChoice::Shared((source, native))
}

fn source_required(server: &str, offers: &BTreeSet<String>) -> Error {
    Error::SourceSelectionRequired {
        server: server.to_owned(),
        offers: offers.iter().cloned().collect(),
        select_first: true,
    }
}

/// The complete normalized config, with selections keyed by target and name.
pub struct Registry {
    /// Shared sources and the compatibility view.
    pub config: Config,
    /// Every target, sorted by stable ID.
    pub targets: BTreeMap<String, Target>,
    selections: BTreeMap<(String, String), SourceAffiliation>,
}

impl Registry {
    /// Strictly validate schema 2 without mutating it.
    pub fn parse(text: &str) -> Result<Self> {
        let doc =
            toml_edit::Document::parse(text).map_err(|_| invalid(TargetError::StoreCorrupt))?;
        let root = doc.as_table();
        version(root)?;
        let mut targets: BTreeMap<String, Target> = Harness::ALL
            .into_iter()
            .map(|h| {
                let id = default_id(h).to_owned();
                (
                    id.clone(),
                    Target {
                        id,
                        harness: h,
                        config_dir: None,
                    },
                )
            })
            .collect();
        let mut selections = BTreeMap::new();
        for table in tables(root, "targets")? {
            exact_keys(&table, &["id", "harness", "config_dir"])?;
            let id = string(&table, "id")?.to_owned();
            if !is_valid_name(&id) || targets.contains_key(&id) {
                return Err(invalid(TargetError::IdInvalid));
            }
            let h = harness(string(&table, "harness")?)?;
            let root = PathBuf::from(string(&table, "config_dir")?);
            if !root.is_absolute() || root.components().any(|c| matches!(c, Component::ParentDir)) {
                return Err(invalid(TargetError::PathInvalid));
            }
            targets.insert(
                id.clone(),
                Target {
                    id,
                    harness: h,
                    config_dir: Some(root),
                },
            );
        }
        for table in tables(root, "selections")? {
            exact_keys(&table, &["server", "targets", "source", "native_source"])?;
            if ["source", "native_source"].iter().any(|key| {
                table
                    .get(key)
                    .is_some_and(|source| !source.as_str().is_some_and(is_valid_name))
            }) {
                return Err(invalid(TargetError::SelectionSourceInvalid));
            }
            let server = string(&table, "server")?;
            if !is_valid_name(server) {
                return Err(invalid(TargetError::SelectionInvalid));
            }
            let ids = table
                .get("targets")
                .and_then(Item::as_array)
                .ok_or_else(|| invalid(TargetError::SelectionInvalid))?;
            if ids.is_empty() {
                return Err(invalid(TargetError::SelectionInvalid));
            }
            for id in ids {
                let id = id
                    .as_str()
                    .filter(|id| targets.contains_key(*id))
                    .ok_or_else(|| invalid(TargetError::ReferenceUnknown))?;
                if selections
                    .insert(
                        (id.to_owned(), server.to_owned()),
                        (
                            table
                                .get("source")
                                .and_then(Item::as_str)
                                .map(str::to_owned),
                            table
                                .get("native_source")
                                .and_then(Item::as_str)
                                .map(str::to_owned),
                        ),
                    )
                    .is_some()
                {
                    return Err(invalid(TargetError::SelectionDuplicate));
                }
            }
        }
        exact_keys(
            root,
            &["schema_version", "sources", "targets", "selections"],
        )?;
        let config = Config {
            sources: parse_sources(text, root).map_err(|_| invalid(TargetError::StoreCorrupt))?,
            selections: Vec::new(),
            source_conflicts: Default::default(),
        };
        Ok(Self {
            config,
            targets,
            selections,
        })
    }

    /// Validate the complete store, including mixed-version references.
    pub fn load(paths: &StorePaths) -> Result<Self> {
        paths.require_initialized()?;
        let bytes = fs::read(&paths.config).map_err(|e| Error::io("read", &paths.config, &e))?;
        let text = String::from_utf8(bytes).map_err(|_| Error::ConfigCorrupt {
            path: paths.config.clone(),
            line: 1,
            column: 1,
            field: String::new(),
            rule: crate::mcp::rule::Rule::NotUtf8,
        })?;
        let registry = Self::parse(&text).map_err(|error| {
            syntax_position(&text, &error).map_or(error, |(line, column)| Error::ConfigCorrupt {
                path: paths.config.clone(),
                line,
                column,
                field: String::new(),
                rule: crate::mcp::rule::Rule::TomlSyntax,
            })
        })?;
        if let Some(target) = &paths.target
            && registry.targets.get(&target.id) != Some(target)
        {
            return Err(invalid(TargetError::ContextChanged));
        }
        Ok(registry)
    }

    fn selected(&self, id: Option<&str>) -> BTreeSet<String> {
        match id {
            Some(id) => [id.to_owned()].into(),
            None => Harness::ALL
                .into_iter()
                .map(|h| default_id(h).to_owned())
                .collect(),
        }
    }

    fn source_choices(&self) -> BTreeMap<&str, SourceChoice> {
        let mut rows: BTreeMap<&str, BTreeSet<&SourceAffiliation>> = BTreeMap::new();
        for ((_, name), affiliation) in &self.selections {
            rows.entry(name).or_default().insert(affiliation);
        }
        rows.into_iter()
            .map(|(name, rows)| (name, choice(&rows)))
            .collect()
    }

    /// The targets that select a server, sorted by id.
    pub(crate) fn targets_selecting(&self, server: &str) -> Vec<&Target> {
        self.selections
            .keys()
            .filter(|(_, name)| name == server)
            .filter_map(|(id, _)| self.targets.get(id))
            .collect()
    }

    /// The source and remembered native fallback shared by every target.
    pub(crate) fn affiliation(&self, server: &str) -> Result<SourceAffiliation> {
        match self.source_choices().remove(server) {
            Some(SourceChoice::Shared(affiliation)) => Ok(affiliation),
            Some(SourceChoice::Conflict(offers)) => Err(source_required(server, &offers)),
            None => Ok(SourceAffiliation::default()),
        }
    }

    /// Explicit source choice changes the affiliation of every selected
    /// target for this server while retaining each target's membership.
    pub(crate) fn set_affiliation(&mut self, selection: &Selection) {
        for ((_, name), affiliation) in &mut self.selections {
            if name == &selection.server {
                *affiliation = (selection.source.clone(), selection.native_source.clone());
            }
        }
    }

    /// Projects target membership with the store-wide source choices.
    pub fn view(&self, id: Option<&str>) -> Result<Config> {
        let selected = self.selected(id);
        self.view_matching(|id| selected.contains(id))
    }

    /// Projects selections across all registered targets.
    pub(crate) fn view_all(&self) -> Result<Config> {
        self.view_matching(|_| true)
    }

    fn view_matching(&self, includes: impl Fn(&str) -> bool) -> Result<Config> {
        let mut by_name: BTreeMap<String, BTreeSet<Harness>> = BTreeMap::new();
        for (target, name) in self.selections.keys() {
            if includes(target) {
                let target = self
                    .targets
                    .get(target)
                    .ok_or_else(|| invalid(TargetError::ReferenceUnknown))?;
                by_name
                    .entry(name.clone())
                    .or_default()
                    .insert(target.harness);
            }
        }
        let choices = self.source_choices();
        let mut config = self.config.clone();
        for (server, harnesses) in by_name {
            let (source, native_source) = match &choices[server.as_str()] {
                SourceChoice::Shared(affiliation) => affiliation.clone(),
                SourceChoice::Conflict(offers) => {
                    config
                        .source_conflicts
                        .insert(server.clone(), offers.clone());
                    SourceAffiliation::default()
                }
            };
            config.selections.push(Selection {
                source,
                native_source,
                server,
                harnesses: if harnesses.len() == Harness::ALL.len() {
                    HarnessSet::All
                } else {
                    HarnessSet::Only(harnesses)
                },
            });
        }
        Ok(config)
    }

    /// Merge scoped target membership and retain the shared source choices.
    pub fn update(&mut self, id: Option<&str>, config: &Config) -> Result<()> {
        let selected = self.selected(id);
        let choices: BTreeMap<_, _> = self
            .source_choices()
            .into_iter()
            .map(|(name, choice)| (name.to_owned(), choice))
            .collect();
        let mut retained = BTreeSet::new();
        let mut updated_affiliations = BTreeMap::new();
        for selection in &config.selections {
            let affiliation = match choices.get(&selection.server) {
                Some(SourceChoice::Conflict(_)) => None,
                Some(SourceChoice::Shared((source, native))) => {
                    if source
                        .as_ref()
                        .zip(selection.source.as_ref())
                        .is_some_and(|(old, new)| old != new)
                    {
                        return Err(invalid(TargetError::SourceHandoffRequired));
                    }
                    Some((
                        source.clone().or_else(|| selection.source.clone()),
                        native.clone().or_else(|| selection.native_source.clone()),
                    ))
                }
                None => Some((selection.source.clone(), selection.native_source.clone())),
            };
            for target in &selected {
                let t = self
                    .targets
                    .get(target)
                    .ok_or_else(|| invalid(TargetError::ReferenceUnknown))?;
                if !selection.harnesses.contains(t.harness) {
                    continue;
                }
                let key = (target.clone(), selection.server.clone());
                if let Some(affiliation) = &affiliation {
                    self.selections.insert(key.clone(), affiliation.clone());
                } else if let Some(SourceChoice::Conflict(offers)) = choices.get(&selection.server)
                    && !self.selections.contains_key(&key)
                {
                    return Err(source_required(&selection.server, offers));
                }
                retained.insert(key);
            }
            if let Some(affiliation) = affiliation {
                updated_affiliations.insert(&selection.server, affiliation);
            }
        }
        for ((_, name), previous) in &mut self.selections {
            if let Some(affiliation) = updated_affiliations.get(name) {
                previous.clone_from(affiliation);
            }
        }
        self.selections
            .retain(|key, _| !selected.contains(&key.0) || retained.contains(key));
        self.update_sources(config);
        Ok(())
    }

    /// Replaces the shared source registrations while retaining target pins.
    pub(crate) fn update_sources(&mut self, config: &Config) {
        self.config.sources = config.native_sources().cloned().collect();
        // A removed native registration must not leave a remembered fallback
        // that could silently bind a later reuse of its id in another target.
        for (_, native) in self.selections.values_mut() {
            if native.as_deref().is_some_and(|id| {
                id != crate::mcp::config::LOCAL_SOURCE_ID && self.config.source(id).is_none()
            }) {
                *native = None;
            }
        }
    }

    /// Canonical schema 2; independent approval and lock schemas stay unchanged.
    pub fn render(&self) -> String {
        let mut doc = self.config.source_document();
        array_tables(
            &mut doc,
            "targets",
            self.targets.values().filter_map(|t| {
                let root = t.config_dir.as_ref()?;
                let mut table = Table::new();
                table["id"] = value(&t.id);
                table["harness"] = value(t.harness.as_str());
                table["config_dir"] = value(root.to_str().expect("validated UTF-8 target root"));
                Some(table)
            }),
        );
        let mut by_name: BTreeMap<(&str, &SourceAffiliation), Array> = BTreeMap::new();
        let choices = self.source_choices();
        for ((id, name), source) in &self.selections {
            let source = match &choices[name.as_str()] {
                SourceChoice::Shared(affiliation) => affiliation,
                SourceChoice::Conflict(_) => source,
            };
            by_name.entry((name, source)).or_default().push(id.as_str());
        }
        array_tables(
            &mut doc,
            "selections",
            by_name.into_iter().map(|((name, source), ids)| {
                let mut table = Table::new();
                table["server"] = value(name);
                if let Some(source) = &source.0 {
                    table["source"] = value(source);
                }
                if let Some(source) = &source.1 {
                    table["native_source"] = value(source);
                }
                table["targets"] = value(ids);
                table
            }),
        );
        doc.to_string()
    }
}

/// Full persisted state, grouped before projecting into the legacy journal.
pub struct TargetState {
    releases: Vec<crate::mcp::state::release::Release>,
    states: BTreeMap<String, State>,
}

/// The 1-based position of a TOML syntax error behind a generic
/// `target-store-corrupt` refusal, so the persisted file can name the place to
/// fix. Structural refusals of valid TOML keep their target code.
fn syntax_position(text: &str, error: &Error) -> Option<(usize, usize)> {
    if !matches!(error, Error::Target(TargetError::StoreCorrupt)) {
        return None;
    }
    let syntax = toml_edit::Document::parse(text).err()?;
    let offset = syntax.span().map_or(0, |span| span.start);
    Some(spanned::line_column(text, offset))
}

impl TargetState {
    /// Validate every record, even records outside the command filter.
    pub fn load(paths: &StorePaths, registry: &Registry) -> Result<Self> {
        let text = match fs::read_to_string(&paths.state) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "schema_version = 2\n".to_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                return Err(Error::StateCorrupt {
                    path: paths.state.clone(),
                    line: 1,
                    column: 1,
                    field: String::new(),
                });
            }
            Err(e) => return Err(Error::io("read", &paths.state, &e)),
        };
        Self::parse(&text, paths, registry).map_err(|error| {
            syntax_position(&text, &error).map_or(error, |(line, column)| Error::StateCorrupt {
                path: paths.state.clone(),
                line,
                column,
                field: String::new(),
            })
        })
    }

    /// Parses `state.toml` text exactly as [`TargetState::load`] does; `save`
    /// checks its rendered text with it before writing.
    pub(crate) fn parse(text: &str, paths: &StorePaths, registry: &Registry) -> Result<Self> {
        let doc =
            toml_edit::Document::parse(text).map_err(|_| invalid(TargetError::StoreCorrupt))?;
        let table = doc.as_table();
        version(table)?;
        exact_keys(table, &["schema_version", "records", "pending_releases"])?;
        // Keep the persisted shape restriction: inline arrays (including an
        // empty `records = []`) are not the target store's array of tables.
        if table
            .get("records")
            .is_some_and(|item| !item.is_array_of_tables())
        {
            return Err(invalid(TargetError::StoreCorrupt));
        }
        let mut root = spanned::table_entries(text, table);
        let mut grouped: BTreeMap<String, Vec<(usize, Node)>> = BTreeMap::new();
        if let Some(records) = root.iter_mut().find(|entry| entry.key == "records") {
            let NodeKind::Array(items) = &mut records.value.kind else {
                return Err(invalid(TargetError::StoreCorrupt));
            };
            for (position, mut record) in items.drain(..).enumerate() {
                let NodeKind::Table(entries) = &mut record.kind else {
                    return Err(invalid(TargetError::StoreCorrupt));
                };
                let string = |key| {
                    entries
                        .iter()
                        .find_map(|entry| match &entry.value.kind {
                            NodeKind::String(text) if entry.key == key => Some(text.as_str()),
                            _ => None,
                        })
                        .ok_or_else(|| invalid(TargetError::StoreCorrupt))
                };
                let h = harness(string("harness")?)?;
                let id = string("target")?.to_owned();
                registry
                    .targets
                    .get(&id)
                    .filter(|target| target.harness == h)
                    .ok_or_else(|| invalid(TargetError::ReferenceUnknown))?;
                entries.retain(|entry| entry.key != "target");
                grouped.entry(id).or_default().push((position, record));
            }
        }
        let mut states = BTreeMap::new();
        for (id, records) in grouped {
            states.insert(
                id,
                State::parse_parts(
                    records.iter().map(|(position, record)| (*position, record)),
                    None,
                    text,
                    &paths.state,
                )?,
            );
        }
        let releases = State::parse_parts(
            std::iter::empty(),
            root.iter().find(|entry| entry.key == "pending_releases"),
            text,
            &paths.state,
        )?
        .releases;
        if releases.iter().any(|release| {
            release
                .scope
                .iter()
                .any(|id| !registry.targets.contains_key(id))
        }) {
            return Err(invalid(TargetError::ReferenceUnknown));
        }
        Ok(Self { states, releases })
    }

    /// Every target's journal, by target id (read-only; the `widening`
    /// baseline of sync compares a pair with every other target).
    pub(crate) fn targets(&self) -> impl Iterator<Item = (&str, &State)> {
        self.states.iter().map(|(id, state)| (id.as_str(), state))
    }

    pub(crate) fn recorded_sources(&self, server: &str) -> BTreeSet<String> {
        self.states
            .values()
            .flat_map(|state| &state.records)
            .filter(|(key, _)| key.name == server)
            .filter_map(|(_, record)| record.meta.source.clone())
            .collect()
    }

    /// Only selected ownership is visible to settlement and relocation.
    pub fn view(&self, id: Option<&str>) -> State {
        let mut state = State {
            releases: self.releases.clone(),
            ..State::default()
        };
        for (target, records) in &self.states {
            if id.map_or_else(
                || {
                    Harness::ALL
                        .into_iter()
                        .any(|harness| target == default_id(harness))
                },
                |id| id == target,
            ) {
                state.records.extend(records.records.clone());
                state.rules.extend(records.rules.clone());
            }
        }
        state
    }

    /// Replace only the scoped target's journal records. Without a target,
    /// entry records go to their harness's compatibility target and rule
    /// records (Claude Code only) to `default-claude`.
    pub fn update(&mut self, id: Option<&str>, state: &State) {
        self.releases = state.releases.clone();
        let selected: Vec<String> = id.map_or_else(
            || {
                Harness::ALL
                    .into_iter()
                    .map(|h| default_id(h).to_owned())
                    .collect()
            },
            |id| vec![id.to_owned()],
        );
        for target in &selected {
            self.states.remove(target);
        }
        if let Some(id) = id {
            self.states.insert(id.to_owned(), state.clone());
        } else {
            for (key, record) in &state.records {
                self.states
                    .entry(default_id(key.harness).to_owned())
                    .or_default()
                    .records
                    .insert(key.clone(), record.clone());
            }
            if !state.rules.is_empty() {
                self.states
                    .entry(default_id(Harness::Claude).to_owned())
                    .or_default()
                    .rules
                    .extend(state.rules.clone());
            }
        }
    }

    /// Canonical schema 2 records carry target, harness, scope and name.
    pub fn render(&self) -> String {
        let mut doc = DocumentMut::new();
        doc["schema_version"] = value(2);
        if !self.releases.is_empty() {
            doc["pending_releases"] = value(
                serde_json::to_string(&self.releases).expect("release metadata is serializable"),
            );
        }
        let mut all = Vec::new();
        for (id, state) in &self.states {
            for mut record in state.record_tables() {
                record["target"] = value(id);
                all.push(record);
            }
        }
        array_tables(&mut doc, "records", all);
        doc.to_string()
    }
}

/// Validate the v2 pair before any mutation. No legacy conversion is supported.
pub fn validate(paths: &StorePaths) -> Result<()> {
    let registry = Registry::load(paths)?;
    TargetState::load(paths, &registry)?;
    Ok(())
}

/// Resolve missing paths through their nearest existing ancestor; symlink and
/// hard-link aliases are compared separately. No directories are created.
pub(crate) fn identity(path: &Path) -> Result<PathBuf> {
    let mut missing = Vec::new();
    let mut ancestor = path;
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                missing.push(
                    ancestor
                        .file_name()
                        .ok_or_else(|| invalid(TargetError::PathUnresolved))?
                        .to_owned(),
                );
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| invalid(TargetError::PathUnresolved))?;
            }
            Err(_) => return Err(invalid(TargetError::PathUnresolved)),
        }
    }
    let mut result =
        fs::canonicalize(ancestor).map_err(|_| invalid(TargetError::PathUnresolved))?;
    for component in missing.into_iter().rev() {
        result.push(component);
    }
    Ok(result)
}

fn same_file(a: &Path, b: &Path) -> Result<bool> {
    if identity(a)? == identity(b)? {
        return Ok(true);
    }
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (fs::metadata(a), fs::metadata(b)) {
            return Ok(a.dev() == b.dev() && a.ino() == b.ino());
        }
    }
    Ok(false)
}

/// Refuse conflicting current and still-reserved old destinations across the
/// whole registry, including unselected targets and pending records.
pub fn preflight(paths: &StorePaths, env: &Environment) -> Result<()> {
    let registry = Registry::load(paths)?;
    let state = TargetState::load(paths, &registry)?;
    check_destinations(
        paths,
        &registry,
        &state,
        env,
        paths.target.as_ref().map(|t| t.id.as_str()),
    )
}

/// Validate a prospective registration or path change before saving it.
pub fn preflight_registry(
    paths: &StorePaths,
    registry: &Registry,
    state: &TargetState,
    env: &Environment,
) -> Result<()> {
    check_destinations(paths, registry, state, env, None)
}

/// A recorded user settings path after the one-hop symlink rule of the
/// permissions writer: a symlink resolves to its target (a relative target
/// against the link's directory), anything else, also a missing file, to
/// itself. A dangling target stays a destination, so it is still reserved.
fn settings_destination(file: &Path) -> Result<PathBuf> {
    match fs::symlink_metadata(file) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            let target = fs::read_link(file).map_err(|_| invalid(TargetError::PathUnresolved))?;
            Ok(match file.parent() {
                Some(parent) if target.is_relative() => parent.join(target),
                _ => target,
            })
        }
        Ok(_) => Ok(file.to_path_buf()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(file.to_path_buf()),
        Err(_) => Err(invalid(TargetError::PathUnresolved)),
    }
}

/// The user settings file of a Claude Code environment after the writer's
/// one-hop symlink rule; `None` when its location is unknown (the writer
/// refuses it).
fn claude_settings(env: &Environment) -> Result<Option<PathBuf>> {
    match crate::mcp::adapter::claude::SettingsLocation::resolve(env) {
        Ok(location) => settings_destination(location.file()).map(Some),
        Err(_) => Ok(None),
    }
}

/// Refuses the user settings file of the Claude Code target that `paths`
/// scopes (the default one without a target) as the destination of
/// permission-rule records, before sync writes anything. Sync calls it only when the target receives or holds rule
/// records, so setups that have not opted in are not affected. The file, as
/// the writer resolves it (one hop), must not lie in the store or be one of
/// its files (`target-store-overlap`), and in a target-aware store no other
/// Claude Code target may resolve to the same file, nor may another target
/// hold rule records for it (`target-destination-collision`).
pub(crate) fn check_settings_destination(paths: &StorePaths, env: &Environment) -> Result<()> {
    let Some(file) = claude_settings(env)? else {
        return Ok(());
    };
    check_store_destination(paths, &file)?;
    let current = paths
        .target
        .as_ref()
        .map_or(default_id(Harness::Claude), |target| target.id.as_str());
    let ambient = paths.target_environment.as_ref().unwrap_or(env);
    let registry = Registry::load(paths)?;
    let state = TargetState::load(paths, &registry)?;
    let mut others = Vec::new();
    for target in registry.targets.values() {
        if target.id != current && target.harness == Harness::Claude {
            others.extend(claude_settings(&target.environment(ambient))?);
        }
    }
    for (id, state) in state.targets() {
        if id != current {
            for settings in state.rule_settings() {
                others.push(settings_destination(settings)?);
            }
        }
    }
    for other in &others {
        if same_file(&file, other)? {
            return Err(invalid(TargetError::DestinationCollision));
        }
    }
    Ok(())
}

/// Protect the MCP store and its owning Dalo store, including aliases of
/// managed files and directories that resolve outside the lexical store.
fn check_store_destination(paths: &StorePaths, file: &Path) -> Result<()> {
    let mut roots = vec![paths.root.clone()];
    if let Some(parent) = paths.parent_dalo_root() {
        roots.push(parent.to_path_buf());
    }
    let destination = identity(file)?;
    for root in roots {
        if destination.starts_with(identity(&root)?) {
            return Err(invalid(TargetError::StoreOverlap));
        }
        // Immediate managed entries cover hard-linked control files as well
        // as managed directory roots redirected through a symlink.
        for entry in fs::read_dir(&root).map_err(|_| invalid(TargetError::PathUnresolved))? {
            let entry = entry.map_err(|_| invalid(TargetError::PathUnresolved))?;
            let path = entry.path();
            if same_file(file, &path)?
                || (path.is_dir() && destination.starts_with(identity(&path)?))
            {
                return Err(invalid(TargetError::StoreOverlap));
            }
        }
    }
    Ok(())
}

fn check_destinations(
    paths: &StorePaths,
    registry: &Registry,
    state: &TargetState,
    env: &Environment,
    selected: Option<&str>,
) -> Result<()> {
    let mut destinations = Vec::new();
    for target in registry.targets.values() {
        destinations.push((target.id.clone(), target.file(env)?));
    }
    for (id, state) in &state.states {
        for record in state.records.values() {
            destinations.push((id.clone(), record.file.clone()));
        }
        // A settings file that holds owned rules stays this target's
        // destination, checked as the file the writer would write. Targets
        // without rule records add none.
        for settings in state.rule_settings() {
            destinations.push((id.clone(), settings_destination(settings)?));
        }
    }
    for (id, file) in &destinations {
        if selected.is_none_or(|selected| selected == id) {
            check_store_destination(paths, file)?;
        }
    }
    for (index, (id, path)) in destinations.iter().enumerate() {
        for (other, file) in &destinations[..index] {
            if selected.is_some_and(|selected| selected != id && selected != other) {
                continue;
            }
            if id != other && same_file(path, file)? {
                return Err(invalid(TargetError::DestinationCollision));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
