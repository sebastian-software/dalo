//! The embedded skill bundle: every file of `skills/dalo-mcp/`, compiled into
//! the binary through an explicit `include_str!` list and stamped with the
//! crate version.
//!
//! The skill's directory name is the one literal of `skill_name!`, so a
//! rename of the product (WP7b) is a single change here plus the directory
//! itself. To add a file to the skill, create it under `skills/dalo-mcp/` and
//! add its path (relative to that directory, with `/` separators) to
//! [`FILES`]; a unit test fails when the list and the directory differ.

use sha2::{Digest, Sha256};

use crate::mcp::canonical::hex;

/// The skill's name: the directory under `skills/` in the repository, the
/// folder name in every target, and the `name` of its frontmatter.
macro_rules! skill_name {
    () => {
        "dalo-mcp"
    };
}

/// One embedded file list entry: the path below the skill directory and
/// its contents, read at compile time.
macro_rules! bundle_files {
    ($($path:literal),* $(,)?) => {
        &[$(
            BundleFile {
                path: $path,
                contents: include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/skills/",
                    skill_name!(),
                    "/",
                    $path
                )),
            },
        )*]
    };
}

/// The skill's name (see `skill_name!`).
pub const SKILL_NAME: &str = skill_name!();

/// The repository directory of the skill, relative to the crate root.
#[cfg(test)]
pub const SKILL_DIR: &str = concat!("skills/", skill_name!());

/// The version the bundle is stamped with: the crate version.
pub const BUNDLE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// One file of the bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundleFile {
    /// The path below the skill directory, with `/` separators.
    pub path: &'static str,
    /// The file contents.
    pub contents: &'static str,
}

impl BundleFile {
    /// The SHA-256 of the contents, as 64 lowercase hex characters.
    #[must_use]
    pub fn hash(&self) -> String {
        file_hash(self.contents.as_bytes())
    }
}

/// Every file of the skill, in the order they are written.
pub const FILES: &[BundleFile] = bundle_files![
    "SKILL.md",
    "agents/openai.yaml",
    "references/setup.md",
    "references/adoption.md",
    "references/sources-and-approval.md",
    "references/auth-and-logins.md",
    "references/conflicts-and-drift.md",
    "references/uninstall.md",
    "references/troubleshooting.md",
];

/// The SHA-256 of file bytes, as 64 lowercase hex characters.
#[must_use]
pub fn file_hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;

    /// Every file under `dir`, relative to `root`, with `/` separators.
    fn walk(root: &Path, dir: &Path, found: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                let relative = path.strip_prefix(root).unwrap();
                let parts: Vec<String> = relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect();
                found.insert(parts.join("/"));
            }
        }
    }

    #[test]
    fn the_embedded_list_equals_the_skill_directory() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(SKILL_DIR);
        let mut on_disk = BTreeSet::new();
        walk(&root, &root, &mut on_disk);
        let embedded: BTreeSet<String> = FILES.iter().map(|file| file.path.to_owned()).collect();
        assert_eq!(embedded, on_disk);
        assert_eq!(embedded.len(), FILES.len(), "a path is listed twice");
    }

    #[test]
    fn the_bundle_is_a_skill_named_like_its_directory() {
        assert_eq!(FILES[0].path, "SKILL.md");
        let frontmatter = FILES[0]
            .contents
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .expect("SKILL.md starts with a frontmatter block")
            .0;
        assert!(
            frontmatter
                .lines()
                .any(|line| line == concat!("name: ", skill_name!()))
        );
        assert!(
            frontmatter
                .lines()
                .any(|line| line.starts_with("description:"))
        );
        assert_eq!(SKILL_DIR, "skills/dalo-mcp");
        assert_eq!(BUNDLE_VERSION, env!("CARGO_PKG_VERSION"));
        assert_eq!(FILES[0].hash().len(), 64);
    }
}
