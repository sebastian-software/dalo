//! The `execution_env` deny-list: environment variables whose literal value
//! changes what runs (a preloaded library, interpreter options, a module
//! path, a package index or registry, the container daemon, Git's SSH
//! command). Env values stay redacted in every view, the approval view
//! included, so such a value would otherwise change the approved
//! command unseen. Names are compared case-insensitively.

/// Exact names.
const NAMES: &[&str] = &[
    "PATH",
    "BASH_ENV",
    "ENV",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "NODE_OPTIONS",
    "NODE_PATH",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "PYTHONHOME",
    "PYTHONUSERBASE",
    "PYTHONWARNINGS",
    "BROWSER",
    "PERL5OPT",
    "PERL5LIB",
    "PERLLIB",
    "LUA_INIT",
    "PHPRC",
    "PHP_INI_SCAN_DIR",
    "GOFLAGS",
    "DOTNET_STARTUP_HOOKS",
    "GCONV_PATH",
    "ZDOTDIR",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "PIP_FIND_LINKS",
    "PIP_CONFIG_FILE",
    "UV_FIND_LINKS",
    "UV_CONFIG_FILE",
    "UV_PYTHON",
    "PIPX_DEFAULT_PYTHON",
    "YARN_NPM_REGISTRY_SERVER",
    "YARN_REGISTRY",
    "COREPACK_NPM_REGISTRY",
    "BUN_CONFIG_REGISTRY",
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "CONTAINER_HOST",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_EXEC_PATH",
    "GIT_EXTERNAL_DIFF",
    "GIT_PROXY_COMMAND",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_TEMPLATE_DIR",
    "GIT_EDITOR",
    "GIT_PAGER",
    "GIT_SEQUENCE_EDITOR",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_FILE",
    "REQUESTS_CA_BUNDLE",
];

/// Name prefixes.
const PREFIXES: &[&str] = &["DYLD_", "NPM_CONFIG_", "GIT_CONFIG"];

/// Name suffixes that redirect API or service traffic.
const SUFFIXES: &[&str] = &["_BASE_URL", "_API_URL"];

/// Prefixes whose names count when they contain `INDEX` (`UV_INDEX_URL`,
/// `UV_EXTRA_INDEX_URL`, `PIP_INDEX_URL`, `PIP_EXTRA_INDEX_URL`, ...).
const INDEX_PREFIXES: &[&str] = &["UV_", "PIP_"];

/// Whether a literal value of the variable `name` changes what runs or where
/// traffic/credentials are sent.
pub(super) fn changes_execution(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    NAMES.contains(&name.as_str())
        || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
        || (INDEX_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) && name.contains("INDEX"))
}

/// The deny-list as documented: exact names, then `PREFIX*`, `*SUFFIX`, and
/// `PREFIX*INDEX*` entries.
#[cfg(test)]
pub(super) fn documented() -> Vec<String> {
    NAMES
        .iter()
        .map(|name| (*name).to_owned())
        .chain(PREFIXES.iter().map(|prefix| format!("{prefix}*")))
        .chain(SUFFIXES.iter().map(|suffix| format!("*{suffix}")))
        .chain(
            INDEX_PREFIXES
                .iter()
                .map(|prefix| format!("{prefix}*INDEX*")),
        )
        .collect()
}
