#!/bin/sh
# Builds rbx.exe and puts it where a shell (PATH) looks for it; the kit app and the Roxtra helper still call it live.exe. A copy that
# still watches a game keeps its old file.
set -e
cd "$(dirname "$0")"
cargo build --release
to="$LOCALAPPDATA/live"
mkdir -p "$to"
rm -f "$to"/old-*.exe 2>/dev/null || true
bin="$HOME/.cargo/bin"
# What keeps the guard ends by the hand of its own version: it is another program in each. Test players are never stopped for this (they were,
# on 26 Dec 2026, in the second in which another chat had started them): with one up, nothing is installed
if [ -f "$to/rbx.exe" ]; then
	who=$("$to/rbx.exe" guard --json)
	case $who in
	*'"players":[]'*) ;;
	*) echo "not installed: a test player is up, or rbx does not answer"; exit 1 ;;
	esac
	guard=$([ ! -f "$to/guard" ] || echo on)
	trap '[ -z "$guard" ] || "$to/rbx.exe" guard on' EXIT # however this ends, his switch stays as it was
	"$to/rbx.exe" guard off
	off() { "$to/rbx.exe" guard --json | grep -q '"state":"off"'; }
	for _ in $(seq 40); do off && break; sleep 1; done
	# The host of the version before may stay as long as he plays. It would keep the lock from the new one, and not understand the new calls
	off || { echo "not installed: a host of the version before still runs. Has the owner Roblox open? Try again once he has closed it"; exit 1; }
fi
for exe in "$to/rbx.exe" "$to/live.exe" "$bin/rbx.exe" "$bin/live.exe"; do
	[ ! -f "$exe" ] || mv "$exe" "$to/old-$$-$(basename "$(dirname "$exe")")-$(basename "$exe")"
done
cp target/release/rbx.exe "$to/rbx.exe"
for also in "$to/live.exe" "$bin/rbx.exe" "$bin/live.exe"; do ln "$to/rbx.exe" "$also"; done
echo "ok: $to/rbx.exe"
