#!/bin/sh
# O7. Only the test listener and its disposable client are public.
set -eu
cd "$(dirname "$0")/.."
umask 077
sha=$(git rev-parse HEAD)
toolchain=$(rustc --version)
case $(uname -s) in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) echo 'unsupported OS' >&2; exit 1 ;;
esac

not_tested() {
    echo 'NOT TESTED: needs a second user' >&2
    echo 'Run scripts/peer-uid-refusal.sh in a macOS terminal with sudo, or as Linux root with setpriv and nobody.' >&2
    exit 2
}

server_uid=$(id -u)
work=$(mktemp -d /tmp/deve-peer.XXXXXXXX)
server=
cleanup() {
    if [ -n "$server" ]; then
        kill "$server" 2>/dev/null || :
        wait "$server" 2>/dev/null || :
    fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

cargo test --locked -p deve --test host_rows --no-run --message-format=json >"$work/build"
binary=$(python3 - "$work/build" <<'PY'
import json, sys
with open(sys.argv[1]) as stream:
    paths = [m["executable"] for m in map(json.loads, stream)
             if m["reason"] == "compiler-artifact" and m["target"]["name"] == "host_rows"
             and m.get("executable")]
[path] = paths
print(path)
PY
)
cp "$binary" "$work/test"
chmod 755 "$work/test"
chmod 711 "$work"

as_peer() {
    if [ "$os" = linux ] && [ "$server_uid" = 0 ]; then
        setpriv --reuid="$client_uid" --regid="$client_gid" --clear-groups "$@"
    elif [ "$os" = macos ]; then
        [ -t 0 ] || not_tested
        sudo -u nobody "$@"
    else
        sudo -n -u nobody "$@"
    fi
}

run_case() {
    dir=$work/$1
    mkdir "$dir"
    chmod 711 "$dir"
    : >"$dir/verdict"
    chmod 622 "$dir/verdict"
    ROW_DIR=$dir ROW_CASE=$1 ROW_UID=$2 "$work/test" --ignored --exact ipc_peer_uid_refusal_server --nocapture &
    server=$!
    # The server atomically publishes the pathname only after ready.
    remaining=30
    while [ ! -s "$dir/path" ]; do
        kill -0 "$server" 2>/dev/null && [ "$remaining" -gt 0 ] || {
            echo 'server failed to publish within 30 seconds' >&2
            exit 1
        }
        remaining=$((remaining - 1))
        sleep 1
    done
    chmod 644 "$dir/path"
    role=$1
    set -- env ROW_DIR="$dir" ROW_UID="$2" "$work/test" --ignored --exact ipc_peer_uid_refusal_client --nocapture
    if [ "$role" = control ]; then
        "$@"
    else
        as_peer "$@" || {
            result=$?
            # A failing Rust assertion is a test failure, even before verdict.
            [ "$result" -eq 101 ] || not_tested
            exit "$result"
        }
    fi
    wait "$server"
    server=
}

run_case control "$server_uid"
client_uid=$(id -u nobody) || not_tested
client_gid=$(id -g nobody) || not_tested
[ "$client_uid" != "$server_uid" ] || not_tested
# Darwin may present nobody as -2. Peer credentials contain an unsigned uid_t.
client_uid=$((client_uid & 4294967295))
run_case foreign "$client_uid"

out=target/acceptance/$sha/p6-3
mkdir -p "$out"
python3 - "$sha" "$toolchain" "$os" "$client_uid" "$server_uid" <<'PY' >"$out/ipc_peer_uid_refusal-$os.json"
import json, sys
sha, toolchain, os, client, server = sys.argv[1:]
print(json.dumps(dict(source_sha=sha, toolchain=toolchain, os=os,
    command="scripts/peer-uid-refusal.sh", exit_code=0, verdict="RAN PASS",
    client_uid=int(client), server_uid=int(server))))
PY
cat "$out/ipc_peer_uid_refusal-$os.json"
