# Install Dalo With an Agent

You are helping a user who asked to install Dalo, the agent skill manager
from Sebastian Software. The official website is https://dalo.sh and the source
repository is https://github.com/sebastian-software/dalo. The npm launcher is
named `getdalo`; it runs the same Dalo binary.

Complete the normal setup with the bundled Dalo assistant available in the
user's current agent. No preinstalled Dalo skill or second skill manager is
needed. If the user explicitly wants only the CLI, respect that scope. A request
to install Dalo does not also request migration of existing skills.

Start by checking the existing binary, store, and relevant skill folders. Reuse
what is already configured. Keep the selected store explicit with `--store`
when custom paths or `DALO_STORE` are involved. Do not initialize over a broken
store, switch installation channels unnecessarily, or replace a foreign skill.
Use the current agent as the intended target when the conversation identifies
it; ask only when the agent or installation scope is ambiguous.

## Constraints

- Only install on macOS or Linux.
- Only Apple Silicon Macs are supported. If `uname -m` reports `x86_64` on
  Darwin, stop: the Intel macOS build was discontinued with Dalo 1.0, and both
  the installer and Homebrew will refuse. Tell the user that `cargo install dalo`
  is the remaining path, because it compiles from source.
- Do not modify shell startup files automatically.
- Link only the intended agent target. Reuse the target established by the request
  or conversation; ask if that choice is unresolved.
- On macOS with Homebrew, prefer the official
  `sebastian-software/tap/dalo` formula.
- On Debian or Ubuntu with `amd64` or `arm64`, prefer the `.deb` only when the
  selected GitHub release includes a matching package and its checksum; verify
  the Sigstore bundle when Cosign is installed. Otherwise, use the hosted
  installer.
- Otherwise, prefer the official installer at `https://dalo.sh/install.sh`.
- The installer always verifies the release checksum and additionally verifies
  Sigstore provenance when `cosign` is available.
- Verify the binary with `dalo --version`; run `dalo doctor` after a store exists.
- Read `dalo assistant install --help` to check bundle support. Older releases may
  need a binary upgrade or the [standalone skill route](https://dalo.sh/docs/assistant.html).

## Steps

1. Detect the platform:

   ```sh
   uname -s
   uname -m
   ```

2. Install the latest release. On macOS with Homebrew:

   ```sh
   brew install sebastian-software/tap/dalo
   ```

   ### Debian packages

   On Debian or Ubuntu with `amd64` or `arm64`, first check the selected GitHub
   release for a matching `.deb`, `.deb.sha256`, and `.deb.sigstore.json` asset.
   Older releases may not include Debian packages yet; if any matching asset is
   missing, use the hosted installer below. The GNU packages require glibc 2.23 or newer and declare Git as a dependency. Verify the checksum and, when
   Cosign is installed, the Sigstore bundle before installing. This is a
   downloaded package, not an apt repository; use the same steps with the new
   release package when upgrading.

   ```sh
   VERSION=REPLACE_WITH_RELEASE_VERSION
   ARCH="$(dpkg --print-architecture)" # amd64 or arm64
   PACKAGE="dalo_${VERSION}_${ARCH}.deb"
   BASE_URL="https://github.com/sebastian-software/dalo/releases/download/dalo-v${VERSION}"

   curl -fLO "${BASE_URL}/${PACKAGE}"
   curl -fLO "${BASE_URL}/${PACKAGE}.sha256"
   sha256sum -c "${PACKAGE}.sha256"
   # If Cosign is installed, also fetch ${PACKAGE}.sigstore.json and run:
   # cosign verify-blob "$PACKAGE" --bundle "${PACKAGE}.sigstore.json" \
   #   --certificate-identity-regexp '^https://github\.com/sebastian-software/dalo/\.github/workflows/publish\.yml@refs/heads/main$' \
   #   --certificate-oidc-issuer 'https://token.actions.githubusercontent.com'
   sudo apt install "./${PACKAGE}"
   ```

   Otherwise, use the hosted installer:

   ```sh
   curl -fsSL https://dalo.sh/install.sh | sh
   ```

   For environments that require strict Sigstore provenance verification and
   have Homebrew available, install Cosign and make verification mandatory:

   ```sh
   brew install cosign
   curl -fsSL https://dalo.sh/install.sh | DALO_VERIFY=required sh
   ```

   Without Homebrew, follow the official
   [Cosign installation guide](https://docs.sigstore.dev/cosign/system_config/installation/).

   Or, when the user manages command-line tools with mise, install the GitHub
   release through its GitHub Releases backend:

   ```sh
   mise use -g github:sebastian-software/dalo
   ```

   On NixOS or another system with Nix, build Dalo from its source and
   locked Rust dependencies:

   ```sh
   nix profile install github:sebastian-software/dalo
   ```

   The Nix package includes Git, which Dalo uses for source operations.
   Upgrade that profile entry with `nix profile upgrade dalo`.

   When the user manages CLI tools through Node.js 22.19 or newer, the npm launcher
   is also supported. It verifies release checksums and caches the downloaded
   binary under `~/.cache/dalo`:

   ```sh
   npx getdalo --version
   # or: npm install --global getdalo
   ```

   If the user wants a custom location, set `DALO_INSTALL_DIR`:

   ```sh
   curl -fsSL https://dalo.sh/install.sh | DALO_INSTALL_DIR="$HOME/.local/bin" sh
   ```

   ### Installer environment variables

   - `DALO_VERSION` selects a release. Use `dalo-v<version>`, `v<version>`, or `<version>`.
   - `DALO_INSTALL_DIR` changes the binary destination (default: `~/.local/bin`).
   - `DALO_VERIFY=required` requires Sigstore provenance verification; `auto` is the default.
   - `DALO_LINUX_LIBC=gnu|musl` overrides Linux libc detection.
   - `DALO_TARGET` overrides platform detection when non-empty. Use only a
     published target: `x86_64-unknown-linux-gnu`,
     `aarch64-unknown-linux-gnu`, `x86_64-unknown-linux-musl`,
     `aarch64-unknown-linux-musl`, or `aarch64-apple-darwin`. An unset or empty
     value uses detection; an unrecognized value fails when the corresponding
     release archive is fetched, with a `dalo installer:` error that names the
     published targets.

3. Ensure the install directory is on `PATH` for this session:

   ```sh
   export PATH="$HOME/.local/bin:$PATH"
   ```

4. Verify the binary and check the bundled assistant capability:

   ```sh
   dalo --version
   dalo assistant install --help
   ```

   If the capability is missing, upgrade through the existing installation
   channel or follow the standalone skill route linked above. Do not report the
   assistant as installed just because the binary works.

5. Let Dalo create a missing store. The first normal run creates `~/.dalo`, so a
   bare `dalo` is enough; `dalo init` is the explicit form for a sandbox or a
   project. For an existing store, read `status --json` and `doctor --json`
   instead and resolve incompatible or malformed state first.

   ```sh
   dalo
   ```

6. Detect available agent targets and link the intended one:

   ```sh
   dalo target detect --json
   dalo target link codex
   ```

   `codex` is an example. Use `claude`, `cursor`, `openclaw`, `hermes`,
   `opencode`, or `antigravity` for those agents, or `dalo target link generic /path/to/skills`
   for an explicit directory. Reuse an existing target's configured path. Do
   not repoint an existing target or turn project-only skills into global skills
   by accident.

7. Verify the bundled assistant after setup:

   ```sh
   dalo --json assistant status
   ```

   Current releases prepare the matching packaged skill on the first normal
   invocation, including JSON calls. No separate `init`, assistant install, or
   whole-store sync is needed for the companion. The default global store
   delivers it to existing known agent skill directories without enrolling
   those folders for other skills; custom stores use already linked targets.
   Later normal calls verify it against the running package.
   `DALO_ASSISTANT_CHECK=never` disables automatic setup. A blocked or external
   assistant is a preservation case; inspect the report before changing it.

   For an older supporting release or explicit recovery, preview and run:

   ```sh
   dalo --dry-run --json assistant install
   dalo --json assistant install
   dalo --dry-run --json sync
   dalo --json sync --check
   ```

   Run a whole-store sync only after checking the preview. On an existing store,
   sync can affect every linked agent and fetch tracking team sources; its dry
   run does not fetch. Resolve effects outside the requested setup before
   applying them. An unmanaged `dalo` folder or foreign symlink is a conflict,
   not permission to overwrite it. Preserve customized bundles and keep the
   working installation while explaining any handover needed.

   Inspect the resulting `dalo/SKILL.md` and references in the intended agent's
   folder. The agent can read that file to continue this conversation immediately.
   Confirm native discovery on the next turn, reloading the skill list or
   starting a new session only if the host requires it.

8. Only if the user also asks to try a catalog, select one skill from
   [Sebastian's skill catalog](https://github.com/sebastian-software/skills.sebastian-software.com),
   then review and grant only the approval covered by the user's request:

   ```sh
   dalo source add-catalog sebastian https://github.com/sebastian-software/skills.sebastian-software.com.git
   dalo source inspect sebastian
   dalo source select sebastian effective-web
   dalo approve skill sebastian:effective-web
   dalo sync
   ```

   `dalo source inspect sebastian` lists what the catalog currently publishes.
   Select a name from that list: a name the catalog does not carry fails with
   exit `1` and prints the known ones.

9. Run a final health check and report the binary version, store, assistant
   location, and any remaining conflicts:

   ```sh
   dalo status --json
   dalo doctor --json
   ```

   Explain that the user can keep managing Dalo through this agent. Give useful
   next requests: “What skills do I have?”, “Add my team's skill repository,”
   and “Update my skills and show me what changed.” Explain how to select or
   invoke the Dalo skill in the current host, noting any required skill reload.
   Keep command syntax in the background unless the user asks for it. Offer
   the next step without adding sources, granting approvals, or migrating skills
   beyond the installation request.

   Explain why conversation and control go together: the agent handles Dalo's
   commands and reports; Dalo enforces approval, audit, and ownership checks on
   its operations. Decisions about source trust, approvals, and risk remain with
   the user. Link the [security overview](https://dalo.sh/docs/security.html)
   for the checks and their limits, without claiming that Dalo sandboxes the
   agent's other actions or guarantees that skills are safe.

## Notes

- Dalo shells out to `git` for source operations, so `git` must be on `PATH`.
- Windows is not supported natively. Recommend WSL for Windows users; native
  Windows is tracked as
  [issue #830](https://github.com/sebastian-software/dalo/issues/830).
- Intel Macs are not supported. Dalo 0.16.0 is the last release with an Intel
  macOS archive; do not pin an older version to work around this.
- If the installer cannot resolve a release or checksum, stop and show the error instead of downloading from an unofficial mirror.
- If the install directory is not on `PATH`, the installer prints the exact export command for the current shell.
- To remove a cached npm binary, delete `~/.cache/dalo`; uninstall a global
  launcher with `npm uninstall --global getdalo`.

## Manual Release Archives

Use the archive matching the machine from the
[latest GitHub release](https://github.com/sebastian-software/dalo/releases/latest).
Set `VERSION` without the leading `v` and choose one of the published targets:
`aarch64-apple-darwin`, `x86_64-unknown-linux-gnu`,
`aarch64-unknown-linux-gnu`, `x86_64-unknown-linux-musl`, or
`aarch64-unknown-linux-musl`.

```sh
VERSION=REPLACE_WITH_RELEASE_VERSION
TARGET=aarch64-apple-darwin
PACKAGE="dalo-${VERSION}-${TARGET}"
ARCHIVE="${PACKAGE}.tar.gz"
BASE_URL="https://github.com/sebastian-software/dalo/releases/download/dalo-v${VERSION}"

curl -fLO "${BASE_URL}/${ARCHIVE}"
curl -fLO "${BASE_URL}/${ARCHIVE}.sha256"
shasum -a 256 -c "${ARCHIVE}.sha256" # macOS
# sha256sum -c "${ARCHIVE}.sha256"   # Linux
tar xzf "$ARCHIVE"
mkdir -p "$HOME/.local/bin"
install -m 0755 "$PACKAGE/dalo" "$HOME/.local/bin/dalo"
```

Do not install an archive when checksum verification fails. Verify the result
with `$HOME/.local/bin/dalo --version`.

## Shell Completions and Man Page

Each release archive contains generated Bash, Zsh, and Fish completions plus a
`dalo(1)` man page. Install only the files used by the local shell:

```sh
mkdir -p "$HOME/.local/share/bash-completion/completions"
install -m 0644 "$PACKAGE/completions/dalo.bash" \
  "$HOME/.local/share/bash-completion/completions/dalo"

mkdir -p "$HOME/.zfunc"
install -m 0644 "$PACKAGE/completions/_dalo" "$HOME/.zfunc/_dalo"

mkdir -p "$HOME/.config/fish/completions"
install -m 0644 "$PACKAGE/completions/dalo.fish" \
  "$HOME/.config/fish/completions/dalo.fish"

mkdir -p "$HOME/.local/share/man/man1"
install -m 0644 "$PACKAGE/man/man1/dalo.1" \
  "$HOME/.local/share/man/man1/dalo.1"
```

For Zsh, ensure `$HOME/.zfunc` is in `fpath` before the shell runs `compinit`.
Do not modify shell startup files without the user's confirmation.

For a Cargo or source install, generate the same files with
`dalo completions <bash|zsh|fish>` and `dalo manpage`.

## Upgrades and Removal

Upgrade by repeating the original installation method: `brew upgrade dalo`, a
fresh hosted-installer run, `npm update --global getdalo`,
`cargo install dalo --locked`, or a newly downloaded and verified release
archive. Dalo never updates its own executable.

Before removing the store or binary, follow the
[uninstall guide](https://dalo.sh/docs/uninstall.html)
so owned target links and instruction blocks are cleaned up safely.
