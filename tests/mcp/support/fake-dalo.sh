#!/bin/sh
# A fake `dalo` for dalo-mcp's tests. dalo-mcp only ever runs `dalo --version`; any
# other call fails with exit 98, so a test sees it in the call log.
#
# The behaviour comes from `<root>/fake-dalo-mode` (default `ok`): `ok`
# prints `dalo 1.10.0`, `fail` exits 1, `garbage` prints a canary instead of
# a version. Every call is recorded in `<root>/fake-dalo.log`. It prints a
# canary on stderr, which dalo-mcp must drain and drop.
#
# It refuses to run (exit 97) unless `$HOME` is `<root>/home` of a test root:
# a directory in the system temp directory that holds the marker
# `.dalo-mcp-test-root`. Tests run it with a `PATH` that holds only the fake
# itself, so it uses shell builtins only.
refuse() {
  echo "fake dalo refuses to run: $1" >&2
  exit 97
}
[ -n "$HOME" ] || refuse "HOME is unset"
temp=$(cd "${TMPDIR:-/tmp}" 2>/dev/null && pwd -P) || refuse "no temp dir"
root=${HOME%/*}
[ -f "$root/.dalo-mcp-test-root" ] || refuse "HOME is not inside a dalo-mcp test root"
case "$root/" in
  "$temp"/*) ;;
  *) refuse "HOME is not inside the system temp directory" ;;
esac
echo "$*" >> "$root/fake-dalo.log"
mode=ok
if [ -f "$root/fake-dalo-mode" ]; then
  IFS= read -r mode < "$root/fake-dalo-mode" || [ -n "$mode" ]
fi
echo "CANARY_FAKE_DALO_STDERR" >&2
case "$*" in
  --version)
    case "$mode" in
      fail) exit 1 ;;
      garbage) echo "dalo CANARY_FAKE_DALO_STDOUT" ;;
      *) echo "dalo 1.10.0" ;;
    esac
    ;;
  *)
    echo "fake dalo: unexpected call" >&2
    exit 98
    ;;
esac
