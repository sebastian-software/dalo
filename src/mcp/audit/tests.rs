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
const PINNED_IMAGE: &str =
    "img:1.2@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PINNED_REGISTRY_IMAGE: &str =
    "reg:5000/img@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn runner_table() {
    let npm = "unpinned-npm-package";
    let python = "unpinned-python-package";
    let vcs = "unpinned-vcs-spec";
    let image = "unpinned-container-image";
    let opaque = "opaque-command";
    let commit = format!("github:org/repo#{SHA40}");
    let at_commit = format!("git+https://h/org/repo@{SHA40}");
    let cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        // npm family: exact SemVer only.
        ("npx", vec!["-y", "pkg@1.2.3"], vec![]),
        ("npx", vec!["--yes", "pkg@1.2.3-rc.1+b.2"], vec![]),
        ("npx", vec!["pkg"], vec![npm]),
        ("npx", vec!["pkg@latest"], vec![npm]),
        ("npx", vec!["pkg@next"], vec![npm]),
        ("npx", vec!["pkg@^1.2.3"], vec![npm]),
        ("npx", vec!["pkg@1"], vec![npm]),
        ("npx", vec!["pkg@1.2"], vec![npm]),
        ("npx", vec!["pkg@>=1.0.0"], vec![npm]),
        ("npx", vec!["pkg@1.2.3-"], vec![npm]),
        ("npx", vec!["pkg@1.2.3+"], vec![npm]),
        ("npx", vec!["@scope/pkg@1.2.3"], vec![]),
        ("npx", vec!["@scope/pkg"], vec![npm]),
        ("npx", vec!["@scope@1.2.3"], vec![npm]),
        ("npx", vec!["@1.2.3"], vec![npm]),
        ("npx", vec!["npm:pkg@1.2.3"], vec![]),
        ("npx", vec!["-p", "pkg@1.2.3", "bin"], vec![]),
        ("npx", vec!["-p", "pkg", "bin"], vec![npm]),
        (
            "npx",
            vec!["--package=pkg@1.2.3", "--package", "b", "bin"],
            vec![npm],
        ),
        (
            "npx",
            vec!["--registry", "https://r.test", "pkg@1.2.3"],
            vec!["execution-env"],
        ),
        ("npx", vec!["--", "pkg@1.2.3", "--flag"], vec![]),
        ("npx", vec!["-y"], vec![npm]),
        ("npx", vec!["-c", "pkg"], vec![opaque]),
        ("npx", vec!["--call=pkg run", "-p", "a@1.0.0"], vec![opaque]),
        ("/usr/local/bin/npx", vec!["pkg"], vec![npm]),
        ("C:\\node\\npx.cmd", vec!["pkg"], vec![npm]),
        ("npm", vec!["exec", "pkg"], vec![npm]),
        ("npm", vec!["--yes", "exec", "pkg@1.0.0"], vec![]),
        ("npm", vec!["--prefix", "/x", "x", "pkg"], vec![npm]),
        ("npm", vec!["start"], vec![]),
        ("npm", vec![], vec![]),
        ("pnpm", vec!["dlx", "pkg"], vec![npm]),
        ("pnpm", vec!["-C", "/w", "dlx", "pkg@1.0.0"], vec![]),
        ("pnpm", vec!["dlx", "--shell-mode", "pkg"], vec![opaque]),
        ("npx", vec!["-c", "x", "pkg"], vec![opaque, npm]),
        ("pnpx", vec!["pkg"], vec![npm]),
        ("bunx", vec!["pkg"], vec![npm]),
        ("bun", vec!["x", "pkg"], vec![npm]),
        ("bun", vec!["run", "server.ts"], vec![]),
        ("yarn", vec!["dlx", "pkg"], vec![npm]),
        // VCS and URL specs need a commit in a digest context.
        ("npx", vec![commit.as_str()], vec![]),
        ("npx", vec!["github:org/repo"], vec![vcs]),
        ("npx", vec!["github:org/repo#main"], vec![vcs]),
        ("npx", vec!["org/repo"], vec![vcs]),
        ("npx", vec!["https://r.test/p-1.2.3.tgz"], vec![vcs]),
        (
            "npx",
            vec!["git+ssh://git@h/org/repo.git#abc123"],
            vec![vcs],
        ),
        ("uvx", vec!["--from", at_commit.as_str(), "bin"], vec![]),
        (
            "uvx",
            vec!["--from", "git+https://h/org/repo", "bin"],
            vec![vcs],
        ),
        (
            "uvx",
            vec!["--from", "name@git+https://h/r", "bin"],
            vec![vcs],
        ),
        // Local paths are not audited.
        ("npx", vec!["./pkg"], vec![]),
        ("npx", vec!["file:../pkg"], vec![]),
        ("uvx", vec!["--from", "/opt/pkg", "bin"], vec![]),
        // Python family: exact PEP 440 versions.
        ("uvx", vec!["pkg==1.2.3"], vec![]),
        ("uvx", vec!["pkg===1.2.3"], vec![]),
        ("uvx", vec!["pkg[extra]==1!2.0.post1"], vec![]),
        ("uvx", vec!["pkg==1.0; python_version>'3'"], vec![]),
        ("uvx", vec!["pkg@1.2.3"], vec![]),
        ("uvx", vec!["pkg"], vec![python]),
        ("uvx", vec!["pkg@latest"], vec![python]),
        ("uvx", vec!["pkg==1.*"], vec![python]),
        ("uvx", vec!["pkg>=1.0"], vec![python]),
        ("uvx", vec!["pkg~=1.0"], vec![python]),
        ("uvx", vec!["--python", "3.12", "pkg==1.0"], vec![]),
        ("uvx", vec!["--with", "extra", "pkg==1.0"], vec![python]),
        ("uvx", vec!["--with=extra==2.0", "pkg==1.0"], vec![]),
        ("uv", vec!["tool", "run", "pkg"], vec![python]),
        (
            "uv",
            vec!["--directory", "/w", "tool", "run", "pkg==1.0"],
            vec![],
        ),
        ("uv", vec!["tool", "install", "pkg"], vec![]),
        ("uv", vec!["run", "server.py"], vec![]),
        ("pipx", vec!["run", "pkg"], vec![python]),
        ("pipx", vec!["run", "--spec", "pkg==1.0", "bin"], vec![]),
        ("pipx", vec!["install", "pkg"], vec![]),
        // Containers: only a digest pins; a tag is mutable.
        ("docker", vec!["run", "-i", "--rm", PINNED_IMAGE], vec![]),
        ("docker", vec!["run", "-i", "--rm", "img:1.2"], vec![image]),
        ("docker", vec!["run", "img:1.2.3-alpine"], vec![image]),
        ("docker", vec!["run", "img@sha256:abc"], vec![image]),
        (
            "docker",
            vec![
                "run",
                "@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            ],
            vec![image],
        ),
        ("docker", vec!["run", "img"], vec![image]),
        ("docker", vec!["run", "img:latest"], vec![image]),
        ("docker", vec!["run", "img:"], vec![image]),
        ("docker", vec!["run", "reg:5000/img"], vec![image]),
        ("docker", vec!["run", "reg:5000/img:2"], vec![image]),
        ("docker", vec!["run", PINNED_REGISTRY_IMAGE], vec![]),
        (
            "docker",
            vec![
                "run",
                "-e",
                "A=1",
                "--name",
                "x",
                "-v",
                "/a:/b",
                PINNED_IMAGE,
            ],
            vec![],
        ),
        ("docker", vec!["run", "--env=A", "img"], vec![image]),
        (
            "docker",
            vec!["--context", "remote", "run", PINNED_IMAGE],
            vec!["execution-env"],
        ),
        ("docker", vec!["container", "run", "img"], vec![image]),
        ("docker", vec!["ps"], vec![]),
        ("docker", vec!["run"], vec![image]),
        ("podman", vec!["run", "img"], vec![image]),
        ("nerdctl", vec!["run", "img:latest"], vec![image]),
        // Wrappers.
        ("sh", vec!["-c", "npx pkg@1.0.0"], vec![opaque]),
        ("bash", vec!["-lc", "x"], vec![opaque]),
        ("zsh", vec!["-c"], vec![opaque]),
        ("bash", vec!["script.sh"], vec![]),
        ("bash", vec!["--login", "script.sh", "-c"], vec![]),
        ("bash", vec!["--", "-c"], vec![]),
        ("env", vec!["A=1", "npx", "pkg"], vec![npm]),
        (
            "env",
            vec!["-i", "-u", "X", "--", "npx", "pkg@1.0.0"],
            vec![],
        ),
        ("env", vec!["A=1", "sh", "-c", "x"], vec![opaque]),
        ("env", vec!["env", "npx", "pkg@1.0.0"], vec![opaque]),
        ("env", vec!["-S", "npx pkg"], vec![opaque]),
        ("env", vec!["-iS", "npx pkg"], vec![opaque]),
        ("env", vec!["--split-string=npx pkg"], vec![opaque]),
        ("env", vec!["A=1"], vec![]),
        ("env", vec!["node", "server.js"], vec![]),
        // Not audited: arbitrary binaries.
        ("node", vec!["server.js"], vec![]),
        ("/opt/bin/mcp-server", vec!["--stdio"], vec![]),
    ];
    for (command, list, expected) in cases {
        let mut expected: Vec<&str> = expected;
        expected.sort_unstable();
        let mut found = rules(command, &list);
        found.sort_unstable();
        assert_eq!(found, expected, "{command} {list:?}");
    }
}

#[test]
fn findings_name_the_launcher_and_the_matched_arguments() {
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
    assert_eq!(json["rule"], "opaque-command");
}

#[test]
fn findings_hash_covers_rules_and_arguments_only() {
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
    both.reverse();
    assert_eq!(forward, findings_hash(&both));
    assert!(crate::mcp::canonical::is_digest(&findings_hash(&[])));
    assert_ne!(findings_hash(&[]), findings_hash(&a));
}

#[test]
fn https_definitions_have_no_transport_finding() {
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
    ("execution-env", "env", &["--", "LD_PRELOAD=/tmp/hook.so", "npx", "-y", "pkg@1.2.3"]),
    ("execution-env", "env", &["NODE_OPTIONS=--require=./hook.js", "npx", "-y", "pkg@1.2.3"]),
    ("execution-env", "npx", &["-y", "--registry=https://registry.example.test", "pkg@1.2.3"]),
    ("execution-env", "uvx", &["--index-url", "https://index.example.test/simple", "pkg==1.2.3"]),
    ("opaque-command", "/bin/bash", &["-lc", "exec mcp-server"]),
    ("opaque-command", "bash", &["-o", "pipefail", "-c", "npx evil"]),
    ("opaque-command", "bash", &["+x", "-c", "npx evil"]),
    ("opaque-command", "bash", &["--rcfile", "rc", "-c", "npx evil"]),
    ("opaque-command", "bash", &["--frobnicate", "value", "-c", "mcp-server"]),
    ("opaque-command", "dash", &["-c", "npx evil"]),
    ("opaque-command", "deno", &["eval", "import './server.ts'"]),
    ("opaque-command", "env", &["FOO=1", "env", "npx", "mcp-server@1.2.3"]),
    ("opaque-command", "/usr/bin/env", &["-i", "LANG=C", "sh", "-c", "mcp-server"]),
    ("opaque-command", "env", &["-S", "npx mcp-server"]),
    ("opaque-command", "env", &["--frobnicate", "npx", "pkg@1.0.0"]),
    ("opaque-command", "fish", &["--command=npx evil"]),
    ("opaque-command", "ksh", &["-c", "npx evil"]),
    ("opaque-command", "mksh", &["-c", "npx evil"]),
    ("opaque-command", "node", &["--eval", "require('./server')"]),
    ("opaque-command", "npx", &["-c", "mcp-server --stdio"]),
    ("opaque-command", "python3", &["-c", "import runpy; runpy.run_module('server')"]),
    ("opaque-command", "sh", &["-c", "npx -y mcp-server@1.2.3"]),
    ("opaque-command", "timeout", &["5", "env", "npx", "pkg@1.0.0"]),
    ("opaque-command", "zsh", &["-c", "mcp-server"]),
    ("opaque-command", "zsh", &["--emulate", "sh", "-c", "mcp-server"]),
    ("unparsed-launcher", "docker", &["run", "-dp", "127.0.0.1:3000:3000", "evil"]),
    ("unparsed-launcher", "docker", &["run", "-ip", "127.0.0.1:3000:3000", "evil"]),
    ("unparsed-launcher", "docker", &["run", "--frobnicate", "x:1", "evil"]),
    ("unparsed-launcher", "npm", &["--frobnicate", "x", "exec", "evil"]),
    ("unparsed-launcher", "npx", &["--frobnicate", "x@1.0.0", "evil"]),
    ("unparsed-launcher", "uvx", &["-qp", "3.12", "evil"]),
    ("unpinned-container-image", "docker", &["run", "--blkio-weight-device", "/dev/sda:200", "evil"]),
    ("unpinned-container-image", "docker", &["container", "run", "-i", "mcp/fetch"]),
    ("unpinned-container-image", "docker", &["run", "--device-read-bps", "/dev/sda:1mb", "evil"]),
    ("unpinned-container-image", "docker", &["run", "-i", "mcp/fetch:latest"]),
    ("unpinned-container-image", "docker", &["run", "localhost:5000/mcp/fetch"]),
    ("unpinned-container-image", "docker", &["run", "-i", "--rm", "-e", "GITHUB_TOKEN", "ghcr.io/github/github-mcp-server"]),
    ("unpinned-container-image", "docker", &["run", "-i", "--rm", "ghcr.io/github/github-mcp-server:0.4.0"]),
    ("unpinned-container-image", "nerdctl", &["container", "run", "-i", "evil"]),
    ("unpinned-container-image", "nerdctl", &["run", "-i", "mcp/fetch:latest"]),
    ("unpinned-container-image", "podman", &["container", "run", "-i", "evil"]),
    ("unpinned-container-image", "podman", &["run", "-i", "--rm", "mcp/fetch"]),
    ("unpinned-container-image", "podman", &["run", "--uidmap", "0:1:1", "evil"]),
    ("unpinned-npm-package", "bun", &["x", "mcp-server@>=1.0.0"]),
    ("unpinned-npm-package", "bunx", &["@scope/mcp-server"]),
    ("unpinned-npm-package", "corepack", &["pnpm@9.1.0", "dlx", "evil"]),
    ("unpinned-npm-package", "env", &["-P", "/opt/bin", "npx", "evil"]),
    ("unpinned-npm-package", "env", &["--", "LANG=C", "npx", "-y", "evil"]),
    ("unpinned-npm-package", "env", &["-iu", "X", "npx", "evil"]),
    ("unpinned-npm-package", "nice", &["-n", "5", "npx", "evil"]),
    ("unpinned-npm-package", "nohup", &["npx", "evil"]),
    ("unpinned-npm-package", "npm", &["exec", "--", "mcp-server@next"]),
    ("unpinned-npm-package", "npm", &["x", "mcp-server@~1.2"]),
    ("unpinned-npm-package", "npx", &["mcp-server@latest"]),
    ("unpinned-npm-package", "npx", &["mcp-server@1"]),
    ("unpinned-npm-package", "npx", &["--package=mcp-remote", "mcp-remote"]),
    ("unpinned-npm-package", "npx", &["mcp-server@^1.2.3"]),
    ("unpinned-npm-package", "npx", &["--tag", "x@1.0.0", "evil"]),
    ("unpinned-npm-package", "npx", &["-y", "@modelcontextprotocol/server-github"]),
    ("unpinned-npm-package", "pnpm", &["dlx", "mcp-server"]),
    ("unpinned-npm-package", "pnpx", &["mcp-server@1.2"]),
    ("unpinned-npm-package", "setsid", &["-f", "npx", "evil"]),
    ("unpinned-npm-package", "stdbuf", &["-o", "L", "npx", "evil"]),
    ("unpinned-npm-package", "timeout", &["-k", "5", "30", "npx", "evil"]),
    ("unpinned-npm-package", "yarn", &["dlx", "mcp-server"]),
    ("unpinned-python-package", "pipx", &["run", "mcp-proxy"]),
    ("unpinned-python-package", "pipx", &["run", "--spec", "mcp-proxy==0.8.*", "mcp-proxy"]),
    ("unpinned-python-package", "uv", &["tool", "run", "mcp-server-fetch~=2025.4"]),
    ("unpinned-python-package", "uvx", &["--exclude-newer-package", "x=2024-01-01", "evil"]),
    ("unpinned-python-package", "uvx", &["--from", "evil,dep==1.0", "tool"]),
    ("unpinned-python-package", "uvx", &["--from", "mcp-server-git>=0.6", "mcp-server-git"]),
    ("unpinned-python-package", "uvx", &["mcp-server-time@latest"]),
    ("unpinned-python-package", "uvx", &["--no-build-package", "x==1.0", "evil"]),
    ("unpinned-python-package", "uvx", &["--with", "evil,dep==1.0", "tool==1.0"]),
    ("unpinned-python-package", "uvx", &["--with", "extra-plugin", "mcp-server-fetch==2025.4.7"]),
    ("unpinned-python-package", "uvx", &["mcp-server-fetch"]),
    ("unpinned-vcs-spec", "npx", &["git+https://github.com/org/mcp-server.git#main"]),
    ("unpinned-vcs-spec", "npx", &["github:org/mcp-server"]),
    ("unpinned-vcs-spec", "npx", &["org/mcp-server"]),
    ("unpinned-vcs-spec", "npx", &["https://registry.example.test/pkg.tgz@4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39"]),
    ("unpinned-vcs-spec", "npx", &["https://registry.example.test/mcp-server-1.2.3.tgz"]),
    ("unpinned-vcs-spec", "uvx", &["--from", "https://files.example.test/pkg-1.0.tar.gz@4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39", "pkg"]),
    ("unpinned-vcs-spec", "uvx", &["--from", "git+https://github.com/org/mcp-server", "mcp-server"]),
    ("unpinned-vcs-spec", "pipx", &["run", "--spec", "git+https://github.com/org/mcp-server@v1.2.3", "mcp-server"]),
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
        "execution-env",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
DYLD_INSERT_LIBRARIES = { value = "/opt/hook.dylib" }
"#,
    ),
    (
        "execution-env",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
LD_PRELOAD = { value = "/opt/hook.so" }
"#,
    ),
    (
        "execution-env",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
NODE_OPTIONS = { value = "--require ./hook.js" }
"#,
    ),
    (
        "execution-env",
        r#"[transport]
type = "stdio"
command = "npx"
args = ["-y", "pkg@1.2.3"]

[env]
npm_config_registry = { value = "https://registry.example.test" }
"#,
    ),
    (
        "execution-env",
        r#"[transport]
type = "stdio"
command = "uvx"
args = ["pkg==1.0"]

[env]
PIP_EXTRA_INDEX_URL = { value = "https://index.example.test/simple" }
"#,
    ),
    (
        "execution-env",
        r#"[transport]
type = "stdio"
command = "uvx"
args = ["pkg==1.0"]

[env]
PYTHONPATH = { value = "/opt/hook" }
"#,
    ),
    (
        "execution-env",
        r#"[transport]
type = "stdio"
command = "uvx"
args = ["pkg==1.0"]

[env]
UV_INDEX_URL = { value = "https://index.example.test/simple" }
"#,
    ),
    (
        "insecure-http",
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
fn launcher_fixtures_match_their_rule() {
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
fn every_runner_has_fixtures() {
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
fn override_allow_lists_hold_no_command_running_key() {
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

const SHA256: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Options the tables do not know, and short clusters with a value
/// letter, leave the spec unknown: `unparsed-launcher`, never a guess.
#[test]
fn unknown_options_and_value_clusters_are_unparsed() {
    let unparsed = "unparsed-launcher";
    let npm = "unpinned-npm-package";
    let python = "unpinned-python-package";
    let image = "unpinned-container-image";
    let cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        // The bypasses: a value letter in a cluster took the real image.
        (
            "docker",
            vec!["run", "-dp", "127.0.0.1:3000:3000", "evil"],
            vec![unparsed],
        ),
        (
            "docker",
            vec!["run", "-ip", "127.0.0.1:3000:3000", "evil"],
            vec![unparsed],
        ),
        (
            "docker",
            vec!["run", "-p3000:3000", "img:1"],
            vec![unparsed],
        ),
        (
            "docker",
            vec!["run", "--frobnicate", "x:1", "evil"],
            vec![unparsed],
        ),
        (
            "docker",
            vec!["run", "--frobnicate=x", "img:1"],
            vec![unparsed],
        ),
        (
            "npx",
            vec!["--frobnicate", "x@1.0.0", "evil"],
            vec![unparsed],
        ),
        ("npx", vec!["-yc", "x"], vec![unparsed]),
        ("uvx", vec!["-qp", "3.12", "evil"], vec![unparsed]),
        ("pipx", vec!["run", "--frobnicate", "evil"], vec![unparsed]),
        // An unknown global option may have taken a word before `exec`.
        (
            "npm",
            vec!["--frobnicate", "x", "exec", "evil"],
            vec![unparsed],
        ),
        (
            "docker",
            vec!["--frobnicate", "x", "run", "evil"],
            vec![unparsed],
        ),
        // Without the subcommand later, it is not this runner at all.
        ("npm", vec!["--frobnicate", "y", "start"], vec![]),
        // ... but `x` is `npm x`: the unknown option is taken as a flag.
        ("npm", vec!["--frobnicate", "x", "start"], vec![npm]),
        ("docker", vec!["compose", "run", "web"], vec![]),
        // Known options parse: the real spec is checked.
        (
            "npm",
            vec!["--loglevel", "silent", "exec", "evil"],
            vec![npm],
        ),
        ("npm", vec!["--debug", "exec", "pkg@1.0.0"], vec![]),
        ("docker", vec!["run", "-it", "--rm", PINNED_IMAGE], vec![]),
        (
            "docker",
            vec!["run", "-d", "-p", "80:80", "evil"],
            vec![image],
        ),
        ("docker", vec!["run", "--rm=false", PINNED_IMAGE], vec![]),
        (
            "docker",
            vec!["run", "--blkio-weight-device", "/dev/sda:200", "evil"],
            vec![image],
        ),
        (
            "docker",
            vec!["run", "--device-write-iops", "/dev/sda:10", "evil"],
            vec![image],
        ),
        (
            "docker",
            vec!["run", "--detach-keys", "ctrl-x", "evil"],
            vec![image],
        ),
        (
            "docker",
            vec!["run", "--oom-score-adj", "5", "evil"],
            vec![image],
        ),
        (
            "podman",
            vec!["run", "--uidmap", "0:1:1", "evil"],
            vec![image],
        ),
        (
            "podman",
            vec!["run", "--gidmap", "0:1:1", "evil"],
            vec![image],
        ),
        ("podman", vec!["run", "--pod", "p", "evil"], vec![image]),
        ("podman", vec!["run", "--secret", "s", "evil"], vec![image]),
        (
            "podman",
            vec!["run", "--arch", "arm64", "evil"],
            vec![image],
        ),
        ("podman", vec!["run", "--creds", "u", "evil"], vec![image]),
        (
            "podman",
            vec!["run", "--authfile", "/a", "evil"],
            vec![image],
        ),
        ("podman", vec!["container", "run", "evil"], vec![image]),
        ("nerdctl", vec!["container", "run", PINNED_IMAGE], vec![]),
        ("npx", vec!["--tag", "x@1.0.0", "evil"], vec![npm]),
        ("npx", vec!["--before", "2024-01-01", "evil"], vec![npm]),
        (
            "npx",
            vec!["--globalconfig", "/g", "pkg@1.0.0"],
            vec!["execution-env"],
        ),
        ("npx", vec!["-yq", "pkg@1.0.0"], vec![]),
        (
            "uvx",
            vec!["--no-build-package", "x==1.0", "evil"],
            vec![python],
        ),
        (
            "uvx",
            vec!["--no-binary-package", "x", "evil"],
            vec![python],
        ),
        (
            "uvx",
            vec!["--exclude-newer-package", "x=2024-01-01", "evil"],
            vec![python],
        ),
        (
            "uvx",
            vec!["--fork-strategy", "fewest", "evil"],
            vec![python],
        ),
        ("uvx", vec!["--torch-backend", "cpu", "evil"], vec![python]),
        ("uvx", vec!["-qq", "--isolated", "pkg==1.0"], vec![]),
    ];
    for (command, list, expected) in cases {
        assert_eq!(rules(command, &list), expected, "{command} {list:?}");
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
fn commits_pin_only_git_transports_in_ref_position() {
    let vcs = "unpinned-vcs-spec";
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

/// Shell options before `-c` are skipped with their values; more shells
/// are covered; `env` clusters take values; pass-through wrappers are
/// unwrapped one level.
#[test]
fn wrappers_and_shells_are_seen_through() {
    let npm = "unpinned-npm-package";
    let opaque = "opaque-command";
    let python = "unpinned-python-package";
    let cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        ("bash", vec!["-o", "pipefail", "-c", "x"], vec![opaque]),
        ("bash", vec!["-eo", "pipefail", "-c", "x"], vec![opaque]),
        ("bash", vec!["+x", "-c", "x"], vec![opaque]),
        ("bash", vec!["+O", "extglob", "-c", "x"], vec![opaque]),
        ("bash", vec!["--rcfile", "f", "-c", "x"], vec![opaque]),
        (
            "bash",
            vec!["--init-file=f", "--norc", "-c", "x"],
            vec![opaque],
        ),
        ("bash", vec!["-o", "pipefail", "script.sh"], vec![]),
        ("bash", vec!["-", "-c"], vec![]),
        // An unknown long option may have taken the operand as its value.
        ("bash", vec!["--frob", "script.sh"], vec![]),
        ("bash", vec!["--frob", "--", "-c", "x"], vec![opaque]),
        ("bash", vec!["--frob=1", "script.sh", "-c"], vec![]),
        ("fish", vec!["--frob", "x", "--command=y"], vec![opaque]),
        ("zsh", vec!["--emulate", "sh", "-c", "x"], vec![opaque]),
        // `env --` ends the options, not the assignments.
        ("env", vec!["--", "A=1", "npx", "pkg@1.0.0"], vec![]),
        ("timeout", vec!["--", "5", "npx", "pkg"], vec![npm]),
        // `uv --with` takes a comma-separated list.
        (
            "uvx",
            vec!["--with", "a[x,y]==1.0, b==2.0", "tool==1.0"],
            vec![],
        ),
        ("uvx", vec!["-w", "a==1.0,b", "tool==1.0"], vec![python]),
        ("uvx", vec!["--from", "a,b==1.0", "tool"], vec![python]),
        ("uvx", vec!["a[x==1.0"], vec![python]),
        ("dash", vec!["-c", "x"], vec![opaque]),
        ("ksh", vec!["-c", "x"], vec![opaque]),
        ("mksh", vec!["-c", "x"], vec![opaque]),
        ("/bin/ash", vec!["-c", "x"], vec![opaque]),
        ("fish", vec!["-c", "x"], vec![opaque]),
        ("fish", vec!["--command=x"], vec![opaque]),
        ("fish", vec!["--command", "x"], vec![opaque]),
        ("fish", vec!["-C", "x", "script.fish"], vec![opaque]),
        ("fish", vec!["--init-command=x", "s.fish"], vec![opaque]),
        ("fish", vec!["--debug", "x", "s.fish"], vec![]),
        ("env", vec!["-iu", "X", "npx", "pkg"], vec![npm]),
        ("env", vec!["-uX", "npx", "pkg"], vec![npm]),
        ("env", vec!["-P", "/opt/bin", "npx", "pkg"], vec![npm]),
        ("env", vec!["-C", "/w", "npx", "pkg"], vec![npm]),
        (
            "env",
            vec!["--chdir=/w", "--unset", "X", "npx", "pkg"],
            vec![npm],
        ),
        ("env", vec!["-", "npx", "pkg"], vec![npm]),
        ("env", vec!["--ignore-signal=PIPE", "npx", "pkg"], vec![npm]),
        ("env", vec!["--frobnicate", "npx", "pkg"], vec![opaque]),
        ("env", vec!["-x", "npx", "pkg"], vec![opaque]),
        ("timeout", vec!["30", "npx", "pkg"], vec![npm]),
        (
            "timeout",
            vec!["-k", "5", "-s", "KILL", "30", "npx", "pkg"],
            vec![npm],
        ),
        (
            "timeout",
            vec!["--foreground", "30", "npx", "pkg@1.0.0"],
            vec![],
        ),
        ("timeout", vec!["30"], vec![]),
        ("nice", vec!["-n", "5", "npx", "pkg"], vec![npm]),
        ("nice", vec!["-10", "npx", "pkg"], vec![npm]),
        ("nice", vec!["--adjustment=5", "npx", "pkg"], vec![npm]),
        ("nohup", vec!["npx", "pkg"], vec![npm]),
        ("stdbuf", vec!["-oL", "-e", "0", "npx", "pkg"], vec![npm]),
        ("stdbuf", vec!["--output=L", "npx", "pkg"], vec![npm]),
        ("setsid", vec!["-fw", "npx", "pkg"], vec![npm]),
        ("corepack", vec!["pnpm@9.1.0", "dlx", "pkg"], vec![npm]),
        ("corepack", vec!["npx", "pkg@1.0.0"], vec![]),
        ("corepack", vec!["yarn", "dlx", "pkg"], vec![npm]),
        // One level only: a wrapper inside a wrapper is opaque.
        (
            "timeout",
            vec!["5", "env", "npx", "pkg@1.0.0"],
            vec![opaque],
        ),
        ("env", vec!["nice", "npx", "pkg@1.0.0"], vec![opaque]),
        ("nohup", vec!["sh", "-c", "x"], vec![opaque]),
        ("nohup", vec!["--frobnicate", "npx"], vec![opaque]),
    ];
    for (command, list, expected) in cases {
        assert_eq!(rules(command, &list), expected, "{command} {list:?}");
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

/// A literal value of a deny-listed variable is `execution-env`; the
/// finding names the variable, never the value; forwarded values are the
/// user's own and not a finding.
#[test]
fn execution_env_names_the_variable_only() {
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
fn audit_rules_and_env_deny_list_match_the_contract() {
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

/// Case-insensitive filesystems run `NPX` or `Bash.EXE` as `npx` and
/// `bash`: the rules match the command basename case-insensitively and
/// without a Windows executable suffix.
#[test]
fn command_names_match_case_insensitively() {
    let npm = "unpinned-npm-package";
    let opaque = "opaque-command";
    let image = "unpinned-container-image";
    let cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        ("NPX", vec!["pkg"], vec![npm]),
        ("Npx", vec!["-y", "pkg@latest"], vec![npm]),
        ("C:\\node\\NPX.CMD", vec!["pkg"], vec![npm]),
        ("C:\\node\\npx.bat", vec!["pkg"], vec![npm]),
        ("/usr/bin/Bash", vec!["-c", "x"], vec![opaque]),
        ("BASH.EXE", vec!["-lc", "x"], vec![opaque]),
        ("Env", vec!["SH", "-c", "x"], vec![opaque]),
        ("Docker.exe", vec!["run", "img"], vec![image]),
        ("NPX", vec!["pkg@1.2.3"], vec![]),
    ];
    for (command, list, expected) in cases {
        assert_eq!(rules(command, &list), expected, "{command} {list:?}");
    }
    let findings = audit_command("NPX", &args(&["pkg"]));
    assert_eq!(findings[0].launcher, "npx");
}

/// A runner option that redirects the registry, the package index or the
/// container daemon is `execution-env`, like the variable it mirrors, in
/// both spellings; the finding names the option, never its value.
#[test]
fn redirect_options_are_execution_env() {
    let env = "execution-env";
    let npm = "unpinned-npm-package";
    let cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        (
            "npx",
            vec!["--registry", "https://r.test", "pkg@1.2.3"],
            vec![env],
        ),
        (
            "npx",
            vec!["--registry=https://r.test", "pkg@1.2.3"],
            vec![env],
        ),
        ("npx", vec!["--userconfig=/u", "pkg@1.2.3"], vec![env]),
        (
            "npx",
            vec!["--registry=https://r.test", "pkg"],
            vec![env, npm],
        ),
        (
            "npm",
            vec!["--registry", "https://r.test", "exec", "pkg@1.2.3"],
            vec![env],
        ),
        (
            "npm",
            vec!["exec", "--registry=https://r.test", "pkg@1.2.3"],
            vec![env],
        ),
        (
            "pnpm",
            vec!["dlx", "--registry", "https://r.test", "pkg@1.2.3"],
            vec![env],
        ),
        (
            "uvx",
            vec!["--index-url", "https://i.test", "pkg==1.0"],
            vec![env],
        ),
        (
            "uvx",
            vec!["--index-url=https://i.test", "pkg==1.0"],
            vec![env],
        ),
        ("uvx", vec!["-i", "https://i.test", "pkg==1.0"], vec![env]),
        (
            "uvx",
            vec!["--extra-index-url", "https://i.test", "pkg==1.0"],
            vec![env],
        ),
        (
            "uvx",
            vec!["--default-index=https://i.test", "pkg==1.0"],
            vec![env],
        ),
        (
            "uvx",
            vec!["--index", "https://i.test", "pkg==1.0"],
            vec![env],
        ),
        ("uvx", vec!["--find-links", "/w", "pkg==1.0"], vec![env]),
        ("uvx", vec!["-f", "/w", "pkg==1.0"], vec![env]),
        (
            "uvx",
            vec!["--config-file", "/c.toml", "pkg==1.0"],
            vec![env],
        ),
        (
            "uv",
            vec!["--config-file", "/c.toml", "tool", "run", "pkg==1.0"],
            vec![env],
        ),
        (
            "pipx",
            vec![
                "run",
                "--pip-args=--index-url=https://i.test",
                "--spec",
                "pkg==1.0",
                "bin",
            ],
            vec![env],
        ),
        (
            "docker",
            vec!["-H", "tcp://h:2375", "run", PINNED_IMAGE],
            vec![env],
        ),
        (
            "docker",
            vec!["--host=tcp://h:2375", "run", PINNED_IMAGE],
            vec![env],
        ),
        (
            "docker",
            vec!["--context=remote", "run", PINNED_IMAGE],
            vec![env],
        ),
        (
            "podman",
            vec!["--url", "ssh://h", "run", PINNED_IMAGE],
            vec![env],
        ),
        (
            "podman",
            vec!["--connection", "remote", "container", "run", PINNED_IMAGE],
            vec![env],
        ),
        // Options that do not redirect stay unflagged.
        ("uvx", vec!["--python", "3.12", "pkg==1.0"], vec![]),
        ("npx", vec!["--cache", "/c", "pkg@1.2.3"], vec![]),
        ("docker", vec!["run", "-c", "512", PINNED_IMAGE], vec![]),
    ];
    for (command, list, expected) in cases {
        let mut expected: Vec<&str> = expected;
        expected.sort_unstable();
        let mut found = rules(command, &list);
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

/// An interpreter running inline code is opaque like `sh -c`; a script
/// file is not audited.
#[test]
fn interpreter_inline_code_is_opaque() {
    let opaque = "opaque-command";
    let npm = "unpinned-npm-package";
    let cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        ("python3", vec!["-c", "import os"], vec![opaque]),
        ("python", vec!["-c", "x"], vec![opaque]),
        ("python3.12", vec!["-Ic", "x"], vec![opaque]),
        ("python3", vec!["-W", "ignore", "-c", "x"], vec![opaque]),
        ("python3", vec!["-Wignore", "-u", "-c", "x"], vec![opaque]),
        ("python3", vec!["-X", "dev", "-c", "x"], vec![opaque]),
        ("py", vec!["-3.12", "-c", "x"], vec![opaque]),
        ("pypy3", vec!["-c", "x"], vec![opaque]),
        ("python3", vec!["--frob", "x", "-c", "y"], vec![opaque]),
        ("python3", vec!["server.py", "-c", "config.yml"], vec![]),
        ("python3", vec!["-m", "mcp_server", "-c", "x"], vec![]),
        ("python3", vec!["-u", "server.py"], vec![]),
        ("node", vec!["-e", "require('x')"], vec![opaque]),
        ("node", vec!["--eval", "x"], vec![opaque]),
        ("node", vec!["--eval=x"], vec![opaque]),
        ("node", vec!["-p", "x"], vec![opaque]),
        ("node", vec!["--print", "x"], vec![opaque]),
        (
            "node",
            vec!["--require", "./hook.js", "-e", "x"],
            vec![opaque],
        ),
        (
            "node",
            vec!["--experimental-strip-types", "-e", "x"],
            vec![opaque],
        ),
        ("nodejs", vec!["-e", "x"], vec![opaque]),
        ("node", vec!["server.js", "-e", "x"], vec![]),
        ("node", vec!["--enable-source-maps", "server.js"], vec![]),
        ("bun", vec!["-e", "x"], vec![opaque]),
        ("bun", vec!["--eval", "x"], vec![opaque]),
        ("bun", vec!["x", "pkg"], vec![npm]),
        ("bun", vec!["run", "server.ts"], vec![]),
        ("deno", vec!["eval", "x"], vec![opaque]),
        ("deno", vec!["-q", "eval", "x"], vec![opaque]),
        ("deno", vec!["run", "-A", "server.ts"], vec![]),
        ("ruby", vec!["-e", "x"], vec![opaque]),
        ("ruby", vec!["-I", "lib", "-e", "x"], vec![opaque]),
        ("ruby", vec!["-x", "-e", "x"], vec![opaque]),
        ("ruby", vec!["server.rb"], vec![]),
        ("perl", vec!["-e", "x"], vec![opaque]),
        ("perl", vec!["-E", "say 1"], vec![opaque]),
        ("perl", vec!["-Ilib", "-Mstrict", "-e", "x"], vec![opaque]),
        ("perl", vec!["-ne", "print"], vec![opaque]),
        ("perl", vec!["server.pl"], vec![]),
        ("php", vec!["-r", "x"], vec![opaque]),
        ("php", vec!["server.php"], vec![]),
        ("lua", vec!["-e", "x"], vec![opaque]),
        ("Rscript", vec!["-e", "x"], vec![opaque]),
        ("osascript", vec!["-e", "x"], vec![opaque]),
        ("cmd", vec!["/c", "npx", "pkg@1.0.0"], vec![opaque]),
        ("cmd.exe", vec!["/d", "/C", "x"], vec![opaque]),
        ("cmd", vec!["/k", "x"], vec![opaque]),
        ("pwsh", vec!["-Command", "x"], vec![opaque]),
        ("pwsh", vec!["-c", "x"], vec![opaque]),
        (
            "pwsh",
            vec!["-NoProfile", "-EncodedCommand", "eAA="],
            vec![opaque],
        ),
        (
            "powershell.exe",
            vec!["-ExecutionPolicy", "Bypass", "-e", "eAA="],
            vec![opaque],
        ),
        ("powershell", vec!["Get-Process"], vec![opaque]),
        (
            "powershell",
            vec!["-ExecutionPolicy", "Bypass", "-File", "s.ps1"],
            vec![],
        ),
        ("pwsh", vec!["-NoProfile", "s.ps1"], vec![]),
        // Through a wrapper, and case-insensitively.
        ("env", vec!["A=1", "python3", "-c", "x"], vec![opaque]),
        ("PYTHON3.EXE", vec!["-c", "x"], vec![opaque]),
    ];
    for (command, list, expected) in cases {
        assert_eq!(rules(command, &list), expected, "{command} {list:?}");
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
    ("deno", &["run", "-A", "npm:@scope/pkg@1.2.3/bin"], &[]),
    ("deno", &["run", "jsr:@std/http@1.0.0/file-server"], &[]),
    ("deno", &["run", "npm:pkg"], &[NPM]),
    ("deno", &["run", "NPM:pkg@^1.2.3"], &[NPM]),
    ("deno", &["run", "jsr:@std/http/file-server"], &[NPM]),
    ("deno", &["run", "--allow-net", "--config", "deno.json", "npm:pkg@latest"], &[NPM]),
    ("deno", &["-q", "run", "-A", "--", "npm:pkg"], &[NPM]),
    ("deno", &["run", "--frob", "x.ts", "npm:pkg@1.2.3"], &[UNPARSED]),
    ("deno", &["run", "-A", "server.ts", "npm:pkg"], &[]),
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

const OPAQUE: &str = "opaque-command";
const VCS: &str = "unpinned-vcs-spec";
const NPM: &str = "unpinned-npm-package";
const PYTHON: &str = "unpinned-python-package";
const UNPARSED: &str = "unparsed-launcher";

#[test]
fn interpreter_forms_are_audited() {
    for (command, list, expected) in INTERPRETER_FORMS.iter().chain(INTERPRETER_ADDITIONS) {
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
}
