#!/bin/sh
# O7: a host refuses a peer whose UID is not its own, before it reads a byte.
# The command of the matrix row ipc_peer_uid_refusal (run with
# `check --row ipc_peer_uid_refusal`, which records the artifact). It needs a
# second user: as Linux root with setpriv, or on macOS with a cached sudo
# ticket (run sudo -v in the same terminal first). Without one it exits 2,
# which the matrix reports as NOT TESTED, never as a pass.
# Only the test listener and its disposable client are public.
set -eu
cd "$(dirname "$0")/.."
umask 077
case $(uname -s) in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) echo 'unsupported OS' >&2; exit 1 ;;
esac

not_tested() {
    echo 'NOT TESTED: needs a second user' >&2
    echo 'On macOS run sudo -v in this terminal, then check --row ipc_peer_uid_refusal; on Linux run it as root with setpriv and nobody.' >&2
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
# The one compiler-artifact line of the test target carries its executable.
binary=$(sed -n 's/.*"name":"host_rows".*"executable":"\([^"]*\)".*/\1/p' "$work/build")
[ -n "$binary" ] && [ "$(printf '%s\n' "$binary" | wc -l)" -eq 1 ] || {
    echo 'cannot find the host_rows test executable' >&2
    exit 1
}
cp "$binary" "$work/test"
chmod 755 "$work/test"
chmod 711 "$work"

as_peer() {
    if [ "$os" = linux ] && [ "$server_uid" = 0 ]; then
        setpriv --reuid="$client_uid" --regid="$client_gid" --clear-groups "$@"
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
echo "ipc_peer_uid_refusal $os: server uid $server_uid refused client uid $client_uid and served itself"
