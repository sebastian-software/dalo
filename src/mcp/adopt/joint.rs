use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use super::{
    AdoptOptions, Adoption, Context, EntryRef, Expect, apply, candidate, plan_error, render,
};
use crate::mcp::adapter::repository_root;
use crate::mcp::approval;
use crate::mcp::error::{Error, Result, TargetError};
use crate::mcp::hashkey;
use crate::mcp::output::Report;
use crate::mcp::store::{Environment, StorePaths};
use crate::mcp::target::{Registry, Target};

pub(crate) struct TargetAdoption {
    pub target: Target,
    pub entries: Vec<EntryRef>,
    pub expect: Vec<Expect>,
}

fn empty(context: &Context<'_>) -> Adoption {
    Adoption {
        store: context.paths.root.clone(),
        repository: context.repository.clone(),
        apply: context.options.apply && !context.options.dry_run,
        display_hashes: context.key.is_some(),
        servers: Vec::new(),
        refusals: Vec::new(),
        notices: Vec::new(),
        written: None,
        sync: None,
        retry: None,
    }
}

fn aggregate(current: &mut Option<Error>, error: Option<Error>) {
    if let Some(error) = error
        && current.as_ref().is_none_or(|old| {
            crate::mcp::sync::rank(error.exit_code()) > crate::mcp::sync::rank(old.exit_code())
        })
    {
        *current = Some(error);
    }
}

pub(crate) fn adopt_targets(
    paths: &StorePaths,
    env: &Environment,
    options: &AdoptOptions<'_>,
    bindings: &[TargetAdoption],
    preferred_target: Option<&str>,
    warnings: &mut Vec<String>,
) -> Result<(Report, Option<Error>)> {
    paths.require_initialized()?;
    let applying = options.apply && !options.dry_run;
    let lock = applying.then(|| paths.acquire_lock()).transpose()?;
    let registry = Registry::load(paths)?;
    for binding in bindings {
        if registry.targets.get(&binding.target.id) != Some(&binding.target) {
            return Err(Error::Target(TargetError::AdoptionOriginMismatch));
        }
    }
    if applying {
        for binding in bindings
            .iter()
            .filter(|binding| !binding.entries.is_empty())
        {
            let mut scoped = paths.clone();
            scoped.target = Some(binding.target.clone());
            crate::mcp::sync::release::guard(
                &scoped,
                &binding.entries.iter().map(|e| e.name.clone()).collect(),
                &BTreeSet::new(),
            )?;
        }
    }
    let repository = repository_root(env.cwd.as_ref().ok_or(Error::CurrentDirUnavailable)?);
    let approvals = approval::load(paths)?;
    let stored_bindings = crate::mcp::binding::load(paths)?;
    let scoped_paths: Vec<_> = bindings
        .iter()
        .map(|binding| {
            let mut scoped = paths.clone();
            scoped.target = Some(binding.target.clone());
            scoped
        })
        .collect();
    let environments: Vec<_> = bindings
        .iter()
        .map(|binding| binding.target.environment(env))
        .collect();
    let scoped_options: Vec<_> = bindings
        .iter()
        .map(|binding| AdoptOptions {
            entries: binding.entries.clone(),
            expect: binding.expect.clone(),
            ..options.clone()
        })
        .collect();
    let contexts: Vec<_> = scoped_paths
        .iter()
        .zip(&environments)
        .zip(&scoped_options)
        .map(|((paths, env), options)| {
            Ok(Context {
                paths,
                env,
                options,
                repository: repository.clone(),
                key: hashkey::load(paths)?,
                approvals: approvals.clone(),
                bindings: stored_bindings.clone(),
            })
        })
        .collect::<Result<_>>()?;
    let common = Context {
        paths,
        env,
        options,
        repository,
        key: hashkey::load(paths)?,
        approvals,
        bindings: stored_bindings,
    };
    let mut reads = Vec::new();
    let mut configs = Vec::new();
    let mut fragments: BTreeMap<String, Vec<super::ServerPlan>> = BTreeMap::new();
    for context in &contexts {
        configs.push(context.paths.load_config()?);
        let state = crate::mcp::state::load(context.paths)?;
        let discovered: BTreeMap<_, _> = context
            .options
            .entries
            .iter()
            .map(|entry| entry.place.harness)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|harness| {
                let adapter = crate::mcp::adapter::adapter_for(harness)?;
                Some((harness, adapter.discover(context.env, &context.repository)))
            })
            .collect();
        let mut groups: BTreeMap<&str, Vec<&EntryRef>> = BTreeMap::new();
        for entry in &context.options.entries {
            groups.entry(&entry.name).or_default().push(entry);
        }
        for (name, entries) in groups {
            fragments
                .entry(name.to_owned())
                .or_default()
                .push(candidate::plan_origins(
                    context,
                    &discovered,
                    &state,
                    name,
                    &entries,
                ));
        }
        reads.push(discovered);
    }
    let mut combined = empty(&common);
    for (name, fragments) in fragments {
        combined.servers.push(candidate::combine(
            &common,
            &name,
            fragments.into_iter(),
            preferred_target,
        ));
    }
    combined
        .refusals
        .extend(candidate::unmatched_flags(options, &combined.servers));
    let mut adoptions = Vec::new();
    let mut errors = Vec::new();
    let mut error = plan_error(&combined, None, None);
    for (index, context) in contexts.iter().enumerate() {
        let mut adoption = empty(context);
        adoption.refusals.clone_from(&combined.refusals);
        for server in &combined.servers {
            let mut scoped = server.clone();
            scoped
                .origins
                .retain(|origin| origin.target.as_deref() == Some(&bindings[index].target.id));
            if !bindings[index]
                .entries
                .iter()
                .any(|entry| entry.name == server.name)
            {
                continue;
            }
            scoped.harnesses = scoped
                .origins
                .iter()
                .map(|origin| origin.entry.place.harness)
                .collect();
            if let Some(definition) = &server.definition {
                candidate::finish(
                    context,
                    &reads[index],
                    &configs[index],
                    &mut scoped,
                    definition,
                );
            }
            adoption.servers.push(scoped);
        }
        let changed = if applying {
            let (refusals, changed) = apply::check_expectations(context, &adoption);
            adoption.refusals.extend(refusals);
            changed
        } else {
            None
        };
        let missing = adoption
            .servers
            .iter()
            .find_map(|server| server.cli_missing.clone());
        let local_error = plan_error(&adoption, changed, missing);
        aggregate(&mut error, local_error.clone());
        errors.push(local_error);
        adoptions.push(adoption);
    }
    if error.is_some() {
        for adoption in &mut adoptions {
            adoption.notices.push("Nothing was adopted; joint preflight failed. No definitions, selections, or harness entries changed.".to_owned());
        }
    } else if let Some(lock) = &lock {
        paths.check_target_destinations()?;
        crate::mcp::target::validate(paths)?;
        error = apply::write_definitions(&mut combined, warnings);
        let mut bound = Vec::new();
        if error.is_none() {
            let servers: Vec<&super::ServerPlan> = adoptions
                .iter()
                .flat_map(|adoption| &adoption.servers)
                .collect();
            match apply::write_bindings(paths, lock, &servers, warnings) {
                Ok(written) => bound = written,
                Err(failure) => error = Some(failure),
            }
        }
        for (index, adoption) in adoptions.iter_mut().enumerate() {
            if adoption.servers.is_empty() {
                continue;
            }
            adoption.written = combined.written.as_ref().map(|written| super::Written {
                definitions: written
                    .definitions
                    .iter()
                    .filter(|file| adoption.servers.iter().any(|server| &server.file == *file))
                    .cloned()
                    .collect(),
                bindings: bound
                    .iter()
                    .filter(|label| {
                        adoption.servers.iter().any(|server| {
                            server.origins.iter().any(|origin| {
                                origin.binding.as_ref().is_some_and(|binding| {
                                    **label == format!("{}@{}", server.name, binding.target)
                                })
                            })
                        })
                    })
                    .cloned()
                    .collect(),
                selections: Vec::new(),
            });
            if error.is_some() {
                errors[index] = error.clone();
                adoption.notices.push("The shared definition write stopped; listed definitions remain. No selections or harness entries changed.".to_owned());
            }
        }
        if error.is_none() {
            for (index, context) in contexts.iter().enumerate() {
                if adoptions[index].servers.is_empty() {
                    continue;
                }
                let local_error = apply::select_and_sync(
                    context,
                    lock,
                    configs[index].clone(),
                    &mut adoptions[index],
                    warnings,
                );
                let stop = local_error.as_ref().is_some_and(|error| match error {
                    Error::Io { path, .. } => path.starts_with(&paths.root),
                    Error::ConfigCorrupt { .. }
                    | Error::StateCorrupt { .. }
                    | Error::SchemaUnsupported { .. }
                    | Error::Target(_) => true,
                    _ => false,
                });
                aggregate(&mut error, local_error.clone());
                errors[index] = local_error;
                if stop {
                    for skipped in &mut adoptions[index + 1..] {
                        if !skipped.servers.is_empty() {
                            skipped.notices.push("Shared store persistence failed; this target's selection and take-over were not attempted. Listed shared definitions remain.".to_owned());
                        }
                    }
                    break;
                }
            }
        }
    }
    let mut groups = Vec::new();
    let mut text = String::new();
    for ((binding, adoption), local_error) in bindings.iter().zip(&adoptions).zip(errors) {
        let file = binding.target.file(env).ok();
        let mut data = render::json(adoption);
        data["target"] = json!(binding.target.id);
        data["harness"] = json!(binding.target.harness);
        data["file"] = json!(file);
        text.push_str(&format!(
            "{} ({}) {}\n{}\n",
            binding.target.id,
            binding.target.harness.as_str(),
            file.as_deref()
                .unwrap_or_else(|| std::path::Path::new("<unavailable>"))
                .display(),
            render::text(adoption)
        ));
        if let Some(error) = &local_error {
            text.push_str(&format!("{}: {}\n", binding.target.id, error.message()));
        }
        groups.push(json!({"target":binding.target.id,"harness":binding.target.harness,"file":file,"data":data,"error":local_error.as_ref().map(Error::to_json)}));
    }
    Ok((Report::new(json!({"targets":groups}), text), error))
}
