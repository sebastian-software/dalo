#!/bin/sh
# A fake `codex` for dalo-mcp's tests. Every call is recorded
# in `$CODEX_HOME/fake-codex.log` (its working directory in
# `$CODEX_HOME/fake-codex-cwd.log`), so tests need no environment variables.
# The CANARY strings stand for foreign secrets: none of them may ever reach
# dalo-mcp's output or store. It also echoes its arguments to stderr, which
# dalo-mcp must drain and drop.
#
# `--version` prints the verified version `codex-cli 0.165.0`, and
# `mcp list --json` a fixed list with a canary in a stdio entry.
# dalo-mcp runs only `codex --version` and `codex mcp list --json`; any
# other argument vector (extra, missing, reordered or merged arguments) is a
# broken invocation contract: the fake logs it as `unexpected: ...` and exits
# 98 without output, so the calling test fails.
#
# Like the fake `claude`, it refuses to run (exit 97) unless `$CODEX_HOME`
# lies in a test root: a directory in the system temp directory that holds
# the marker `.dalo-mcp-test-root`, one level up (`<root>/codex`) or two
# (`$HOME/.codex` with `HOME=<root>/home`). So it never touches a real
# Codex home.
#
# Tests run it with a `PATH` that holds only the fake itself, so it uses
# shell builtins only.
refuse() {
  echo "fake codex refuses to run: $1" >&2
  exit 97
}
# dalo-mcp must pass the resolved CODEX_HOME.
[ -n "$CODEX_HOME" ] || refuse "CODEX_HOME is unset"
temp=$(cd "${TMPDIR:-/tmp}" 2>/dev/null && pwd -P) || refuse "no temp dir"
# The resolved CODEX_HOME; when it does not exist, its resolved parent.
home=$(cd "$CODEX_HOME" 2>/dev/null && pwd -P) ||
  home="$(cd "${CODEX_HOME%/*}" 2>/dev/null && pwd -P)/${CODEX_HOME##*/}" ||
  refuse "CODEX_HOME cannot be resolved"
root=
for candidate in "${home%/*}" "${home%/*/*}"; do
  if [ -n "$candidate" ] && [ -f "$candidate/.dalo-mcp-test-root" ]; then
    root=$candidate
    break
  fi
done
[ -n "$root" ] || refuse "CODEX_HOME is not inside a dalo-mcp test root"
case "$root/" in
  "$temp"/*) ;;
  *) refuse "CODEX_HOME is not inside the system temp directory" ;;
esac
echo "called: $*" >> "$CODEX_HOME/fake-codex.log"
echo "$PWD" >> "$CODEX_HOME/fake-codex-cwd.log"
echo "CANARY_FAKE_CODEX_STDERR" >&2
echo "args: $*" >&2
if [ "$#" -eq 1 ] && [ "$1" = --version ]; then
  echo "codex-cli 0.165.0"
  exit 0
fi
if [ "$#" -ne 3 ] || [ "$1" != mcp ] || [ "$2" != list ] || [ "$3" != --json ]; then
  echo "unexpected: $*" >> "$CODEX_HOME/fake-codex.log"
  echo "fake codex: unexpected arguments" >&2
  exit 98
fi
printf '%s\n' \
  '[' \
  '  {"name": "stdio1", "transport": {"type": "stdio", "env": {"TOKEN": "CANARY_FAKE_CODEX_STDOUT"}}, "auth_status": "unsupported"},' \
  '  {"name": "oauth1", "transport": {"type": "streamable_http"}, "auth_status": "not_logged_in"},' \
  '  {"name": "oauth2", "transport": {"type": "streamable_http"}, "auth_status": "o_auth"},' \
  '  {"name": "bearer1", "transport": {"type": "streamable_http"}, "auth_status": "bearer_token"},' \
  '  {"name": "odd1", "auth_status": "unknown"}' \
  ']'
