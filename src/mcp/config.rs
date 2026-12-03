//! The `config.toml` model: user sources and selections.
//!
//! `config.toml` is validated strictly on load. Any deviation (unknown keys,
//! wrong types, duplicates, invalid names) makes the file *corrupt*, which is
//! an unsafe state (exit 3); dalo mcp never rewrites a corrupt file. The built-in
//! `local` source is implicit and never persisted here. This module does no
//! I/O; [`crate::mcp::store`] reads and writes the file.
//!
//! A source is a `directory` (an absolute canonical `path`) or a `git`
//! source (`url`, `ref`, `trusted`, no `path`): its location is derived as
//! `<store>/sources/<id>` and its pinned commit lives in `lock.toml`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Serialize;
use toml_edit::{ArrayOfTables, DocumentMut, Table, value};

use crate::mcp::definition::is_valid_name;
use crate::mcp::rule::Rule;
use crate::mcp::source::inherited::Registration;
use crate::mcp::spanned::{self, Entry, Node, NodeKind, find};

/// The only supported `schema_version` of persisted files.
pub const SCHEMA_VERSION: i64 = 2;

/// Id of the built-in local source.
pub const LOCAL_SOURCE_ID: &str = "local";

/// The parsed `config.toml` and any ephemeral sources projected into it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// User sources; the built-in `local` source is not part of this list.
    pub sources: Vec<SourceEntry>,
    /// Selected servers, sorted by name.
    pub selections: Vec<Selection>,
}

/// The kind of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    /// A local directory, read as it is; no approval.
    Directory,
    /// A Git-backed source, including read-only Dalo team checkouts.
    Git,
}

impl SourceKind {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Directory => "directory",
            SourceKind::Git => "git",
        }
    }
}

/// Where a user source comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceOrigin {
    /// A local directory.
    Directory {
        /// Absolute canonical path of the source root.
        path: PathBuf,
    },
    /// A Git remote.
    Git(GitOrigin),
    /// A read-only team checkout projected from the parent Dalo store.
    Inherited(Registration),
}

/// The `config.toml` fields of a Git source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOrigin {
    /// The remote URL, validated by [`crate::mcp::git::validate_url`] on input and by
    /// [`crate::mcp::git::validate_url_syntax`] when `config.toml` is parsed.
    pub url: String,
    /// The branch or tag that is followed.
    pub reference: String,
    /// Whether the source is trusted (allows `approve --all-from`).
    pub trusted: bool,
}

/// A registered user source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEntry {
    /// The source id; follows the neutral name rule.
    pub id: String,
    /// Priority, at least 1 and unique. Higher wins.
    pub priority: u32,
    /// The source origin.
    pub origin: SourceOrigin,
}

impl SourceEntry {
    /// The source kind.
    pub fn kind(&self) -> SourceKind {
        match self.origin {
            SourceOrigin::Directory { .. } => SourceKind::Directory,
            SourceOrigin::Git(_) | SourceOrigin::Inherited(_) => SourceKind::Git,
        }
    }

    /// The root of a native directory source.
    pub fn path(&self) -> Option<&Path> {
        match &self.origin {
            SourceOrigin::Directory { path } => Some(path),
            SourceOrigin::Git(_) | SourceOrigin::Inherited(_) => None,
        }
    }

    /// The fields of a native Git source.
    pub fn git(&self) -> Option<&GitOrigin> {
        match &self.origin {
            SourceOrigin::Git(git) => Some(git),
            SourceOrigin::Directory { .. } | SourceOrigin::Inherited(_) => None,
        }
    }

    /// The remote identity used to bind approvals for a Git-backed source.
    pub fn approval_url(&self) -> Option<&str> {
        match &self.origin {
            SourceOrigin::Git(git) => Some(&git.url),
            SourceOrigin::Inherited(registration) => Some(&registration.url),
            SourceOrigin::Directory { .. } => None,
        }
    }

    pub(crate) fn inherited(&self) -> Option<&Registration> {
        match &self.origin {
            SourceOrigin::Inherited(registration) => Some(registration),
            SourceOrigin::Directory { .. } | SourceOrigin::Git(_) => None,
        }
    }
}

/// A harness dalo mcp can target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Harness {
    /// Claude Code.
    Claude,
    /// Codex.
    Codex,
}

impl Harness {
    /// Every known harness, in a stable order.
    pub const ALL: [Harness; 2] = [Harness::Claude, Harness::Codex];

    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
        }
    }
}

/// The harnesses of a selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HarnessSet {
    /// Every harness, represented in reports as `["all"]`.
    All,
    /// An explicit, non-empty set.
    Only(BTreeSet<Harness>),
}

impl HarnessSet {
    /// Whether the set covers `harness`.
    pub fn contains(&self, harness: Harness) -> bool {
        match self {
            HarnessSet::All => true,
            HarnessSet::Only(set) => set.contains(&harness),
        }
    }

    /// The stable list form: `["all"]` or the sorted harness names.
    pub fn names(&self) -> Vec<&'static str> {
        match self {
            HarnessSet::All => vec!["all"],
            HarnessSet::Only(set) => set.iter().map(|harness| harness.as_str()).collect(),
        }
    }
}

impl Serialize for HarnessSet {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.names().serialize(serializer)
    }
}

/// A selected server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// Native winner remembered at selection time. Used only when inherited
    /// offers appear, so native-only priority resolution remains dynamic.
    pub native_source: Option<String>,
    /// Explicit source affiliation; never falls back when unavailable.
    pub source: Option<String>,
    /// The server name.
    pub server: String,
    /// Target harnesses. The scope is always `user`.
    pub harnesses: HarnessSet,
}

/// Parses the `sources` array of `config.toml`; a failure names the broken
/// rule only, never the rejected value.
pub(super) fn parse_sources(text: &str, table: &Table) -> Result<Vec<SourceEntry>, Rule> {
    match table
        .get("sources")
        .and_then(|item| spanned::item_node(text, item))
    {
        Some(node) => sources(&node),
        None => Ok(Vec::new()),
    }
}

impl Config {
    pub(crate) fn native_sources(&self) -> impl Iterator<Item = &SourceEntry> {
        self.sources
            .iter()
            .filter(|source| source.inherited().is_none())
    }

    pub(crate) fn source_document(&self) -> DocumentMut {
        let mut document = DocumentMut::new();
        document["schema_version"] = value(SCHEMA_VERSION);
        let mut sources: Vec<_> = self.native_sources().collect();
        sources.sort_by(|a, b| a.id.cmp(&b.id));
        let mut array = ArrayOfTables::new();
        for source in sources {
            let mut table = Table::new();
            table["id"] = value(source.id.as_str());
            table["kind"] = value(source.kind().as_str());
            match &source.origin {
                SourceOrigin::Directory { path } => {
                    table["path"] = value(path.to_string_lossy().as_ref());
                    table["priority"] = value(i64::from(source.priority));
                }
                SourceOrigin::Git(git) => {
                    table["url"] = value(git.url.as_str());
                    table["ref"] = value(git.reference.as_str());
                    table["priority"] = value(i64::from(source.priority));
                    table["trusted"] = value(git.trusted);
                }
                SourceOrigin::Inherited(_) => continue,
            }
            array.push(table);
        }
        if !array.is_empty() {
            document["sources"] = toml_edit::Item::ArrayOfTables(array);
        }
        document
    }

    /// Looks a user source up by id.
    pub fn source(&self, id: &str) -> Option<&SourceEntry> {
        self.sources.iter().find(|source| source.id == id)
    }

    /// Looks a selection up by server name.
    pub fn selection(&self, server: &str) -> Option<&Selection> {
        self.selections
            .iter()
            .find(|selection| selection.server == server)
    }

    /// Inserts or replaces a selection, keeping the list sorted. Returns
    /// whether an existing selection was replaced.
    pub fn select(&mut self, selection: Selection) -> bool {
        let replaced = self.unselect(&selection.server);
        self.selections.push(selection);
        self.selections.sort_by(|a, b| a.server.cmp(&b.server));
        replaced
    }

    /// Removes a selection. Returns whether it existed.
    pub fn unselect(&mut self, server: &str) -> bool {
        let before = self.selections.len();
        self.selections
            .retain(|selection| selection.server != server);
        self.selections.len() != before
    }
}

type Parse<T> = Result<T, Rule>;

fn check_keys(entries: &[Entry], allowed: &[&str]) -> Parse<()> {
    if entries
        .iter()
        .all(|entry| allowed.contains(&entry.key.as_str()))
    {
        Ok(())
    } else {
        Err(Rule::UnknownKey)
    }
}

fn required<'e>(entries: &'e [Entry], key: &str) -> Parse<&'e Node> {
    find(entries, key)
        .map(|entry| &entry.value)
        .ok_or(Rule::MissingField)
}

fn string<'e>(entries: &'e [Entry], key: &str) -> Parse<&'e str> {
    match &required(entries, key)?.kind {
        NodeKind::String(text) => Ok(text),
        _ => Err(Rule::WrongType),
    }
}

/// Fails with `rule` unless `valid`.
fn check(valid: bool, rule: Rule) -> Parse<()> {
    if valid { Ok(()) } else { Err(rule) }
}

fn sources(node: &Node) -> Parse<Vec<SourceEntry>> {
    let NodeKind::Array(items) = &node.kind else {
        return Err(Rule::WrongType);
    };
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut priorities = BTreeSet::new();
    let mut sources = Vec::new();
    for item in items {
        let NodeKind::Table(entries) = &item.kind else {
            return Err(Rule::WrongType);
        };
        let git = find(entries, "kind").is_some_and(
            |kind| matches!(&kind.value.kind, NodeKind::String(text) if text == "git"),
        );
        check_keys(
            entries,
            if git {
                &["id", "kind", "url", "ref", "priority", "trusted"]
            } else {
                &["id", "kind", "path", "priority"]
            },
        )?;

        let id = string(entries, "id")?;
        check(is_valid_name(id) && id != LOCAL_SOURCE_ID, Rule::NameRule)?;
        check(ids.insert(id.to_owned()), Rule::DuplicateEntry)?;

        let kind = string(entries, "kind")?;
        check(kind == "directory" || kind == "git", Rule::InvalidValue)?;

        let origin = if git {
            SourceOrigin::Git(git_origin(entries)?)
        } else {
            let path = string(entries, "path")?;
            check(Path::new(path).is_absolute(), Rule::InvalidValue)?;
            check(paths.insert(path.to_owned()), Rule::DuplicateEntry)?;
            SourceOrigin::Directory {
                path: PathBuf::from(path),
            }
        };

        let NodeKind::Integer(priority) = required(entries, "priority")?.kind else {
            return Err(Rule::WrongType);
        };
        let priority = u32::try_from(priority)
            .ok()
            .filter(|priority| *priority >= 1)
            .ok_or(Rule::InvalidValue)?;
        check(priorities.insert(priority), Rule::DuplicateEntry)?;

        sources.push(SourceEntry {
            id: id.to_owned(),
            priority,
            origin,
        });
    }
    Ok(sources)
}

/// The `url`, `ref` and `trusted` fields of a Git source.
fn git_origin(entries: &[Entry]) -> Parse<GitOrigin> {
    let url = string(entries, "url")?;
    check(
        crate::mcp::git::validate_url_syntax(url).is_ok(),
        Rule::InvalidValue,
    )?;
    let reference = string(entries, "ref")?;
    check(
        crate::mcp::git::validate_ref_syntax(reference).is_ok(),
        Rule::InvalidValue,
    )?;
    let trusted = match find(entries, "trusted").map(|entry| &entry.value.kind) {
        None => false,
        Some(NodeKind::Boolean(trusted)) => *trusted,
        Some(_) => return Err(Rule::WrongType),
    };
    Ok(GitOrigin {
        url: url.to_owned(),
        reference: reference.to_owned(),
        trusted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::target::Registry;

    fn corrupt_rule(text: &str) -> Rule {
        let doc = toml_edit::Document::parse(text).unwrap();
        parse_sources(text, doc.as_table()).unwrap_err()
    }

    fn round_trip(config: &Config) -> (String, Config) {
        let mut registry = Registry::parse("schema_version = 2\n").unwrap();
        registry.update(None, config).unwrap();
        let text = registry.render();
        let parsed = Registry::parse(&text).unwrap().view(None).unwrap();
        (text, parsed)
    }

    #[test]
    fn full_config_round_trips_sorted() {
        let mut config = Config {
            sources: vec![
                SourceEntry {
                    id: "team".to_owned(),
                    priority: 10,
                    origin: SourceOrigin::Directory {
                        path: PathBuf::from("/srv/team \"defs\""),
                    },
                },
                SourceEntry {
                    id: "alpha".to_owned(),
                    priority: 5,
                    origin: SourceOrigin::Directory {
                        path: PathBuf::from("/srv/alpha"),
                    },
                },
            ],
            selections: Vec::new(),
        };
        assert!(!config.select(Selection {
            native_source: None,
            source: None,
            server: "zeta".to_owned(),
            harnesses: HarnessSet::All,
        }));
        assert!(!config.select(Selection {
            native_source: None,
            source: None,
            server: "github".to_owned(),
            harnesses: HarnessSet::Only([Harness::Codex].into()),
        }));
        let (text, parsed) = round_trip(&config);
        assert_eq!(parsed.selections, config.selections);
        assert_eq!(parsed.sources[0].id, "alpha");
        assert_eq!(
            parsed.sources[1].path(),
            Some(Path::new("/srv/team \"defs\""))
        );
        assert!(text.contains("targets = [\"default-codex\"]"));
        assert_eq!(parsed.source("team").unwrap().priority, 10);
        assert!(parsed.source("nope").is_none());
        assert_eq!(parsed.selection("zeta").unwrap().harnesses, HarnessSet::All);
        let mut parsed = parsed;
        assert!(parsed.select(Selection {
            native_source: None,
            source: None,
            server: "zeta".to_owned(),
            harnesses: HarnessSet::Only([Harness::Claude].into()),
        }));
        assert!(parsed.unselect("zeta"));
        assert!(!parsed.unselect("zeta"));
    }

    #[test]
    fn corrupt_sources() {
        let v = "schema_version = 2\n";
        let source = |body: &str| format!("{v}[[sources]]\n{body}\n");
        let ok = "id = \"team\"\nkind = \"directory\"\npath = \"/srv/team\"\npriority = 1";
        assert!(Registry::parse(&source(ok)).is_ok());
        let cases = [
            (format!("{v}sources = 1\n"), Rule::WrongType),
            (format!("{v}sources = [1]\n"), Rule::WrongType),
            (source(&format!("{ok}\nextra = 1")), Rule::UnknownKey),
            (source("kind = \"directory\""), Rule::MissingField),
            (source(&ok.replace("\"team\"", "1")), Rule::WrongType),
            (source(&ok.replace("\"team\"", "\"Team\"")), Rule::NameRule),
            (source(&ok.replace("\"team\"", "\"local\"")), Rule::NameRule),
            (source(&ok.replace("directory", "svn")), Rule::InvalidValue),
            (source(&ok.replace("directory", "git")), Rule::UnknownKey),
            (
                source(&ok.replace("/srv/team", "srv/team")),
                Rule::InvalidValue,
            ),
            (
                source(&ok.replace("priority = 1", "priority = 0")),
                Rule::InvalidValue,
            ),
            (
                source(&ok.replace("priority = 1", "priority = -3")),
                Rule::InvalidValue,
            ),
            (
                source(&ok.replace("priority = 1", "priority = \"1\"")),
                Rule::WrongType,
            ),
            (
                format!("{}[[sources]]\n{ok}\n", source(ok)),
                Rule::DuplicateEntry,
            ),
            (
                format!(
                    "{}[[sources]]\n{}\n",
                    source(ok),
                    ok.replace("\"team\"", "\"other\"")
                ),
                Rule::DuplicateEntry,
            ),
            (
                format!(
                    "{}[[sources]]\n{}\n",
                    source(ok),
                    ok.replace("\"team\"", "\"other\"")
                        .replace("/srv/team", "/srv/other")
                ),
                Rule::DuplicateEntry,
            ),
        ];
        for (text, rule) in cases {
            assert!(Registry::parse(&text).is_err(), "{text}");
            assert_eq!(corrupt_rule(&text), rule, "{text}");
        }
    }

    #[test]
    fn names_and_serialization() {
        assert_eq!(HarnessSet::All.names(), ["all"]);
        assert_eq!(
            serde_json::to_string(&HarnessSet::Only([Harness::Codex].into())).unwrap(),
            "[\"codex\"]"
        );
        assert_eq!(SourceKind::Directory.as_str(), "directory");
        assert_eq!(SourceKind::Git.as_str(), "git");
        assert_eq!(
            serde_json::to_string(&SourceKind::Directory).unwrap(),
            "\"directory\""
        );
    }

    #[test]
    fn git_sources_round_trip_and_are_strict() {
        let config = Config {
            sources: vec![SourceEntry {
                id: "personal".to_owned(),
                priority: 20,
                origin: SourceOrigin::Git(GitOrigin {
                    url: "git@github.com:me/mcp.git".to_owned(),
                    reference: "main".to_owned(),
                    trusted: true,
                }),
            }],
            selections: Vec::new(),
        };
        let (text, parsed) = round_trip(&config);
        assert_eq!(
            text,
            "schema_version = 2\n\n[[sources]]\nid = \"personal\"\nkind = \"git\"\n\
             url = \"git@github.com:me/mcp.git\"\nref = \"main\"\npriority = 20\ntrusted = true\n"
        );
        assert_eq!(parsed, config);
        let source = &parsed.sources[0];
        assert_eq!(source.kind(), SourceKind::Git);
        assert_eq!(source.path(), None);
        assert!(source.git().unwrap().trusted);

        let v = "schema_version = 2\n[[sources]]\n";
        let ok = "id = \"p\"\nkind = \"git\"\nurl = \"https://h/me/d.git\"\nref = \"main\"\npriority = 2";
        let untrusted = Registry::parse(&format!("{v}{ok}\n")).unwrap().config;
        assert!(!untrusted.sources[0].git().unwrap().trusted);
        assert_eq!(untrusted.sources[0].git().unwrap().reference, "main");
        let directory = Registry::parse(
            "schema_version = 2\n[[sources]]\nid = \"d\"\nkind = \"directory\"\npath = \"/d\"\npriority = 1\n",
        )
        .unwrap()
        .config;
        assert!(directory.sources[0].git().is_none());
        assert_eq!(directory.sources[0].kind(), SourceKind::Directory);
        let cases = [
            (format!("{v}{ok}\npath = \"/x\"\n"), Rule::UnknownKey),
            (format!("{v}{ok}\ntrusted = 1\n"), Rule::WrongType),
            (
                format!(
                    "{v}{}\n",
                    ok.replace("https://h/me/d.git", "https://u:p@h/d")
                ),
                Rule::InvalidValue,
            ),
            (
                format!("{v}{}\n", ok.replace("\"main\"", "\"-x\"")),
                Rule::InvalidValue,
            ),
            (
                format!("{v}{}\n", ok.replace("ref = \"main\"\n", "")),
                Rule::MissingField,
            ),
            (
                format!("{v}{}\n", ok.replace("url = \"https://h/me/d.git\"\n", "")),
                Rule::MissingField,
            ),
        ];
        for (text, rule) in cases {
            assert!(Registry::parse(&text).is_err(), "{text}");
            assert_eq!(corrupt_rule(&text), rule, "{text}");
        }
    }
}
