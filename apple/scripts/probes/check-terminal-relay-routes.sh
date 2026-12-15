#!/usr/bin/env bash
#
# Checks what core ADR 0136 rests on: a terminal client reaches the server through the app's loopback relay and keeps
# the server's name for TLS where it can.
#
# terminal-relay-routes/relay.swift binds and accepts as the macOS app's SSH tunnel does and copies bytes to a server
# on this Mac. The servers are Homebrew's PostgreSQL, Redis and MariaDB, each with TLS on a certificate for
# db.relay.test from a CA made here. Each line names a case and passes when the client behaves as the planner
# assumes:
# - the relay accepts a client it started itself and one it did not, and a TCP socket names no peer process;
# - psql with host=db.relay.test and hostaddr=127.0.0.1 verifies the name and finds its pgpass line by that name and
#   the relay's port; with host=127.0.0.1 it refuses the certificate;
# - redis-cli with --tls and --sni connects through the relay and checks the chain only, under any SNI name;
# - MariaDB's client with --ssl-verify-server-cert dialling 127.0.0.1, ::1 or a socket checks the chain and skips the
#   name, and with no CA forgives an untrusted chain there: it keeps Required and Verify CA and loses Verify Identity.
#   Dialling `localhost` over TCP it checks the name.
# It is a probe, not a test: no CI job has these servers.
#
# Usage: scripts/probes/check-terminal-relay-routes.sh
# PG_BIN, MARIADB_BIN and REDIS_BIN name other Homebrew prefixes' bin folders.
#
# Exits 1 when a case misses, 2 when a server or the relay cannot start. Every process it starts ends with it: the
# EXIT trap stops them, and a watchdog stops them if the script dies without its trap or runs past LIMIT seconds.

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
HERE="$ROOT/scripts/probes/terminal-relay-routes"
PG_BIN="${PG_BIN:-/opt/homebrew/opt/postgresql@17/bin}"
MARIADB_BIN="${MARIADB_BIN:-/opt/homebrew/opt/mariadb/bin}"
REDIS_BIN="${REDIS_BIN:-/opt/homebrew/opt/redis/bin}"
PSQL="$(command -v psql || true)"
LIMIT=240

WORK="$(mktemp -d "${TMPDIR:-/tmp}/tablepro-relay-probe.XXXXXX")" || exit 2
PIDFILE="$WORK/pids"
: > "$PIDFILE"
SCRIPT_PID=$$

track() { echo "$1" >> "$PIDFILE"; }

stop_all() {
    local pid
    if [ -f "$WORK/pg/postmaster.pid" ]; then
        pid="$(head -1 "$WORK/pg/postmaster.pid")"
        kill -QUIT "$pid" 2> /dev/null
        sleep 1
        kill -9 "$pid" 2> /dev/null
    fi
    while read -r pid; do
        kill -9 "$pid" 2> /dev/null
    done < "$PIDFILE"
}

# Outlives a script killed without its trap, stops what it started, and ends.
(
    trap '' HUP INT
    waited=0
    while kill -0 "$SCRIPT_PID" 2> /dev/null && [ "$waited" -lt "$LIMIT" ]; do
        sleep 1
        waited=$((waited + 1))
    done
    if kill -0 "$SCRIPT_PID" 2> /dev/null; then
        echo "the probe ran past ${LIMIT}s and was stopped" >&2
        kill -TERM "$SCRIPT_PID" 2> /dev/null
        sleep 3
    fi
    [ -d "$WORK" ] || exit 0
    stop_all
    rm -rf "$WORK"
) < /dev/null > /dev/null 2>&1 &
WATCHDOG=$!
# Not reported as a job when the trap stops it.
disown "$WATCHDOG"

# The watchdog goes first: a wait on it would last until it stops this script.
cleanup() {
    trap - EXIT INT TERM HUP
    kill "$WATCHDOG" 2> /dev/null
    stop_all
    wait 2> /dev/null
    rm -rf "$WORK"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP

MISSES=0
pass() { echo "pass  $1"; }
miss() { echo "MISS  $1"; [ -n "${2:-}" ] && echo "      $2"; MISSES=$((MISSES + 1)); }
die() { echo "cannot run: $1" >&2; exit 2; }

# A client gets 20 s: SIGALRM's default action ends it, and the timer survives exec.
limit() { perl -e 'alarm shift; exec @ARGV or exit 127' 20 "$@"; }

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

[ -x "$PG_BIN/postgres" ] && [ -x "$MARIADB_BIN/mariadbd" ] && [ -x "$REDIS_BIN/redis-server" ] && [ -n "$PSQL" ] \
    || die "Homebrew postgresql@17, mariadb, redis and a psql on PATH are needed"

cd "$WORK" || exit 2
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=relay probe CA" -keyout ca.key -out ca.pem 2> /dev/null \
    || die "openssl could not make the CA"
openssl req -newkey rsa:2048 -nodes -subj "/CN=db.relay.test" -keyout server.key -out server.csr 2> /dev/null
printf 'subjectAltName=DNS:db.relay.test\n' > san.ext
openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 2 -extfile san.ext -out server.pem \
    2> /dev/null || die "openssl could not sign the server certificate"
chmod 600 server.key
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=another CA" -keyout other.key -out other.pem 2> /dev/null

xcrun swiftc -O -o relay "$HERE/relay.swift" 2> swiftc.log || die "relay.swift did not compile: $(cat swiftc.log)"

# Kills the relay above 256 MB. A relay that leaked on every read took the Mac down before relay.swift exited on its own.
guard_memory() {
    local rss
    while kill -0 "$1" 2> /dev/null; do
        rss="$(ps -o rss= -p "$1" 2> /dev/null | tr -d ' ')"
        if [ -n "$rss" ] && [ "$rss" -gt 262144 ]; then
            echo "relay $1 passed 256 MB and was killed" >&2
            kill -9 "$1" 2> /dev/null
        fi
        sleep 1
    done
}

# Starts a relay to the port given, in the background, and sets RELAY to the port it listens on. Never call it in a
# command substitution: the relay exits once the shell that started it is gone.
start_relay() {
    local log="relay-$1.log"
    ./relay "$1" < /dev/null > "$log" 2>&1 &
    local relay=$!
    track "$relay"
    guard_memory "$relay" < /dev/null > /dev/null 2>&1 &
    track "$!"
    for _ in $(seq 50); do
        grep -q '^listening ' "$log" 2> /dev/null && break
        sleep 0.1
    done
    RELAY="$(sed -n 's/^listening //p' "$log")"
    [ -n "$RELAY" ] || die "the relay did not listen: $(cat "$log")"
}

# PostgreSQL
PG_PORT="$(free_port)"
"$PG_BIN/initdb" -D pg -U tp --auth=scram-sha-256 --pwfile=<(printf 'relay-secret\n') > pg-init.log 2>&1 \
    || die "initdb failed: $(tail -3 pg-init.log)"
cat >> pg/postgresql.conf << EOF
listen_addresses = '127.0.0.1'
port = $PG_PORT
unix_socket_directories = '$WORK'
ssl = on
ssl_cert_file = '$WORK/server.pem'
ssl_key_file = '$WORK/server.key'
EOF
printf 'hostssl all all 127.0.0.1/32 scram-sha-256\n' > pg/pg_hba.conf
"$PG_BIN/postgres" -D pg < /dev/null > pg.log 2>&1 &
track "$!"
for _ in $(seq 100); do
    "$PG_BIN/pg_isready" -q -h "$WORK" -p "$PG_PORT" && break
    sleep 0.2
done
"$PG_BIN/pg_isready" -q -h "$WORK" -p "$PG_PORT" || die "postgres did not start: $(tail -3 pg.log)"

start_relay "$PG_PORT"
PG_RELAY="$RELAY"
printf 'db.relay.test:%s:*:tp:relay-secret\n' "$PG_RELAY" > pgpass
chmod 600 pgpass

pg_env=(env -i PATH=/usr/bin:/bin HOME="$WORK" PGPASSFILE="$WORK/pgpass" PGSSLMODE=verify-full PGSSLROOTCERT="$WORK/ca.pem")
out="$(limit "${pg_env[@]}" PGHOSTADDR=127.0.0.1 "$PSQL" --host=db.relay.test --port="$PG_RELAY" --username=tp \
    --dbname=postgres -XAtc 'select 1' < /dev/null 2>&1)"
[ "$out" = 1 ] && pass "psql host=db.relay.test hostaddr=127.0.0.1 verify-full, pgpass by name and relay port" \
    || miss "psql through the relay with the server's name" "$out"

out="$(limit "${pg_env[@]}" "$PSQL" --host=127.0.0.1 --port="$PG_RELAY" --username=tp --dbname=postgres -XAtc 'select 1' \
    < /dev/null 2>&1)"
case "$out" in
    *"does not match host name"*) pass "psql host=127.0.0.1 verify-full refuses the certificate" ;;
    *) miss "psql dialling 127.0.0.1 should refuse a certificate for db.relay.test" "$out" ;;
esac

out="$(limit ./relay "$PG_PORT" --spawn /usr/bin/env PGPASSWORD=relay-secret PGSSLMODE=verify-full \
    PGSSLROOTCERT="$WORK/ca.pem" PGHOSTADDR=127.0.0.1 "$PSQL" --host=db.relay.test --port='{relay}' --username=tp \
    --dbname=postgres -XAtc 'select 1' < /dev/null 2>&1)"
case "$out" in
    *"accepted "*"child exited 0"*) pass "a client the relay started as its child connects" ;;
    *) miss "the relay's own child should connect" "$out" ;;
esac

grep -q '^accepted ' "relay-$PG_PORT.log" && pass "the relay accepted a client it did not start, with no peer check" \
    || miss "the relay should accept any local client" "$(cat "relay-$PG_PORT.log")"

answer="$(sed -n 's/^accepted [0-9]* peerpid //p' "relay-$PG_PORT.log" | head -1)"
case "$answer" in
    refused*) pass "a TCP socket names no peer process (LOCAL_PEERPID $answer)" ;;
    *) miss "LOCAL_PEERPID should answer only on a Unix socket" "$answer" ;;
esac

# Redis
REDIS_PORT="$(free_port)"
"$REDIS_BIN/redis-server" --port 0 --tls-port "$REDIS_PORT" --bind 127.0.0.1 --tls-cert-file server.pem \
    --tls-key-file server.key --tls-ca-cert-file ca.pem --tls-auth-clients no --save '' --appendonly no \
    --dir "$WORK" < /dev/null > redis.log 2>&1 &
track "$!"
start_relay "$REDIS_PORT"
REDIS_RELAY="$RELAY"
out=""
for _ in $(seq 30); do
    out="$(limit "$REDIS_BIN/redis-cli" --tls --cacert ca.pem --sni db.relay.test -h 127.0.0.1 -p "$REDIS_RELAY" PING \
        < /dev/null 2>&1)"
    [ "$out" = PONG ] && break
    sleep 0.2
done
[ "$out" = PONG ] && pass "redis-cli --tls --sni db.relay.test connects through the relay" \
    || miss "redis-cli through the relay" "$out"

redis_cli=("$REDIS_BIN/redis-cli" --tls -h 127.0.0.1 -p "$REDIS_RELAY")
out="$(limit "${redis_cli[@]}" --cacert ca.pem --sni other.relay.test PING < /dev/null 2>&1)"
[ "$out" = PONG ] && pass "redis-cli takes db.relay.test's certificate under --sni other.relay.test: no name check" \
    || miss "redis-cli with another SNI name" "$out"

out="$(limit "${redis_cli[@]}" --cacert other.pem --sni db.relay.test PING < /dev/null 2>&1)"
status=$?
[ "$status" -ne 0 ] && [[ "$out" == *"certificate verify failed"* ]] \
    && pass "redis-cli still checks the chain: $(printf '%s' "$out" | head -1)" \
    || miss "redis-cli should refuse a chain from another CA" "exit $status: $out"

# MariaDB
MARIADB_PORT="$(free_port)"
limit "$MARIADB_BIN/mariadb-install-db" --no-defaults --datadir="$WORK/maria" --auth-root-authentication-method=normal \
    < /dev/null > maria-init.log 2>&1 || die "mariadb-install-db failed: $(tail -3 maria-init.log)"
"$MARIADB_BIN/mariadbd" --no-defaults --datadir="$WORK/maria" --port="$MARIADB_PORT" --bind-address=127.0.0.1,::1 \
    --socket="$WORK/maria.sock" --ssl-cert="$WORK/server.pem" --ssl-key="$WORK/server.key" --ssl-ca="$WORK/ca.pem" \
    --skip-name-resolve < /dev/null > maria.log 2>&1 &
track "$!"
for _ in $(seq 100); do
    [ -S "$WORK/maria.sock" ] && break
    sleep 0.2
done
[ -S "$WORK/maria.sock" ] || die "mariadbd did not start: $(tail -3 maria.log)"
limit "$MARIADB_BIN/mariadb" --no-defaults --socket="$WORK/maria.sock" -uroot -e "
    CREATE USER 'tp'@'127.0.0.1' IDENTIFIED BY 'relay-secret'; GRANT ALL ON *.* TO 'tp'@'127.0.0.1';
    CREATE USER 'tp'@'::1' IDENTIFIED BY 'relay-secret'; GRANT ALL ON *.* TO 'tp'@'::1';" \
    < /dev/null > maria-user.log 2>&1 || die "could not add the MariaDB user: $(cat maria-user.log)"
start_relay "$MARIADB_PORT"
MARIADB_RELAY="$RELAY"
printf '[client]\npassword="relay-secret"\n' > my.cnf

maria=("$MARIADB_BIN/mariadb" --defaults-file="$WORK/my.cnf" --user=tp -BNe 'select 1')
# A refusal counts only as the TLS check's own: a nonzero exit naming error 2026, never a timeout or another error.
refused_by_tls() { [ "$1" -ne 0 ] && [[ "$2" == *"ERROR 2026"* ]]; }
relayed=(--protocol=TCP --host=127.0.0.1 --port="$MARIADB_RELAY")
verify=(--ssl --ssl-verify-server-cert)

out="$(limit "${maria[@]}" "${relayed[@]}" --skip-ssl < /dev/null 2>&1)"
[ "$out" = 1 ] && pass "MariaDB's client with --skip-ssl connects through the relay" \
    || miss "MariaDB's client without TLS through the relay" "$out"

# Required holds only if the session is encrypted, so this case reads its cipher, not a row a plain session returns too.
cipher=("$MARIADB_BIN/mariadb" --defaults-file="$WORK/my.cnf" --user=tp -BNe "show status like 'Ssl_cipher'")
out="$(limit "${cipher[@]}" "${relayed[@]}" "${verify[@]}" < /dev/null 2>&1)"
[[ "$out" == Ssl_cipher$'\t'?* ]] \
    && pass "MariaDB's client through the relay with no CA forgives an untrusted chain and encrypts: Required holds" \
    || miss "MariaDB's client through the relay with no CA should connect over TLS" "$out"

out="$(limit "${maria[@]}" "${relayed[@]}" "${verify[@]}" --ssl-ca=ca.pem < /dev/null 2>&1)"
[ "$out" = 1 ] && pass "MariaDB's client dialling 127.0.0.1 takes db.relay.test's certificate: no name check" \
    || miss "MariaDB's client through the relay with the right CA" "$out"

out="$(limit "${maria[@]}" "${relayed[@]}" "${verify[@]}" --ssl-ca=other.pem < /dev/null 2>&1)"
status=$?
refused_by_tls "$status" "$out" \
    && pass "MariaDB's client dialling 127.0.0.1 still checks the chain: $(printf '%s' "$out" | head -1)" \
    || miss "MariaDB's client through the relay should refuse a chain from another CA" "exit $status: $out"

out="$(limit "${maria[@]}" --protocol=TCP --host=::1 --port="$MARIADB_PORT" "${verify[@]}" --ssl-ca=ca.pem < /dev/null 2>&1)"
[ "$out" = 1 ] && pass "MariaDB's client dialling ::1 takes db.relay.test's certificate: no name check" \
    || miss "MariaDB's client dialling ::1 with the right CA" "$out"

out="$(limit "${maria[@]}" --protocol=TCP --host=localhost --port="$MARIADB_PORT" "${verify[@]}" --ssl-ca=ca.pem \
    < /dev/null 2>&1)"
case "$out" in
    *"Hostname verification failed"*) pass "MariaDB's client dialling localhost over TCP checks the name" ;;
    *) miss "MariaDB's client dialling localhost over TCP should refuse a certificate for db.relay.test" "$out" ;;
esac

socket=("$MARIADB_BIN/mariadb" --no-defaults -uroot -BNe 'select 1' --protocol=SOCKET --socket="$WORK/maria.sock")
out="$(limit "${socket[@]}" "${verify[@]}" --ssl-ca=ca.pem < /dev/null 2>&1)"
[ "$out" = 1 ] && pass "MariaDB's client on a socket takes db.relay.test's certificate: no name check there either" \
    || miss "MariaDB's client on a socket with the right CA" "$out"
out="$(limit "${socket[@]}" "${verify[@]}" --ssl-ca=other.pem < /dev/null 2>&1)"
status=$?
refused_by_tls "$status" "$out" && pass "MariaDB's client on a socket still checks the chain: $(printf '%s' "$out" | head -1)" \
    || miss "MariaDB's client on a socket should refuse a chain from another CA" "exit $status: $out"

[ "$MISSES" -eq 0 ] || exit 1
