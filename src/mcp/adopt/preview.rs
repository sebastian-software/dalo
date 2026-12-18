use std::collections::BTreeMap;

use super::{Adoption, Context, Retry, candidate, plan_error};
use crate::mcp::adapter::ScopeRead;
use crate::mcp::config::{Config, Harness};
use crate::mcp::credential::secret_value_heuristic;
use crate::mcp::error::Error;
use crate::mcp::state::State;

pub(super) fn plan(
    context: &Context<'_>,
    reads: &BTreeMap<Harness, Vec<ScopeRead>>,
    config: &Config,
    state: &State,
) -> (Adoption, Option<Error>) {
    let options = context.options;
    let mut adoption = Adoption {
        store: context.paths.root.clone(),
        repository: context.repository.clone(),
        apply: options.apply && !options.dry_run,
        display_hashes: context.key.is_some(),
        servers: Vec::new(),
        refusals: Vec::new(),
        notices: Vec::new(),
        written: None,
        sync: None,
        retry: None,
    };
    if context.key.is_none() {
        adoption.notices.push(format!(
            "the store has no .hash-key, so no display hashes are shown; run {} to create it",
            options.recovery.untargeted().hint("init")
        ));
    }
    if options.local_policy
        && !options
            .entries
            .iter()
            .any(|entry| entry.place.harness == Harness::Codex)
    {
        adoption.refusals.push(super::Refusal::new(
            None,
            "--local-policy",
            "local_policy_requires_codex",
        ));
    }
    let mut groups: BTreeMap<&str, Vec<&super::EntryRef>> = BTreeMap::new();
    for entry in &options.entries {
        groups.entry(entry.name.as_str()).or_default().push(entry);
    }
    let mut cli_missing = None;
    for (name, entries) in groups {
        let server = candidate::plan_server(context, reads, config, state, name, &entries);
        cli_missing = cli_missing.or_else(|| server.cli_missing.clone());
        adoption.servers.push(server);
    }
    adoption
        .refusals
        .extend(candidate::unmatched_flags(options, &adoption.servers));
    (adoption, cli_missing)
}

pub(super) fn retry(
    context: &Context<'_>,
    reads: &BTreeMap<Harness, Vec<ScopeRead>>,
    config: &Config,
    state: &State,
    adoption: &Adoption,
) -> Option<Retry> {
    if !adoption.refusals.is_empty() {
        return None;
    }
    let mut options = context.options.clone();
    options.entries.retain(|entry| {
        adoption.servers.iter().any(|server| {
            server.name == entry.name
                && server.refusals.iter().all(|refusal| {
                    refusal
                        .entry
                        .as_ref()
                        .is_some_and(|label| label != &entry.to_string())
                })
        })
    });
    if options.entries.is_empty() || options.entries.len() >= context.options.entries.len() {
        return None;
    }
    options.apply = false;
    options.dry_run = false;
    options.expect.clear();
    let reduced = Context {
        options: &options,
        ..context.clone()
    };
    let (validation, cli_missing) = plan(&reduced, reads, config, state);
    if plan_error(&validation, None, cli_missing).is_some()
        || validation.refusal_count() != 0
        || validation.servers.iter().any(|server| {
            server.definition.is_none()
                || server.view.is_none()
                || server.origins.len() != server.harnesses.len()
                || server.origins.iter().any(|origin| {
                    origin.imported.is_none() || origin.write.is_none() || origin.after.is_none()
                })
        })
    {
        return None;
    }
    let entries: Vec<String> = options.entries.iter().map(ToString::to_string).collect();
    if options
        .keep_literal
        .iter()
        .chain(options.entries.iter().map(|entry| &entry.name))
        .chain(options.client_secret_env.iter())
        .chain(
            options
                .vars
                .iter()
                .flat_map(|choice| [&choice.field, &choice.var]),
        )
        .any(|name| crate::mcp::redact::safe_key(name).as_ref() != name)
    {
        return None;
    }
    let store = context.paths.root.parent()?.to_str()?;
    if secret_value_heuristic(store).is_some() {
        return None;
    }
    let mut argv = vec![
        "dalo".to_owned(),
        "--store".to_owned(),
        store.to_owned(),
        "mcp".to_owned(),
        "adopt".to_owned(),
    ];
    argv.extend(entries.iter().cloned());
    for name in &options.keep_literal {
        argv.extend(["--keep-literal".to_owned(), name.clone()]);
    }
    for choice in &options.vars {
        argv.extend([
            "--var".to_owned(),
            format!("{}={}", choice.field, choice.var),
        ]);
    }
    if let Some(from) = options.from {
        argv.extend(["--from".to_owned(), from.to_string()]);
    }
    if let Some(name) = &options.client_secret_env {
        argv.extend(["--client-secret-env".to_owned(), name.clone()]);
    }
    for (enabled, flag) in [
        (options.local_policy, "--local-policy"),
        (options.to_user_scope, "--to-user-scope"),
        (options.prefer_oauth, "--prefer-oauth"),
        (options.oauth_supported, "--oauth-supported"),
        (options.accept_relogin, "--accept-relogin"),
        (options.allow_env_mismatch, "--allow-env-mismatch"),
        (options.allow_missing_env, "--allow-missing-env"),
        (options.allow_insecure_http, "--allow-insecure-http"),
    ] {
        if enabled {
            argv.push(flag.to_owned());
        }
    }
    if argv.iter().any(|arg| arg.chars().any(char::is_control)) {
        return None;
    }
    Some(Retry { entries, argv })
}

pub(super) fn shell_command(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if !arg.is_empty()
                && arg
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-./:".contains(&byte))
            {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
