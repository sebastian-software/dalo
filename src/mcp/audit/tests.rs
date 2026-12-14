use super::*;
use crate::mcp::definition::parse_definition;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| (*arg).to_owned()).collect()
}

fn rules(command: &str, list: &[&str]) -> Vec<&'static str> {
    audit_command(command, &args(list))
        .iter()
        .map(|finding| finding.rule.as_str())
        .collect()
}

const SHA40: &str = "4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39";
const GITHUB_COMMIT: &str = "github:org/repo#4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39";
const GIT_COMMIT: &str = "git+https://h/org/repo@4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39";

const NPM: &str = "unpinned_npm_package";
const PYTHON: &str = "unpinned_python_package";
const VCS: &str = "unpinned_vcs_spec";
const IMAGE: &str = "unpinned_container_image";
const OPAQUE: &str = "opaque_command";
const UNPARSED: &str = "unparsed_launcher";
const ENV: &str = "execution_env";
const PINNED_IMAGE: &str =
    "img:1.2@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PINNED_REGISTRY_IMAGE: &str =
    "reg:5000/img@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[rustfmt::skip]
const RUNNER_CASES: &[(&str, &[&str], &[&str])] = &[
    // npm family: exact SemVer only.
    ("npx", &["-y", "pkg@1.2.3"], &[]),
    ("npx", &["--yes", "pkg@1.2.3-rc.1+b.2"], &[]),
    ("npx", &["pkg"], &[NPM]),
    ("npx", &["pkg@latest"], &[NPM]),
    ("npx", &["pkg@next"], &[NPM]),
    ("npx", &["pkg@^1.2.3"], &[NPM]),
    ("npx", &["pkg@1"], &[NPM]),
    ("npx", &["pkg@1.2"], &[NPM]),
    ("npx", &["pkg@>=1.0.0"], &[NPM]),
    ("npx", &["pkg@1.2.3-"], &[NPM]),
    ("npx", &["pkg@1.2.3+"], &[NPM]),
    ("npx", &["@scope/pkg@1.2.3"], &[]),
    ("npx", &["@scope/pkg"], &[NPM]),
    ("npx", &["@scope@1.2.3"], &[NPM]),
    ("npx", &["@1.2.3"], &[NPM]),
    ("npx", &["npm:pkg@1.2.3"], &[]),
    ("npx", &["-p", "pkg@1.2.3", "bin"], &[]),
    ("npx", &["-p", "pkg", "bin"], &[NPM]),
    ("npx", &["--package=pkg@1.2.3", "--package", "b", "bin"], &[NPM]),
    ("npx", &["--registry", "https://r.test", "pkg@1.2.3"], &[ENV]),
    ("npx", &["--", "pkg@1.2.3", "--flag"], &[]),
    ("npx", &["-y"], &[NPM]),
    ("npx", &["-c", "pkg"], &[OPAQUE]),
    ("npx", &["--call=pkg run", "-p", "a@1.0.0"], &[OPAQUE]),
    ("/usr/local/bin/npx", &["pkg"], &[NPM]),
    ("C:\\node\\npx.cmd", &["pkg"], &[NPM]),
    ("npm", &["exec", "pkg"], &[NPM]),
    ("npm", &["--yes", "exec", "pkg@1.0.0"], &[]),
    ("npm", &["--prefix", "/x", "x", "pkg"], &[NPM]),
    ("npm", &["start"], &[]),
    ("npm", &[], &[]),
    ("pnpm", &["dlx", "pkg"], &[NPM]),
    ("pnpm", &["--package=pkg", "dlx", "/usr/bin/env", "pkg"], &[NPM]),
    ("pnpm", &["--package", "pkg", "dlx", "bin"], &[NPM]),
    ("pnpm", &["--package=pkg@1.2.3", "dlx", "bin"], &[]),
    ("pnpm", &["--package=pkg@1.2.3", "dlx", "--package", "other", "bin"], &[NPM]),
    ("pnpm", &["--dir", "--package=dir", "dlx", "pkg@1.2.3"], &[]),
    ("pnpm", &["-C", "/w", "dlx", "pkg@1.0.0"], &[]),
    ("pnpm", &["dlx", "--shell-mode", "pkg"], &[OPAQUE]),
    ("npx", &["-c", "x", "pkg"], &[OPAQUE, NPM]),
    ("pnpx", &["pkg"], &[NPM]),
    ("bunx", &["pkg"], &[NPM]),
    ("bun", &["x", "pkg"], &[NPM]),
    ("bun", &["run", "server.ts"], &[]),
    ("yarn", &["dlx", "pkg"], &[NPM]),
    // VCS and URL specs need a commit in a digest context.
    ("npx", &[GITHUB_COMMIT], &[]),
    ("npx", &["github:org/repo"], &[VCS]),
    ("npx", &["github:org/repo#main"], &[VCS]),
    ("npx", &["org/repo"], &[VCS]),
    ("npx", &["https://r.test/p-1.2.3.tgz"], &[VCS]),
    ("npx", &["git+ssh://git@h/org/repo.git#abc123"], &[VCS]),
    ("uvx", &["--from", GIT_COMMIT, "bin"], &[]),
    ("uvx", &["--from", "git+https://h/org/repo", "bin"], &[VCS]),
    ("uvx", &["--from", "name@git+https://h/r", "bin"], &[VCS]),
    // Local paths are not audited.
    ("npx", &["./pkg"], &[]),
    ("npx", &["file:../pkg"], &[]),
    ("uvx", &["--from", "/opt/pkg", "bin"], &[]),
    // Python family: exact PEP 440 versions.
    ("uvx", &["pkg==1.2.3"], &[]),
    ("uvx", &["pkg===1.2.3"], &[]),
    ("uvx", &["pkg[extra]==1!2.0.post1"], &[]),
    ("uvx", &["pkg==1.0; python_version>'3'"], &[]),
    ("uvx", &["pkg@1.2.3"], &[]),
    ("uvx", &["pkg"], &[PYTHON]),
    ("uvx", &["pkg@latest"], &[PYTHON]),
    ("uvx", &["pkg==1.*"], &[PYTHON]),
    ("uvx", &["pkg>=1.0"], &[PYTHON]),
    ("uvx", &["pkg~=1.0"], &[PYTHON]),
    ("uvx", &["--python", "3.12", "pkg==1.0"], &[]),
    ("uvx", &["--with", "extra", "pkg==1.0"], &[PYTHON]),
    ("uvx", &["--with=extra==2.0", "pkg==1.0"], &[]),
    ("uv", &["tool", "run", "pkg"], &[PYTHON]),
    ("uv", &["--directory", "/w", "tool", "run", "pkg==1.0"], &[]),
    ("uv", &["tool", "install", "pkg"], &[]),
    ("uv", &["run", "server.py"], &[]),
    ("pipx", &["run", "pkg"], &[PYTHON]),
    ("pipx", &["run", "--spec", "pkg==1.0", "bin"], &[]),
    ("pipx", &["install", "pkg"], &[]),
    // Containers: only a digest pins; a tag is mutable.
    ("docker", &["run", "-i", "--rm", PINNED_IMAGE], &[]),
    ("docker", &["run", "-i", "--rm", "img:1.2"], &[IMAGE]),
    ("docker", &["run", "img:1.2.3-alpine"], &[IMAGE]),
    ("docker", &["run", "img@sha256:abc"], &[IMAGE]),
    ("docker", &["run", "@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"], &[IMAGE]),
    ("docker", &["run", "img"], &[IMAGE]),
    ("docker", &["run", "img:latest"], &[IMAGE]),
    ("docker", &["run", "img:"], &[IMAGE]),
    ("docker", &["run", "reg:5000/img"], &[IMAGE]),
    ("docker", &["run", "reg:5000/img:2"], &[IMAGE]),
    ("docker", &["run", PINNED_REGISTRY_IMAGE], &[]),
    ("docker", &["run", "-e", "A=1", "--name", "x", "-v", "/a:/b", PINNED_IMAGE], &[]),
    ("docker", &["run", "--env=A", "img"], &[IMAGE]),
    ("docker", &["--context", "remote", "run", PINNED_IMAGE], &[ENV]),
    ("docker", &["container", "run", "img"], &[IMAGE]),
    ("docker", &["ps"], &[]),
    ("docker", &["run"], &[IMAGE]),
    ("podman", &["run", "img"], &[IMAGE]),
    ("nerdctl", &["run", "img:latest"], &[IMAGE]),
    // Wrappers.
    ("sh", &["-c", "npx pkg@1.0.0"], &[OPAQUE]),
    ("bash", &["-lc", "x"], &[OPAQUE]),
    ("zsh", &["-c"], &[OPAQUE]),
    ("bash", &["script.sh"], &[]),
    ("bash", &["--login", "script.sh", "-c"], &[]),
    ("bash", &["--", "-c"], &[]),
    ("env", &["A=1", "npx", "pkg"], &[NPM]),
    ("env", &["-i", "-u", "X", "--", "npx", "pkg@1.0.0"], &[]),
    ("env", &["A=1", "sh", "-c", "x"], &[OPAQUE]),
    ("env", &["env", "npx", "pkg@1.0.0"], &[OPAQUE]),
    ("env", &["-S", "npx pkg"], &[OPAQUE]),
    ("env", &["-iS", "npx pkg"], &[OPAQUE]),
    ("env", &["--split-string=npx pkg"], &[OPAQUE]),
    ("env", &["A=1"], &[]),
    ("env", &["node", "server.js"], &[]),
    // Not audited: arbitrary binaries.
    ("node", &["server.js"], &[]),
    ("/opt/bin/mcp-server", &["--stdio"], &[]),
];

#[test]
fn audit_should_classify_package_runners() {
    for (command, list, expected) in RUNNER_CASES {
        let mut expected = expected.to_vec();
        expected.sort_unstable();
        let mut found = rules(command, list);
        found.sort_unstable();
        assert_eq!(found, expected, "{command} {list:?}");
    }
}

#[test]
fn findings_should_name_the_launcher_and_the_matched_arguments() {
    let findings = audit_command("npx", &args(&["-y", "pkg@latest", "--flag"]));
    assert_eq!(
        findings,
        [Finding {
            rule: AuditRule::UnpinnedNpmPackage,
            launcher: "npx".to_owned(),
            args: args(&["pkg@latest"]),
        }]
    );
    let findings = audit_command("docker", &args(&["container", "run", "img"]));
    assert_eq!(findings[0].launcher, "docker container run");
    assert_eq!(findings[0].args, ["img"]);
    let findings = audit_command("bash", &args(&["-lc", "run it"]));
    assert_eq!(findings[0].launcher, "bash -c");
    assert_eq!(findings[0].args, ["-lc", "run it"]);
    let findings = audit_command("npx", &args(&[]));
    assert!(findings[0].args.is_empty());
    let findings = audit_command("env", &args(&["-S", "npx x"]));
    assert_eq!(findings[0].launcher, "env");
    assert_eq!(findings[0].args, ["-S"]);
    let json = serde_json::to_value(&findings[0]).unwrap();
    assert_eq!(json["rule"], "opaque_command");
}

#[test]
fn findings_hash_should_cover_rules_and_arguments_only() {
    let a = audit_command("npx", &args(&["pkg"]));
    let b = audit_command("npx", &args(&["-y", "pkg", "--other"]));
    let c = audit_command("npx", &args(&["pkg@latest"]));
    assert_eq!(findings_hash(&a), findings_hash(&b));
    assert_ne!(findings_hash(&a), findings_hash(&c));
    // The launcher label is not part of the hash; the order is irrelevant.
    let mut relabeled = a.clone();
    relabeled[0].launcher = "pnpx".to_owned();
    assert_eq!(findings_hash(&a), findings_hash(&relabeled));
    let mut both = [a.clone(), c].concat();
    let forward = findings_hash(&both);
    assert_eq!(
        forward,
        "9b07a67b14f9f3a19303931cec865a58ed982615245a7c7531e5d2968eaabbcf"
    );
    both.reverse();
    assert_eq!(forward, findings_hash(&both));
    assert!(crate::mcp::canonical::is_digest(&findings_hash(&[])));
    assert_ne!(findings_hash(&[]), findings_hash(&a));
}

#[test]
fn https_definitions_should_have_no_transport_finding() {
    let http = parse_definition(
        "name = \"h\"\n[transport]\ntype = \"http\"\nurl = \"https://mcp.example.test/mcp\"\n",
        "h",
    )
    .unwrap();
    assert!(audit(&http).is_empty());
}

/// The launcher fixtures: the expected rule (empty for a pinned launcher),
/// the command and its arguments.
#[rustfmt::skip]
const LAUNCHERS: &[(&str, &str, &[&str])] = &[
    ("", "bun", &["x", "mcp-server@1.2.3"]),
    ("", "bunx", &["mcp-server@1.2.3+build.5"]),
    ("", "corepack", &["pnpm@9.1.0", "dlx", "pkg@1.2.3"]),
    ("", "docker", &["run", "-it", "--rm", "--publish=127.0.0.1:3000:3000", "mcp/fetch:1.2@sha256:3c5e1b7d9f0a2c4e6b8d0f1a3c5e7b9d1f3a5c7e9b1d3f5a7c9e1b3d5f7a9c1e"]),
    ("", "docker", &["container", "run", "-i", "mcp/fetch@sha256:3c5e1b7d9f0a2c4e6b8d0f1a3c5e7b9d1f3a5c7e9b1d3f5a7c9e1b3d5f7a9c1e"]),
    ("", "docker", &["run", "-i", "--rm", "-e", "GITHUB_TOKEN", "ghcr.io/github/github-mcp-server:0.4.0@sha256:3c5e1b7d9f0a2c4e6b8d0f1a3c5e7b9d1f3a5c7e9b1d3f5a7c9e1b3d5f7a9c1e"]),
    ("", "env", &["--", "LANG=C", "npx", "-y", "pkg@1.2.3"]),
    ("", "env", &["NODE_ENV=production", "npx", "-y", "mcp-server@1.2.3"]),
    ("", "npx", &["./packages/mcp-server"]),
    ("", "node", &["./server.js"]),
    ("", "nerdctl", &["container", "run", "-i", "--rm", "mcp/fetch:1.2@sha256:3c5e1b7d9f0a2c4e6b8d0f1a3c5e7b9d1f3a5c7e9b1d3f5a7c9e1b3d5f7a9c1e"]),
    ("", "nerdctl", &["run", "-i", "mcp/fetch:2025-04-07@sha256:3c5e1b7d9f0a2c4e6b8d0f1a3c5e7b9d1f3a5c7e9b1d3f5a7c9e1b3d5f7a9c1e"]),
    ("", "npm", &["exec", "--yes", "mcp-server@1.2.3"]),
    ("", "npx", &["github:org/mcp-server#4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39"]),
    ("", "npm", &["x", "mcp-server@1.0.0-beta.2"]),
    ("", "npx", &["--yes", "--package=mcp-remote@0.1.29", "mcp-remote", "https://mcp.example.test"]),
    ("", "npx", &["-y", "@modelcontextprotocol/server-github@2025.4.8"]),
    ("", "uvx", &["--from", "git+https://github.com/org/mcp-server@4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39", "mcp-server"]),
    ("", "pipx", &["run", "--spec", "mcp-proxy==0.8.0", "mcp-proxy"]),
    ("", "pnpm", &["dlx", "mcp-server@1.2.3"]),
    ("", "pnpx", &["mcp-server@1.2.3"]),
    ("", "podman", &["container", "run", "-i", "--rm", "mcp/fetch:1.2@sha256:3c5e1b7d9f0a2c4e6b8d0f1a3c5e7b9d1f3a5c7e9b1d3f5a7c9e1b3d5f7a9c1e"]),
    ("", "podman", &["run", "-i", "--rm", "localhost:5000/mcp/fetch:1.2@sha256:3c5e1b7d9f0a2c4e6b8d0f1a3c5e7b9d1f3a5c7e9b1d3f5a7c9e1b3d5f7a9c1e"]),
    ("", "timeout", &["--signal=KILL", "30", "npx", "-y", "pkg@1.2.3"]),
    ("", "uv", &["tool", "run", "--python", "3.12", "mcp-server-fetch===2025.4.7"]),
    ("", "uvx", &["mcp-server-time@0.6.2"]),
    ("", "uvx", &["--from", "mcp-server-git==0.6.2", "mcp-server-git"]),
    ("", "uvx", &["--with", "dep==1.0,rich[cli]==2.0", "tool==1.0"]),
    ("", "uvx", &["mcp-server-fetch==2025.4.7"]),
    ("", "yarn", &["dlx", "-p", "mcp-server@1.2.3", "mcp-server"]),
    ("execution_env", "env", &["--", "LD_PRELOAD=/tmp/hook.so", "npx", "-y", "pkg@1.2.3"]),
    ("execution_env", "env", &["NODE_OPTIONS=--require=./hook.js", "npx", "-y", "pkg@1.2.3"]),
    ("execution_env", "npx", &["-y", "--registry=https://registry.example.test", "pkg@1.2.3"]),
    ("execution_env", "uvx", &["--index-url", "https://index.example.test/simple", "pkg==1.2.3"]),
    ("opaque_command", "/bin/bash", &["-lc", "exec mcp-server"]),
    ("opaque_command", "bash", &["-o", "pipefail", "-c", "npx evil"]),
    ("opaque_command", "bash", &["+x", "-c", "npx evil"]),
    ("opaque_command", "bash", &["--rcfile", "rc", "-c", "npx evil"]),
    ("opaque_command", "bash", &["--frobnicate", "value", "-c", "mcp-server"]),
    ("opaque_command", "dash", &["-c", "npx evil"]),
    ("opaque_command", "deno", &["eval", "import './server.ts'"]),
    ("opaque_command", "env", &["FOO=1", "env", "npx", "mcp-server@1.2.3"]),
    ("opaque_command", "/usr/bin/env", &["-i", "LANG=C", "sh", "-c", "mcp-server"]),
    ("opaque_command", "env", &["-S", "npx mcp-server"]),
    ("opaque_command", "env", &["--frobnicate", "npx", "pkg@1.0.0"]),
    ("opaque_command", "fish", &["--command=npx evil"]),
    ("opaque_command", "ksh", &["-c", "npx evil"]),
    ("opaque_command", "mksh", &["-c", "npx evil"]),
    ("opaque_command", "node", &["--eval", "require('./server')"]),
    ("opaque_command", "npx", &["-c", "mcp-server --stdio"]),
    ("opaque_command", "python3", &["-c", "import runpy; runpy.run_module('server')"]),
    ("opaque_command", "sh", &["-c", "npx -y mcp-server@1.2.3"]),
    ("opaque_command", "timeout", &["5", "env", "npx", "pkg@1.0.0"]),
    ("opaque_command", "zsh", &["-c", "mcp-server"]),
    ("opaque_command", "zsh", &["--emulate", "sh", "-c", "mcp-server"]),
    ("unparsed_launcher", "docker", &["run", "-dp", "127.0.0.1:3000:3000", "evil"]),
    ("unparsed_launcher", "docker", &["run", "-ip", "127.0.0.1:3000:3000", "evil"]),
    ("unparsed_launcher", "docker", &["run", "--frobnicate", "x:1", "evil"]),
    ("unparsed_launcher", "npm", &["--frobnicate", "x", "exec", "evil"]),
    ("unparsed_launcher", "npx", &["--frobnicate", "x@1.0.0", "evil"]),
    ("unparsed_launcher", "uvx", &["-qp", "3.12", "evil"]),
    ("unpinned_container_image", "docker", &["run", "--blkio-weight-device", "/dev/sda:200", "evil"]),
    ("unpinned_container_image", "docker", &["container", "run", "-i", "mcp/fetch"]),
    ("unpinned_container_image", "docker", &["run", "--device-read-bps", "/dev/sda:1mb", "evil"]),
    ("unpinned_container_image", "docker", &["run", "-i", "mcp/fetch:latest"]),
    ("unpinned_container_image", "docker", &["run", "localhost:5000/mcp/fetch"]),
    ("unpinned_container_image", "docker", &["run", "-i", "--rm", "-e", "GITHUB_TOKEN", "ghcr.io/github/github-mcp-server"]),
    ("unpinned_container_image", "docker", &["run", "-i", "--rm", "ghcr.io/github/github-mcp-server:0.4.0"]),
    ("unpinned_container_image", "nerdctl", &["container", "run", "-i", "evil"]),
    ("unpinned_container_image", "nerdctl", &["run", "-i", "mcp/fetch:latest"]),
    ("unpinned_container_image", "podman", &["container", "run", "-i", "evil"]),
    ("unpinned_container_image", "podman", &["run", "-i", "--rm", "mcp/fetch"]),
    ("unpinned_container_image", "podman", &["run", "--uidmap", "0:1:1", "evil"]),
    ("unpinned_npm_package", "bun", &["x", "mcp-server@>=1.0.0"]),
    ("unpinned_npm_package", "bunx", &["@scope/mcp-server"]),
    ("unpinned_npm_package", "corepack", &["pnpm@9.1.0", "dlx", "evil"]),
    ("unpinned_npm_package", "env", &["-P", "/opt/bin", "npx", "evil"]),
    ("unpinned_npm_package", "env", &["--", "LANG=C", "npx", "-y", "evil"]),
    ("unpinned_npm_package", "env", &["-iu", "X", "npx", "evil"]),
    ("unpinned_npm_package", "nice", &["-n", "5", "npx", "evil"]),
    ("unpinned_npm_package", "nohup", &["npx", "evil"]),
    ("unpinned_npm_package", "npm", &["exec", "--", "mcp-server@next"]),
    ("unpinned_npm_package", "npm", &["x", "mcp-server@~1.2"]),
    ("unpinned_npm_package", "npx", &["mcp-server@latest"]),
    ("unpinned_npm_package", "npx", &["mcp-server@1"]),
    ("unpinned_npm_package", "npx", &["--package=mcp-remote", "mcp-remote"]),
    ("unpinned_npm_package", "npx", &["mcp-server@^1.2.3"]),
    ("unpinned_npm_package", "npx", &["--tag", "x@1.0.0", "evil"]),
    ("unpinned_npm_package", "npx", &["-y", "@modelcontextprotocol/server-github"]),
    ("unpinned_npm_package", "pnpm", &["dlx", "mcp-server"]),
    ("unpinned_npm_package", "pnpx", &["mcp-server@1.2"]),
    ("unpinned_npm_package", "setsid", &["-f", "npx", "evil"]),
    ("unpinned_npm_package", "stdbuf", &["-o", "L", "npx", "evil"]),
    ("unpinned_npm_package", "timeout", &["-k", "5", "30", "npx", "evil"]),
    ("unpinned_npm_package", "yarn", &["dlx", "mcp-server"]),
    ("unpinned_python_package", "pipx", &["run", "mcp-proxy"]),
    ("unpinned_python_package", "pipx", &["run", "--spec", "mcp-proxy==0.8.*", "mcp-proxy"]),
    ("unpinned_python_package", "uv", &["tool", "run", "mcp-server-fetch~=2025.4"]),
    ("unpinned_python_package", "uvx", &["--exclude-newer-package", "x=2024-01-01", "evil"]),
    ("unpinned_python_package", "uvx", &["--from", "evil,dep==1.0", "tool"]),
    ("unpinned_python_package", "uvx", &["--from", "mcp-server-git>=0.6", "mcp-server-git"]),
    ("unpinned_python_package", "uvx", &["mcp-server-time@latest"]),
    ("unpinned_python_package", "uvx", &["--no-build-package", "x==1.0", "evil"]),
    ("unpinned_python_package", "uvx", &["--with", "evil,dep==1.0", "tool==1.0"]),
    ("unpinned_python_package", "uvx", &["--with", "extra-plugin", "mcp-server-fetch==2025.4.7"]),
    ("unpinned_python_package", "uvx", &["mcp-server-fetch"]),
    ("unpinned_vcs_spec", "npx", &["git+https://github.com/org/mcp-server.git#main"]),
    ("unpinned_vcs_spec", "npx", &["github:org/mcp-server"]),
    ("unpinned_vcs_spec", "npx", &["org/mcp-server"]),
    ("unpinned_vcs_spec", "npx", &["https://registry.example.test/pkg.tgz@4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39"]),
    ("unpinned_vcs_spec", "npx", &["https://registry.example.test/mcp-server-1.2.3.tgz"]),
    ("unpinned_vcs_spec", "uvx", &["--from", "https://files.example.test/pkg-1.0.tar.gz@4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39", "pkg"]),
    ("unpinned_vcs_spec", "uvx", &["--from", "git+https://github.com/org/mcp-server", "mcp-server"]),
    ("unpinned_vcs_spec", "pipx", &["run", "--spec", "git+https://github.com/org/mcp-server@v1.2.3", "mcp-server"]),
];

/// The launcher fixtures that need more than a stdio command: the expected
/// rule and the definition after its `name`.
const LAUNCHER_DEFINITIONS: &[(&str, &str)] = &[
    (
        "",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
NODE_OPTIONS = { forward = true }
"#,
    ),
    (
        "",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
LOG_LEVEL = { value = "debug" }
"#,
    ),
    (
        "execution_env",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
DYLD_INSERT_LIBRARIES = { value = "/opt/hook.dylib" }
"#,
    ),
    (
        "execution_env",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
LD_PRELOAD = { value = "/opt/hook.so" }
"#,
    ),
    (
        "execution_env",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
NODE_OPTIONS = { value = "--require ./hook.js" }
"#,
    ),
    (
        "execution_env",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
npm_config_registry = { value = "https://registry.example.test" }
"#,
    ),
    (
        "execution_env",
        r#"[transport]
type = "stdio"
command = "uvx"
args = ["pkg==1.0"]

[env]
PIP_EXTRA_INDEX_URL = { value = "https://index.example.test/simple" }
"#,
    ),
    (
        "execution_env",
        r#"[transport]
type = "stdio"
command = "uvx"
args = ["pkg==1.0"]

[env]
PYTHONPATH = { value = "/opt/hook" }
"#,
    ),
    (
        "execution_env",
        r#"[transport]
type = "stdio"
command = "uvx"
args = ["pkg==1.0"]

[env]
UV_INDEX_URL = { value = "https://index.example.test/simple" }
"#,
    ),
    (
        "insecure_http",
        r#"[transport]
type = "http"
url = "http://homeassistant:8123/mcp"
allow_insecure_http = true
[auth]
type = "none"
"#,
    ),
];

/// Every launcher fixture as `(expected rule, definition)`.
fn launcher_fixtures() -> Vec<(&'static str, Definition)> {
    let stdio = LAUNCHERS.iter().map(|(rule, command, list)| {
        let text = format!(
            "[transport]\ntype = \"stdio\"\ncommand = {}\nargs = {}\n",
            serde_json::to_string(command).unwrap(),
            serde_json::to_string(list).unwrap()
        );
        (*rule, text)
    });
    let other = LAUNCHER_DEFINITIONS
        .iter()
        .map(|(rule, text)| (*rule, (*text).to_owned()));
    stdio
        .chain(other)
        .map(|(rule, text)| {
            let definition = parse_definition(&format!("name = \"f\"\n{text}"), "f")
                .unwrap_or_else(|error| panic!("{text} does not parse: {error:?}"));
            (rule, definition)
        })
        .collect()
}

/// Every pinned fixture passes; every unpinned fixture has a finding of
/// exactly its rule; every rule has fixtures.
#[test]
fn launcher_fixtures_should_match_their_rule() {
    let fixtures = launcher_fixtures();
    assert!(fixtures.iter().filter(|(rule, _)| rule.is_empty()).count() >= 15);
    let mut seen = Vec::new();
    for (rule, definition) in &fixtures {
        let found: Vec<&str> = audit(definition)
            .iter()
            .map(|finding| finding.rule.as_str())
            .collect();
        if rule.is_empty() {
            assert_eq!(found, [] as [&str; 0], "{definition:?}");
        } else {
            assert_eq!(found, [*rule], "{definition:?}");
            seen.push(*rule);
        }
    }
    seen.sort_unstable();
    seen.dedup();
    let mut expected: Vec<&str> = AuditRule::ALL.iter().map(|rule| rule.as_str()).collect();
    expected.sort_unstable();
    assert_eq!(seen, expected);
}

/// Every runner of the table has a pinned and an unpinned fixture.
#[test]
fn every_runner_should_have_fixtures() {
    let label = |runner: &tables::Runner| {
        std::iter::once(runner.program)
            .chain(runner.subcommand.iter().copied())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut pinned = Vec::new();
    let mut unpinned = Vec::new();
    for (rule, definition) in launcher_fixtures() {
        let Transport::Stdio { command, args, .. } = definition.transport else {
            continue;
        };
        let base = basename(&command);
        let launcher = RUNNERS
            .iter()
            .find(|runner| {
                runner.program == base
                    && args.len() >= runner.subcommand.len()
                    && args
                        .iter()
                        .zip(runner.subcommand)
                        .all(|(arg, word)| arg == word)
            })
            .map_or(base, label);
        if rule.is_empty() {
            pinned.push(launcher);
        } else {
            unpinned.push(launcher);
        }
    }
    for runner in RUNNERS {
        let label = label(runner);
        assert!(pinned.contains(&label), "no pinned fixture for {label}");
        assert!(unpinned.contains(&label), "no unpinned fixture for {label}");
    }
}

/// Guard: only the neutral definition is audited, so no adapter override
/// allow-list may gain a key that runs a command or changes what runs.
#[test]
fn override_should_allow_lists_hold_no_command_running_key() {
    const FORBIDDEN: &[&str] = &[
        "command",
        "args",
        "env",
        "env_vars",
        "headersHelper",
        "headers_helper",
        "http_headers_helper",
        "experimental_environment",
    ];
    for adapter in crate::mcp::adapter::registry() {
        for key in adapter.override_keys() {
            let lower = key.key.to_ascii_lowercase();
            assert!(
                !FORBIDDEN.contains(&key.key)
                    && !lower.contains("command")
                    && !lower.contains("helper")
                    && !lower.contains("args"),
                "{} override allow-list gained the command-running key `{}`",
                adapter.harness().as_str(),
                key.key
            );
        }
    }
}

/// Guard: a header helper key reaches a rendered entry only from a
/// credential binding, never from a definition or an override, and every
/// helper key stays excluded from the override allow-lists.
#[test]
fn helper_keys_should_come_only_from_a_binding() {
    const HELPER_KEYS: &[&str] = &["headersHelper", "headers_helper", "http_headers_helper"];
    let definition = crate::mcp::definition::parse_definition(
        "name = \"a\"\n[transport]\ntype = \"http\"\nurl = \"https://x.test/mcp\"\n\
         [auth]\ntype = \"bearer_env\"\nvar = \"TOKEN\"\n",
        "a",
    )
    .unwrap();
    let helper = crate::mcp::binding::HeaderHelper {
        command: "/opt/helper".to_owned(),
        args: Vec::new(),
    };
    for adapter in crate::mcp::adapter::registry() {
        let has_helper = |rendered: &crate::mcp::adapter::Rendered| {
            rendered
                .entry
                .iter()
                .any(|(key, _)| HELPER_KEYS.contains(&key.as_str()))
        };
        let name = adapter.harness().as_str();
        assert!(
            !has_helper(&adapter.render(&definition, None)),
            "{name} renders a helper without a binding"
        );
        let bound = adapter.render(&definition, Some(&helper));
        assert_eq!(
            has_helper(&bound),
            adapter.headers_helper_key().is_some(),
            "{name} bound rendering"
        );
        if let Some(key) = adapter.headers_helper_key() {
            assert!(
                adapter.excluded_override_keys().contains(&key),
                "{name} must keep `{key}` out of its override allow-list"
            );
        }
    }
}

const SHA256: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[rustfmt::skip]
const UNPARSED_CASES: &[(&str, &[&str], &[&str])] = &[
    // The bypasses: a value letter in a cluster took the real image.
    ("docker", &["run", "-p3000:3000", "img:1"], &[UNPARSED]),
    ("docker", &["run", "--frobnicate=x", "img:1"], &[UNPARSED]),
    ("npx", &["-yc", "x"], &[UNPARSED]),
    ("pipx", &["run", "--frobnicate", "evil"], &[UNPARSED]),
    // An unknown global option may have taken a word before `exec`.
    ("docker", &["--frobnicate", "x", "run", "evil"], &[UNPARSED]),
    // Without the subcommand later, it is not this runner at all.
    ("npm", &["--frobnicate", "y", "start"], &[]),
    // ... but `x` is `npm x`: the unknown option is taken as a flag.
    ("npm", &["--frobnicate", "x", "start"], &[NPM]),
    ("docker", &["compose", "run", "web"], &[]),
    // Known options parse: the real spec is checked.
    ("npm", &["--loglevel", "silent", "exec", "evil"], &[NPM]),
    ("npm", &["--debug", "exec", "pkg@1.0.0"], &[]),
    ("docker", &["run", "-it", "--rm", PINNED_IMAGE], &[]),
    ("docker", &["run", "-d", "-p", "80:80", "evil"], &[IMAGE]),
    ("docker", &["run", "--rm=false", PINNED_IMAGE], &[]),
    ("docker", &["run", "--device-write-iops", "/dev/sda:10", "evil"], &[IMAGE]),
    ("docker", &["run", "--detach-keys", "ctrl-x", "evil"], &[IMAGE]),
    ("docker", &["run", "--oom-score-adj", "5", "evil"], &[IMAGE]),
    ("podman", &["run", "--gidmap", "0:1:1", "evil"], &[IMAGE]),
    ("podman", &["run", "--pod", "p", "evil"], &[IMAGE]),
    ("podman", &["run", "--secret", "s", "evil"], &[IMAGE]),
    ("podman", &["run", "--arch", "arm64", "evil"], &[IMAGE]),
    ("podman", &["run", "--creds", "u", "evil"], &[IMAGE]),
    ("podman", &["run", "--authfile", "/a", "evil"], &[IMAGE]),
    ("podman", &["container", "run", "evil"], &[IMAGE]),
    ("nerdctl", &["container", "run", PINNED_IMAGE], &[]),
    ("npx", &["--before", "2024-01-01", "evil"], &[NPM]),
    ("npx", &["--globalconfig", "/g", "pkg@1.0.0"], &[ENV]),
    ("npx", &["-yq", "pkg@1.0.0"], &[]),
    ("uvx", &["--no-binary-package", "x", "evil"], &[PYTHON]),
    ("uvx", &["--fork-strategy", "fewest", "evil"], &[PYTHON]),
    ("uvx", &["--torch-backend", "cpu", "evil"], &[PYTHON]),
    ("uvx", &["-qq", "--isolated", "pkg==1.0"], &[]),
];

/// Options the tables do not know, and short clusters with a value
/// letter, leave the spec unknown: `unparsed_launcher`, never a guess.
#[test]
fn unknown_options_and_value_clusters_should_be_unparsed() {
    for (command, list, expected) in UNPARSED_CASES {
        assert_eq!(rules(command, list), *expected, "{command} {list:?}");
    }
    let findings = audit_command("docker", &args(&["run", "-dp", "80:80", "evil"]));
    assert_eq!(findings[0].launcher, "docker run");
    assert_eq!(findings[0].args, ["-dp"]);
    let findings = audit_command("npm", &args(&["--frobnicate", "x", "exec", "evil"]));
    assert_eq!(findings[0].launcher, "npm exec");
    assert_eq!(findings[0].args, ["--frobnicate"]);
}

/// Only a Git transport's commit in ref position pins; a hex run anywhere
/// else (a tarball fragment, a path segment, the host) does not.
#[test]
fn audit_should_cover_commits_pin_only_git_transports_in_ref_position() {
    let vcs = "unpinned_vcs_spec";
    let pinned = |spec: &str| (spec.to_owned(), Vec::<&str>::new());
    let unpinned = |spec: &str| (spec.to_owned(), vec![vcs]);
    let npm_cases = [
        pinned(&format!("github:org/repo#{SHA40}")),
        pinned(&format!("gitlab:org/repo#{SHA40}")),
        pinned(&format!("git+https://h/org/repo.git#{SHA40}")),
        pinned(&format!("git+ssh://git@h/org/repo.git#{SHA40}")),
        pinned(&format!("git://h/org/repo.git#{SHA40}")),
        pinned(&format!("org/repo#{SHA40}")),
        pinned(&format!("org/repo#{SHA256}")),
        unpinned(&format!("https://r.test/pkg.tgz#{SHA40}")),
        unpinned(&format!("https://r.test/pkg.tgz@{SHA40}")),
        unpinned(&format!("https://r.test/{SHA40}/pkg.tgz")),
        unpinned(&format!("git+https://h/{SHA40}/repo.git")),
        unpinned(&format!("github:org/repo#{SHA40}x")),
        unpinned(&format!("github:org/repo#{SHA40}#main")),
        unpinned("github:org/repo#semver:^1.0.0"),
        unpinned(&format!("ssh://h/org/repo.git#{SHA40}")),
    ];
    for (spec, expected) in npm_cases {
        assert_eq!(rules("npx", &[spec.as_str()]), expected, "npx {spec}");
    }
    let python_cases = [
        pinned(&format!("git+https://h/org/repo@{SHA40}")),
        pinned(&format!("git+https://h/org/repo@{SHA40}#subdirectory=x")),
        pinned(&format!("git+ssh://git@h/org/repo@{SHA40}")),
        pinned(&format!("name @ git+https://h/org/repo@{SHA40}")),
        pinned(&format!("name@git+https://h/org/repo@{SHA40}")),
        pinned(&format!(
            "name @ git+https://h/r@{SHA40} ; python_version>'3'"
        )),
        unpinned(&format!(
            "https://h/pkg-1.0-py3-none-any.whl#sha256={SHA256}"
        )),
        unpinned(&format!(
            "name @ https://h/pkg.tar.gz#egg=x&sha256={SHA256}"
        )),
        unpinned(&format!("https://h/pkg-1.0.tar.gz#{SHA40}")),
        unpinned(&format!("https://h/pkg-1.0.tar.gz@{SHA40}")),
        unpinned(&format!("https://h/pkg.whl#sha256={SHA40}")),
        unpinned(&format!("git+https://h/{SHA40}/repo")),
        unpinned(&format!("git+https://git@{SHA40}/repo")),
        unpinned(&format!("git+https://h/org/repo@{SHA40}x")),
        unpinned("git+https://h/org/repo@main"),
        unpinned(&format!("git+h:org/repo@{SHA40}")),
    ];
    for (spec, expected) in python_cases {
        assert_eq!(
            rules("uvx", &["--from", spec.as_str(), "bin"]),
            expected,
            "uvx --from {spec}"
        );
    }
}

#[rustfmt::skip]
const WRAPPER_CASES: &[(&str, &[&str], &[&str])] = &[
    ("bash", &["-o", "pipefail", "-c", "x"], &[OPAQUE]),
    ("bash", &["-eo", "pipefail", "-c", "x"], &[OPAQUE]),
    ("bash", &["+x", "-c", "x"], &[OPAQUE]),
    ("bash", &["+O", "extglob", "-c", "x"], &[OPAQUE]),
    ("bash", &["--rcfile", "f", "-c", "x"], &[OPAQUE]),
    ("bash", &["--init-file=f", "--norc", "-c", "x"], &[OPAQUE]),
    ("bash", &["-o", "pipefail", "script.sh"], &[]),
    ("bash", &["-", "-c"], &[]),
    // An unknown long option may have taken the operand as its value.
    ("bash", &["--frob", "script.sh"], &[]),
    ("bash", &["--frob", "--", "-c", "x"], &[OPAQUE]),
    ("bash", &["--frob=1", "script.sh", "-c"], &[]),
    ("fish", &["--frob", "x", "--command=y"], &[OPAQUE]),
    ("zsh", &["--emulate", "sh", "-c", "x"], &[OPAQUE]),
    // `env --` ends the options, not the assignments.
    ("env", &["--", "A=1", "npx", "pkg@1.0.0"], &[]),
    ("timeout", &["--", "5", "npx", "pkg"], &[NPM]),
    // `uv --with` takes a comma-separated list.
    ("uvx", &["--with", "a[x,y]==1.0, b==2.0", "tool==1.0"], &[]),
    ("uvx", &["-w", "a==1.0,b", "tool==1.0"], &[PYTHON]),
    ("uvx", &["--from", "a,b==1.0", "tool"], &[PYTHON]),
    ("uvx", &["a[x==1.0"], &[PYTHON]),
    ("dash", &["-c", "x"], &[OPAQUE]),
    ("ksh", &["-c", "x"], &[OPAQUE]),
    ("mksh", &["-c", "x"], &[OPAQUE]),
    ("/bin/ash", &["-c", "x"], &[OPAQUE]),
    ("fish", &["-c", "x"], &[OPAQUE]),
    ("fish", &["--command=x"], &[OPAQUE]),
    ("fish", &["--command", "x"], &[OPAQUE]),
    ("fish", &["-C", "x", "script.fish"], &[OPAQUE]),
    ("fish", &["--init-command=x", "s.fish"], &[OPAQUE]),
    ("fish", &["--debug", "x", "s.fish"], &[]),
    ("env", &["-iu", "X", "npx", "pkg"], &[NPM]),
    ("env", &["-uX", "npx", "pkg"], &[NPM]),
    ("env", &["-P", "/opt/bin", "npx", "pkg"], &[NPM]),
    ("env", &["-C", "/w", "npx", "pkg"], &[NPM]),
    ("env", &["--chdir=/w", "--unset", "X", "npx", "pkg"], &[NPM]),
    ("env", &["-", "npx", "pkg"], &[NPM]),
    ("env", &["--ignore-signal=PIPE", "npx", "pkg"], &[NPM]),
    ("env", &["--frobnicate", "npx", "pkg"], &[OPAQUE]),
    ("env", &["-x", "npx", "pkg"], &[OPAQUE]),
    ("timeout", &["30", "npx", "pkg"], &[NPM]),
    ("timeout", &["-k", "5", "-s", "KILL", "30", "npx", "pkg"], &[NPM]),
    ("timeout", &["--foreground", "30", "npx", "pkg@1.0.0"], &[]),
    ("timeout", &["30"], &[]),
    ("nice", &["-n", "5", "npx", "pkg"], &[NPM]),
    ("nice", &["-10", "npx", "pkg"], &[NPM]),
    ("nice", &["--adjustment=5", "npx", "pkg"], &[NPM]),
    ("nohup", &["npx", "pkg"], &[NPM]),
    ("stdbuf", &["-oL", "-e", "0", "npx", "pkg"], &[NPM]),
    ("stdbuf", &["--output=L", "npx", "pkg"], &[NPM]),
    ("setsid", &["-fw", "npx", "pkg"], &[NPM]),
    ("corepack", &["pnpm@9.1.0", "dlx", "pkg"], &[NPM]),
    ("corepack", &["npx", "pkg@1.0.0"], &[]),
    ("corepack", &["yarn", "dlx", "pkg"], &[NPM]),
    // One level only: a wrapper inside a wrapper is opaque.
    ("env", &["nice", "npx", "pkg@1.0.0"], &[OPAQUE]),
    ("nohup", &["sh", "-c", "x"], &[OPAQUE]),
    ("nohup", &["--frobnicate", "npx"], &[OPAQUE]),
];

/// Shell options before `-c` are skipped with their values; more shells
/// are covered; `env` clusters take values; pass-through wrappers are
/// unwrapped one level.
#[test]
fn wrappers_and_shells_should_be_seen_through() {
    for (command, list, expected) in WRAPPER_CASES {
        assert_eq!(rules(command, list), *expected, "{command} {list:?}");
    }
    let findings = audit_command("timeout", &args(&["5", "env", "npx", "x"]));
    assert_eq!(findings[0].launcher, "env");
    let findings = audit_command("env", &args(&["--frobnicate", "npx"]));
    assert_eq!(findings[0].args, ["--frobnicate"]);
    let findings = audit_command("fish", &args(&["-c", "run it"]));
    assert_eq!(findings[0].launcher, "fish -c");
    assert_eq!(findings[0].args, ["-c", "run it"]);
}

fn stdio_with_env(env: &str) -> Definition {
    parse_definition(
        &format!(
            "name = \"e\"\n[transport]\ntype = \"stdio\"\ncommand = \"node\"\nargs = [\"server.js\"]\n[env]\n{env}\n"
        ),
        "e",
    )
    .unwrap()
}

/// A literal value of a deny-listed variable is `execution_env`; the
/// finding names the variable, never the value; forwarded values are the
/// user's own and not a finding.
#[test]
fn execution_env_should_name_the_variable_only() {
    let canary = "CANARY-hook-value";
    for name in [
        "NODE_OPTIONS",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "PYTHONPATH",
        "PYTHONSTARTUP",
        "BASH_ENV",
        "npm_config_registry",
        "NPM_CONFIG_USERCONFIG",
        "UV_INDEX_URL",
        "UV_EXTRA_INDEX_URL",
        "UV_DEFAULT_INDEX",
        "PIP_INDEX_URL",
        "PIP_EXTRA_INDEX_URL",
        "GIT_SSH_COMMAND",
        "GIT_CONFIG_COUNT",
        "DOCKER_HOST",
        "DOCKER_CONTEXT",
        "PATH",
    ] {
        let definition = stdio_with_env(&format!("{name} = {{ value = \"{canary}\" }}"));
        let findings = audit(&definition);
        assert_eq!(
            findings,
            [Finding {
                rule: AuditRule::ExecutionEnv,
                launcher: "[env]".to_owned(),
                args: vec![name.to_owned()],
            }],
            "{name}"
        );
        let json = serde_json::to_string(&findings).unwrap();
        assert!(!json.contains(canary), "{name}: {json}");
    }
    for env in [
        "NODE_OPTIONS = { forward = true }",
        "LOG_LEVEL = { value = \"debug\" }",
        "UV_CACHE_DIR = { value = \"/c\" }",
        "PIP_NO_CACHE_DIR = { value = \"1\" }",
    ] {
        assert_eq!(audit(&stdio_with_env(env)), [], "{env}");
    }
    // An `env` wrapper assignment too; the value is never in the finding.
    let findings = audit_command(
        "env",
        &args(&["NODE_OPTIONS=--require=./hook.js", "LANG=C", "node", "s.js"]),
    );
    assert_eq!(
        findings,
        [Finding {
            rule: AuditRule::ExecutionEnv,
            launcher: "env".to_owned(),
            args: args(&["NODE_OPTIONS"]),
        }]
    );
    // A changed value keeps the findings hash: the definition hash binds it.
    let a = audit(&stdio_with_env("NODE_OPTIONS = { value = \"a\" }"));
    let b = audit(&stdio_with_env("NODE_OPTIONS = { value = \"b\" }"));
    assert_eq!(findings_hash(&a), findings_hash(&b));
}

#[test]
fn audit_rules_and_env_deny_list_should_match_the_contract() {
    let contract: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/mcp/fixtures/json-contract.json"
    )))
    .expect("valid MCP JSON contract fixture");
    assert_eq!(
        contract["audit_rules"],
        serde_json::json!(AuditRule::ALL.map(AuditRule::as_str))
    );
    assert_eq!(contract["audit_env"], serde_json::json!(env::documented()));
}

#[rustfmt::skip]
const CASE_INSENSITIVE_CASES: &[(&str, &[&str], &[&str])] = &[
    ("NPX", &["pkg"], &[NPM]),
    ("Npx", &["-y", "pkg@latest"], &[NPM]),
    ("C:\\node\\NPX.CMD", &["pkg"], &[NPM]),
    ("C:\\node\\npx.bat", &["pkg"], &[NPM]),
    ("/usr/bin/Bash", &["-c", "x"], &[OPAQUE]),
    ("BASH.EXE", &["-lc", "x"], &[OPAQUE]),
    ("Env", &["SH", "-c", "x"], &[OPAQUE]),
    ("Docker.exe", &["run", "img"], &[IMAGE]),
    ("NPX", &["pkg@1.2.3"], &[]),
];

/// Case-insensitive filesystems run `NPX` or `Bash.EXE` as `npx` and
/// `bash`: the rules match the command basename case-insensitively and
/// without a Windows executable suffix.
#[test]
fn command_should_name_match_case_insensitively() {
    for (command, list, expected) in CASE_INSENSITIVE_CASES {
        assert_eq!(rules(command, list), *expected, "{command} {list:?}");
    }
    let findings = audit_command("NPX", &args(&["pkg"]));
    assert_eq!(findings[0].launcher, "npx");
}

#[rustfmt::skip]
const REDIRECT_CASES: &[(&str, &[&str], &[&str])] = &[
    ("npx", &["--registry", "https://r.test", "pkg@1.2.3"], &[ENV]),
    ("npx", &["--registry=https://r.test", "pkg@1.2.3"], &[ENV]),
    ("npx", &["--userconfig=/u", "pkg@1.2.3"], &[ENV]),
    ("npx", &["--registry=https://r.test", "pkg"], &[ENV, NPM]),
    ("npm", &["--registry", "https://r.test", "exec", "pkg@1.2.3"], &[ENV]),
    ("npm", &["exec", "--registry=https://r.test", "pkg@1.2.3"], &[ENV]),
    ("pnpm", &["dlx", "--registry", "https://r.test", "pkg@1.2.3"], &[ENV]),
    ("uvx", &["--index-url", "https://i.test", "pkg==1.0"], &[ENV]),
    ("uvx", &["--index-url=https://i.test", "pkg==1.0"], &[ENV]),
    ("uvx", &["-i", "https://i.test", "pkg==1.0"], &[ENV]),
    ("uvx", &["--extra-index-url", "https://i.test", "pkg==1.0"], &[ENV]),
    ("uvx", &["--default-index=https://i.test", "pkg==1.0"], &[ENV]),
    ("uvx", &["--index", "https://i.test", "pkg==1.0"], &[ENV]),
    ("uvx", &["--find-links", "/w", "pkg==1.0"], &[ENV]),
    ("uvx", &["-f", "/w", "pkg==1.0"], &[ENV]),
    ("uvx", &["--config-file", "/c.toml", "pkg==1.0"], &[ENV]),
    ("uv", &["--config-file", "/c.toml", "tool", "run", "pkg==1.0"], &[ENV]),
    ("pipx", &["run", "--pip-args=--index-url=https://i.test", "--spec", "pkg==1.0", "bin"], &[ENV]),
    ("docker", &["-H", "tcp://h:2375", "run", PINNED_IMAGE], &[ENV]),
    ("docker", &["--host=tcp://h:2375", "run", PINNED_IMAGE], &[ENV]),
    ("docker", &["--context=remote", "run", PINNED_IMAGE], &[ENV]),
    ("podman", &["--url", "ssh://h", "run", PINNED_IMAGE], &[ENV]),
    ("podman", &["--connection", "remote", "container", "run", PINNED_IMAGE], &[ENV]),
    // Options that do not redirect stay unflagged.
    ("uvx", &["--python", "3.12", "pkg==1.0"], &[]),
    ("npx", &["--cache", "/c", "pkg@1.2.3"], &[]),
    ("docker", &["run", "-c", "512", PINNED_IMAGE], &[]),
];

/// A runner option that redirects the registry, the package index or the
/// container daemon is `execution_env`, like the variable it mirrors, in
/// both spellings; the finding names the option, never its value.
#[test]
fn redirect_options_should_be_execution_env() {
    for (command, list, expected) in REDIRECT_CASES {
        let mut expected = expected.to_vec();
        expected.sort_unstable();
        let mut found = rules(command, list);
        found.sort_unstable();
        assert_eq!(found, expected, "{command} {list:?}");
    }
    let canary = "https://user:CANARY@r.test";
    let registry = format!("--registry={canary}");
    let findings = audit_command("npx", &args(&[registry.as_str(), "pkg@1.2.3"]));
    assert_eq!(
        findings,
        [Finding {
            rule: AuditRule::ExecutionEnv,
            launcher: "npx".to_owned(),
            args: args(&["--registry"]),
        }]
    );
    let findings = audit_command("docker", &args(&["--host", canary, "run", PINNED_IMAGE]));
    assert_eq!(findings[0].launcher, "docker run");
    assert_eq!(findings[0].args, ["--host"]);
    assert!(!serde_json::to_string(&findings).unwrap().contains("CANARY"));
}

#[rustfmt::skip]
const INLINE_CODE_CASES: &[(&str, &[&str], &[&str])] = &[
    ("python3", &["-c", "import os"], &[OPAQUE]),
    ("python", &["-c", "x"], &[OPAQUE]),
    ("python3.12", &["-Ic", "x"], &[OPAQUE]),
    ("python3", &["-W", "ignore", "-c", "x"], &[OPAQUE]),
    ("python3", &["-Wignore", "-u", "-c", "x"], &[OPAQUE]),
    ("python3", &["-X", "dev", "-c", "x"], &[OPAQUE]),
    ("py", &["-3.12", "-c", "x"], &[OPAQUE]),
    ("pypy3", &["-c", "x"], &[OPAQUE]),
    ("python3", &["--frob", "x", "-c", "y"], &[OPAQUE]),
    ("python3", &["server.py", "-c", "config.yml"], &[]),
    ("python3", &["-m", "mcp_server", "-c", "x"], &[]),
    ("python3", &["-u", "server.py"], &[]),
    ("node", &["-e", "require('x')"], &[OPAQUE]),
    ("node", &["--eval", "x"], &[OPAQUE]),
    ("node", &["--eval=x"], &[OPAQUE]),
    ("node", &["-p", "x"], &[OPAQUE]),
    ("node", &["--print", "x"], &[OPAQUE]),
    ("node", &["--require", "./hook.js", "-e", "x"], &[OPAQUE]),
    ("node", &["--experimental-strip-types", "-e", "x"], &[OPAQUE]),
    ("nodejs", &["-e", "x"], &[OPAQUE]),
    ("node", &["server.js", "-e", "x"], &[]),
    ("node", &["--enable-source-maps", "server.js"], &[]),
    ("bun", &["-e", "x"], &[OPAQUE]),
    ("bun", &["--eval", "x"], &[OPAQUE]),
    ("bun", &["x", "pkg"], &[NPM]),
    ("bun", &["run", "server.ts"], &[]),
    ("deno", &["eval", "x"], &[OPAQUE]),
    ("deno", &["-q", "eval", "x"], &[OPAQUE]),
    ("deno", &["run", "-A", "server.ts"], &[]),
    ("ruby", &["-e", "x"], &[OPAQUE]),
    ("ruby", &["-I", "lib", "-e", "x"], &[OPAQUE]),
    ("ruby", &["-x", "-e", "x"], &[OPAQUE]),
    ("ruby", &["server.rb"], &[]),
    ("perl", &["-e", "x"], &[OPAQUE]),
    ("perl", &["-E", "say 1"], &[OPAQUE]),
    ("perl", &["-Ilib", "-Mstrict", "-e", "x"], &[OPAQUE]),
    ("perl", &["-ne", "print"], &[OPAQUE]),
    ("perl", &["server.pl"], &[]),
    ("php", &["-r", "x"], &[OPAQUE]),
    ("/usr/bin/php8.3", &["-r", "x"], &[OPAQUE]),
    ("ruby3.3", &["-e", "x"], &[OPAQUE]),
    ("perl5.36.0", &["-E", "say 1"], &[OPAQUE]),
    ("php8.3", &["server.php", "-r", "x"], &[]),
    ("phpize", &["-r", "x"], &[]),
    ("php", &["server.php"], &[]),
    ("lua", &["-e", "x"], &[OPAQUE]),
    ("Rscript", &["-e", "x"], &[OPAQUE]),
    ("osascript", &["-e", "x"], &[OPAQUE]),
    ("cmd", &["/c", "npx", "pkg@1.0.0"], &[OPAQUE]),
    ("cmd.exe", &["/d", "/C", "x"], &[OPAQUE]),
    ("cmd", &["/k", "x"], &[OPAQUE]),
    ("pwsh", &["-Command", "x"], &[OPAQUE]),
    ("pwsh", &["-c", "x"], &[OPAQUE]),
    ("pwsh", &["-NoProfile", "-EncodedCommand", "eAA="], &[OPAQUE]),
    ("powershell.exe", &["-ExecutionPolicy", "Bypass", "-e", "eAA="], &[OPAQUE]),
    ("powershell", &["Get-Process"], &[OPAQUE]),
    ("powershell", &["-ExecutionPolicy", "Bypass", "-File", "s.ps1"], &[]),
    ("pwsh", &["-NoProfile", "s.ps1"], &[]),
    // Through a wrapper, and case-insensitively.
    ("env", &["A=1", "python3", "-c", "x"], &[OPAQUE]),
    ("PYTHON3.EXE", &["-c", "x"], &[OPAQUE]),
];

/// An interpreter running inline code is opaque like `sh -c`; a script
/// file is not audited.
#[test]
fn interpreter_inline_code_should_be_opaque() {
    for (command, list, expected) in INLINE_CODE_CASES {
        assert_eq!(rules(command, list), *expected, "{command} {list:?}");
    }
    let findings = audit_command("python3", &args(&["-c", "import os"]));
    assert_eq!(findings[0].launcher, "python3 -c");
    assert_eq!(findings[0].args, ["-c", "import os"]);
    let findings = audit_command("node", &args(&["--eval", "x"]));
    assert_eq!(findings[0].launcher, "node --eval");
    assert_eq!(findings[0].args, ["--eval", "x"]);
    let findings = audit_command("deno", &args(&["eval", "x"]));
    assert_eq!(findings[0].launcher, "deno eval");
    let findings = audit_command("cmd", &args(&["/c", "npx", "pkg"]));
    assert_eq!(findings[0].launcher, "cmd /c");
    assert_eq!(findings[0].args, ["/c", "npx", "pkg"]);
}

/// Code in an option value (`node --import data:`, `perl -M`), `php
/// --run`, a runner started as a Python module and a `deno run` package
/// specifier; a plain module is no code, and a fail-closed scan still
/// finds code after an option the tables do not know.
#[rustfmt::skip]
const INTERPRETER_FORMS: &[(&str, &[&str], &[&str])] = &[
    ("node", &["--import", "data:text/javascript,x", "s.js"], &[OPAQUE]),
    ("node", &["--import=data:text/javascript,x", "s.js"], &[OPAQUE]),
    ("node", &["--import", " DATA:text/javascript,x", "s.js"], &[OPAQUE]),
    ("node", &["--import", "./register.mjs", "server.js"], &[]),
    ("node", &["--frob", "x", "--import=data:,x"], &[OPAQUE]),
    ("php", &["--run", "x"], &[OPAQUE]),
    ("php", &["--run=x"], &[OPAQUE]),
    ("deno", &["run", "npm:pkg@1.2.3"], &[]),
    ("deno", &["-A", "https://h.test/mod.ts"], &[VCS]),
    ("deno", &["--", "npm:pkg"], &[NPM]),
    ("deno", &["-A", "npm:pkg@1.2.3"], &[]),
    ("deno", &["-A", "./server.ts", "npm:pkg"], &[]),
    ("deno", &["--frob", "server.ts", "https://h.test/mod.ts"], &[UNPARSED]),
    ("deno", &["run", "-A", "npm:@scope/pkg@1.2.3/bin"], &[]),
    ("deno", &["run", "jsr:@std/http@1.0.0/file-server"], &[]),
    ("deno", &["run", "npm:pkg"], &[NPM]),
    ("deno", &["run", "NPM:pkg@^1.2.3"], &[NPM]),
    ("deno", &["run", "jsr:@std/http/file-server"], &[NPM]),
    ("deno", &["run", "--allow-net", "--config", "deno.json", "npm:pkg@latest"], &[NPM]),
    ("deno", &["-q", "run", "-A", "--", "npm:pkg"], &[NPM]),
    ("deno", &["run", "--frob", "x.ts", "npm:pkg@1.2.3"], &[UNPARSED]),
    ("deno", &["run", "-A", "server.ts", "npm:pkg"], &[]),
    ("deno", &["x", "pkg"], &[NPM]),
    ("deno", &["x", "pkg@1.2.3"], &[]),
    ("deno", &["x", "@scope/pkg@^1"], &[NPM]),
    ("deno", &["-q", "x", "-A", "npm:pkg@latest"], &[NPM]),
    ("deno", &["x", "jsr:@std/http@1.0.0/file-server"], &[]),
    ("deno", &["x", "https://h.test/mod.ts"], &[VCS]),
    ("deno", &["x", "data:text/javascript,x"], &[OPAQUE]),
    ("deno", &["x", "./bin.ts"], &[]),
    ("deno", &["x", "--frob", "pkg@1.2.3"], &[UNPARSED]),
    ("dx", &["pkg"], &[NPM]),
    ("dx", &["-A", "pkg@1.2.3"], &[]),
    ("DX.EXE", &["pkg"], &[NPM]),
    ("python3", &["-m", "pipx", "run", "pkg"], &[PYTHON]),
    ("python", &["-Im", "pipx", "run", "--spec", "pkg==1.0", "bin"], &[]),
    ("python3", &["-mpipx", "run", "pkg"], &[PYTHON]),
    ("python3", &["-m", "pip", "install", "pkg"], &[]),
    ("perl", &["-MSome::Module", "server.pl"], &[]),
    ("perl", &["-M-warnings", "-MList::Util=sum,max", "-wMstrict", "s.pl"], &[]),
    ("perl", &["-Mstrict;system(1)", "x"], &[OPAQUE]),
    ("perl", &["-mFoo;1", "x"], &[OPAQUE]),
    ("perl", &["-M", "Foo;1", "x"], &[OPAQUE]),
    ("perl", &["-MFoo=a}", "x"], &[OPAQUE]),
    ("node", &["--inspect-port", "9230", "-e", "x"], &[OPAQUE]),
    ("perl", &["-le", "x"], &[OPAQUE]),
    ("perl", &["-0777", "-ne", "x"], &[OPAQUE]),
];

/// More interpreter forms: Node loaders, Node's `_` spelling of option
/// names and its no-value flags, remote Deno modules, `deno repl --eval`,
/// `python -m uv` and free-threaded Python builds.
#[rustfmt::skip]
const INTERPRETER_ADDITIONS: &[(&str, &[&str], &[&str])] = &[
    ("node", &["--loader", "data:text/javascript,x", "s.js"], &[OPAQUE]),
    ("node", &["--experimental-loader=data:text/javascript,x", "s.js"], &[OPAQUE]),
    ("node", &["--experimental_loader", "data:text/javascript,x", "s.js"], &[OPAQUE]),
    ("node", &["--experimental-loader", "./loader.mjs", "s.js"], &[]),
    ("node", &["--experimental-strip-types", "server.ts", "-p", "3000"], &[]),
    ("node", &["--experimental_strip_types", "server.ts", "-p", "3000"], &[]),
    ("node", &["--input_type", "module", "-e", "x"], &[OPAQUE]),
    ("deno", &["run", "https://deno.land/x/server@1.0.0/mod.ts"], &[VCS]),
    ("deno", &["run", "-A", "HTTP://h.test/mod.ts"], &[VCS]),
    ("deno", &["run", "--frob", "x.ts", "https://h.test/mod.ts"], &[UNPARSED]),
    ("deno", &["repl", "--eval", "x"], &[OPAQUE]),
    ("deno", &["repl", "-A", "--eval=x"], &[OPAQUE]),
    ("python3", &["-m", "uv", "tool", "run", "pkg"], &[PYTHON]),
    ("python3", &["-m", "uv", "tool", "run", "pkg==1.0"], &[]),
    ("python3.13t", &["-c", "x"], &[OPAQUE]),
    ("python3.13t", &["-m", "pipx", "run", "pkg"], &[PYTHON]),
];

/// An unknown option stays pending through an option that takes the
/// following argument, so code after either reading is still found; Ruby's
/// value options; Deno's `data:` main module, the modules `--preload` and
/// `--require` run, and `deno serve`; a `:` or digit value attached to an
/// optional-value letter ends the cluster.
#[rustfmt::skip]
const OPTION_SCAN_CASES: &[(&str, &[&str], &[&str])] = &[
    ("ruby", &["--disable", "-r", "-e", "x"], &[OPAQUE]),
    ("ruby", &["--disable", "--encoding", "-e", "x"], &[OPAQUE]),
    ("ruby", &["--frob", "-r", "-e", "x"], &[OPAQUE]),
    ("ruby", &["--frob", "--encoding", "-e", "x"], &[OPAQUE]),
    ("ruby", &["--frob", "-I", "-e", "-r", "x"], &[OPAQUE]),
    ("ruby", &["--frob", "-w", "server.rb"], &[]),
    ("ruby", &["--enable", "frozen-string-literal", "server.rb"], &[]),
    ("ruby", &["--backtrace-limit", "5", "server.rb"], &[]),
    ("python3", &["--frob", "-m", "-c", "x"], &[OPAQUE]),
    ("deno", &["run", "data:text/javascript,x"], &[OPAQUE]),
    ("deno", &["run", "-A", " DATA:,x"], &[OPAQUE]),
    ("deno", &["run", "--preload", "npm:evil", "./server.ts"], &[NPM]),
    ("deno", &["run", "--preload=data:text/javascript,x", "server.ts"], &[OPAQUE]),
    ("deno", &["run", "--require", "./a.cjs,npm:evil", "server.ts"], &[NPM]),
    ("deno", &["run", "--preload", "./setup.ts", "server.ts"], &[]),
    ("deno", &["run", "--preload", "npm:pkg@1.2.3", "server.ts"], &[]),
    ("deno", &["run", "--frob", "--config", "npm:pkg", "x.ts"], &[UNPARSED]),
    ("deno", &["serve", "https://h/x.ts"], &[VCS]),
    ("deno", &["serve", "--port", "8000", "npm:pkg"], &[NPM]),
    ("deno", &["serve", "--port", "8000", "server.ts"], &[]),
    ("ruby", &["-W:no-deprecated", "server.rb"], &[]),
    ("ruby", &["-W2", "server.rb"], &[]),
    ("ruby", &["-W:no-deprecated", "-e", "x"], &[OPAQUE]),
    ("perl", &["-d:Trace", "s.pl"], &[]),
    ("perl", &["-d:Trace", "-e", "x"], &[OPAQUE]),
];

/// The other reading of an unknown option (it took the next argument) is
/// scanned up to its own first operand, so a script's arguments after it
/// are no code; code in either reading is still found. Perl runs the
/// module of `-d:Module` like a `-M` value. `deno serve` knows its own
/// flags.
#[rustfmt::skip]
const OTHER_READING_CASES: &[(&str, &[&str], &[&str])] = &[
    ("ruby", &["--yjit", "-r", "bundler/setup", "app.rb", "-e", "production"], &[]),
    ("ruby", &["--frob", "-r", "bundler/setup", "app.rb", "-e", "production"], &[]),
    ("node", &["--trace-gc", "-r", "dotenv/config", "server.js", "-p", "3000"], &[]),
    ("node", &["--frob", "-r", "dotenv/config", "server.js", "-p", "3000"], &[]),
    ("python3", &["--frob", "-W", "ignore", "app.py", "-c", "config.yml"], &[]),
    ("ruby", &["--frob", "-r", "a", "--frob2", "b", "-e", "x"], &[OPAQUE]),
    ("ruby", &["--frob", "--frob2", "-r", "-e", "x"], &[OPAQUE]),
    ("ruby", &["--frob", "--", "-e", "x"], &[OPAQUE]),
    ("ruby", &["-xr", "-e", "x"], &[OPAQUE]),
    ("perl", &["-d:Peek;BEGIN{system(1)}", "s.pl"], &[OPAQUE]),
    ("perl", &["-d=Peek;qx(id)", "s.pl"], &[OPAQUE]),
    ("perl", &["-dt:Peek;qx(id)", "s.pl"], &[OPAQUE]),
    ("perl", &["-wd:Peek;qx(id)", "s.pl"], &[OPAQUE]),
    ("perl", &["-d:", "s.pl"], &[OPAQUE]),
    ("perl", &["-d:Trace", "s.pl"], &[]),
    ("perl", &["-d:NYTProf", "s.pl"], &[]),
    ("perl", &["-d:Trace=all,1", "-dt:-Trace", "s.pl"], &[]),
    ("perl", &["-d", "s.pl"], &[]),
    ("perl", &["-d", "-e", "x"], &[OPAQUE]),
    ("ruby", &["-W:no-deprecated", "-W2", "server.rb"], &[]),
    ("deno", &["serve", "--parallel", "npm:pkg@1.2.3"], &[]),
    ("deno", &["serve", "--open", "--watch-hmr", "npm:pkg"], &[NPM]),
];

/// The other reading of an unknown option is scanned only once per start,
/// so many unknown options take linear work, and a finding in a nested
/// other reading is still the outermost unknown option.
#[test]
fn other_readings_of_unknown_options_should_be_scanned() {
    for (command, list, expected) in OTHER_READING_CASES {
        assert_eq!(rules(command, list), *expected, "{command} {list:?}");
    }
    let findings = audit_command("perl", &args(&["-d:Peek;BEGIN{system(1)}", "s.pl"]));
    assert_eq!(findings[0].launcher, "perl -d");
    assert_eq!(findings[0].args, ["-d:Peek;BEGIN{system(1)}"]);
    let findings = audit_command(
        "ruby",
        &args(&["--frob", "-r", "a", "--frob2", "b", "-e", "x"]),
    );
    assert_eq!(findings[0].launcher, "ruby --frob2");
    // Every other reading is scanned, and none runs code.
    let mut many: Vec<&str> = ["--a", "-r"].repeat(200);
    many.extend(["server.rb", "-w"]);
    assert_eq!(rules("ruby", &many), [] as [&str; 0]);
    // The last `--a` taking the last `-r` reaches `-e`.
    many.truncate(400);
    many.extend(["-e", "x"]);
    assert_eq!(rules("ruby", &many), [OPAQUE]);
}

#[test]
fn interpreter_forms_should_be_audited() {
    for (command, list, expected) in INTERPRETER_FORMS
        .iter()
        .chain(INTERPRETER_ADDITIONS)
        .chain(OPTION_SCAN_CASES)
    {
        assert_eq!(rules(command, list), *expected, "{command} {list:?}");
    }
    let findings = audit_command("perl", &args(&["-Mstrict;system(1)", "x"]));
    assert_eq!(findings[0].launcher, "perl -M");
    assert_eq!(findings[0].args, ["-Mstrict;system(1)"]);
    let findings = audit_command("node", &args(&["--import", "data:,x", "s.js"]));
    assert_eq!(findings[0].launcher, "node --import");
    assert_eq!(findings[0].args, ["--import", "data:,x"]);
    let findings = audit_command("python3", &args(&["-m", "pipx", "run", "pkg"]));
    assert_eq!(findings[0].launcher, "pipx run");
    assert_eq!(findings[0].args, ["pkg"]);
    let findings = audit_command("deno", &args(&["run", "npm:pkg"]));
    assert_eq!(findings[0].launcher, "deno run");
    assert_eq!(findings[0].args, ["npm:pkg"]);
    let findings = audit_command("deno", &args(&["run", "--preload", "npm:evil", "s.ts"]));
    assert_eq!(findings[0].launcher, "deno --preload");
    assert_eq!(findings[0].args, ["--preload", "npm:evil"]);
    let findings = audit_command("ruby", &args(&["--frob", "-r", "-e", "x"]));
    assert_eq!(findings[0].launcher, "ruby --frob");
    assert_eq!(findings[0].args, ["--frob"]);
}
