#!/usr/bin/env bash
#
# Checks that a SQL export of a MySQL or MariaDB view, restored into another database, reads that database's tables
# and functions, or carries the warning that it may still read the source.
#
# Builds `MySQLViewDatabaseQualifiers` with swiftc and creates a source, a target and a third database. The source's
# views call its functions (created from a session on the third database, so the server keeps the qualifier), read it
# beside the third, hold its name in a string, an alias or a table of its own, call a function named like a native one
# and join a table name the third also has. Each view's SHOW CREATE VIEW is read on a session on the source, as the
# export reads it, under sql_mode '' and ANSI_QUOTES, passed through the rewrite and restored into the target. A view
# the rewrite leaves without a warning must return the rows its query returns on the target; a warned view must still
# restore, and must be one the fixture expects a warning for.
#
# Usage: scripts/probes/check-mysql-view-qualifiers.sh [host] [port] [user]
# Environment: MYSQL_PWD (the password), MYSQL (the client, default mysql on PATH), PROBE_APPLE_ROOT (the apple/
# folder to build, default this checkout's). The databases get names no other run holds, and are dropped at the end.
# Prints OK, or BUG with the views that read the wrong database. Exits 0, 1 on a bug, 2 when it cannot run.
set -uo pipefail

ROOT="${PROBE_APPLE_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
HOST="${1:-127.0.0.1}"
PORT="${2:-3306}"
USER_NAME="${3:-root}"
CLIENT="${MYSQL:-$(command -v mysql || true)}"
SOURCE="$ROOT/Packages/TableProCore/Sources/TableProMySQLCore/MySQLViewDatabaseQualifiers.swift"

[[ -n "$CLIENT" ]] || { echo "FAIL: mysql client not found; set MYSQL" >&2; exit 2; }
command -v swiftc > /dev/null || { echo "FAIL: swiftc not found" >&2; exit 2; }
[[ -f "$SOURCE" ]] || { echo "FAIL: $SOURCE not found" >&2; exit 2; }

MYSQL=("$CLIENT" --no-defaults -h "$HOST" -P "$PORT" -u "$USER_NAME" -N -B -r --default-character-set=utf8mb4)
VERSION="$("${MYSQL[@]}" -e "SELECT VERSION()" 2> /dev/null)" || { echo "FAIL: cannot connect to $HOST:$PORT" >&2; exit 2; }
echo "Server $VERSION at $HOST:$PORT, rewrite from $ROOT"

WORK="$(mktemp -d)"
SUFFIX="$$_${RANDOM}"
SRC="tp_vq_src_$SUFFIX"
DST="tp_vq_dst_$SUFFIX"
OTHER="tp_vq_other_$SUFFIX"
CREATED=0
cleanup() {
    if [[ $CREATED -eq 1 ]]; then
        "${MYSQL[@]}" -e "DROP DATABASE IF EXISTS $SRC; DROP DATABASE IF EXISTS $DST; DROP DATABASE IF EXISTS $OTHER" \
            > /dev/null 2>&1
    fi
    rm -rf "$WORK"
}
trap cleanup EXIT

cat > "$WORK/main.swift" <<'SWIFT'
import Foundation

let definition = String(decoding: FileHandle.standardInput.readDataToEndOfFile(), as: UTF8.self)
let view = CommandLine.arguments[1]
let database = CommandLine.arguments[2]
print(MySQLViewDatabaseQualifiers.definitionForExport(definition, view: view, database: database), terminator: "")
SWIFT
echo "Building the rewrite..."
if ! swiftc -O -swift-version 6 -module-name ViewQualifiersProbe -o "$WORK/rewrite" "$WORK/main.swift" "$SOURCE" \
    > "$WORK/build.log" 2>&1; then
    grep -E "error:" "$WORK/build.log" | head -20 >&2
    exit 2
fi

# Without IF NOT EXISTS a name another run holds is an error, not an adoption.
"${MYSQL[@]}" -e "CREATE DATABASE $SRC; CREATE DATABASE $DST; CREATE DATABASE $OTHER" 2> "$WORK/create.log" \
    || { echo "FAIL: could not create the databases: $(tail -1 "$WORK/create.log")" >&2; exit 2; }
CREATED=1

# The target holds the same names as the source with other rows and other function results.
fixture() {
    local db="$1" label="$2" offset="$3"
    cat <<SQL
CREATE TABLE $db.t (id INT, label VARCHAR(20));
INSERT INTO $db.t VALUES ($offset, '$label');
CREATE TABLE $db.$SRC (id INT);
INSERT INTO $db.$SRC VALUES ($offset);
CREATE FUNCTION $db.f(x INT) RETURNS INT DETERMINISTIC RETURN x + $offset * 100;
CREATE FUNCTION $db.abs(x INT) RETURNS INT DETERMINISTIC RETURN x + $offset * 100;
SQL
}
{
    fixture "$SRC" src 1
    fixture "$DST" dst 5
    echo "CREATE TABLE $OTHER.o (id INT); INSERT INTO $OTHER.o VALUES (1), (5);"
    echo "CREATE TABLE $OTHER.t (id INT); INSERT INTO $OTHER.t VALUES (1), (5);"
    echo "CREATE FUNCTION $OTHER.g(x INT) RETURNS INT DETERMINISTIC RETURN x + 200;"
} | "${MYSQL[@]}" 2> "$WORK/fixture.log" || { cat "$WORK/fixture.log" >&2; exit 2; }

# name|expectation|query. `@DB@` is the view's database and `@SRC@` the source's name whatever the database. A plain
# view must read the target; a warned one must carry the warning; either is one the server may print either way.
VIEWS=(
    "v_func|plain|SELECT @DB@.f(id) AS r FROM @DB@.t"
    "v_cross|plain|SELECT t.id, t.label, o.id AS oid FROM @DB@.t JOIN $OTHER.o ON o.id = t.id"
    "v_cross_func|plain|SELECT @DB@.f(t.id) AS r, $OTHER.g(o.id) AS s FROM @DB@.t JOIN $OTHER.o ON o.id = t.id"
    "v_literal|plain|SELECT '@SRC@.t' AS s, @DB@.f(id) AS r FROM @DB@.t"
    "v_column_alias|plain|SELECT id AS @SRC@ FROM @DB@.t"
    "v_alias|warned|SELECT @SRC@.id, @DB@.f(@SRC@.id) AS r FROM @DB@.t AS @SRC@"
    "v_own_table|warned|SELECT @DB@.f(id) AS r FROM @DB@.@SRC@"
    "v_native|warned|SELECT @DB@.abs(-3) AS r FROM @DB@.t"
    "v_twin|either|SELECT a.id, b.id AS bid FROM @DB@.t a JOIN $OTHER.t b ON a.id = b.id"
)

query_for() {
    local query="$3"
    query="${query//@DB@/$1}"
    printf '%s' "${query//@SRC@/$2}"
}

for entry in "${VIEWS[@]}"; do
    IFS='|' read -r name _ query <<< "$entry"
    "${MYSQL[@]}" -D "$OTHER" -e "CREATE VIEW $SRC.$name AS $(query_for "$SRC" "$SRC" "$query")" 2>> "$WORK/fixture.log" \
        || { cat "$WORK/fixture.log" >&2; exit 2; }
done

status=0
for mode in "" "ANSI_QUOTES"; do
    echo "== sql_mode '$mode'"
    for entry in "${VIEWS[@]}"; do
        IFS='|' read -r name expected query <<< "$entry"
        dump="$WORK/$name-${mode:-default}.sql"
        if ! definition="$("${MYSQL[@]}" -D "$SRC" -e "SET SESSION sql_mode = '$mode'; SHOW CREATE VIEW $name" \
            2> "$WORK/read.log" | cut -f2)"; then
            echo "FAIL: could not read $name: $(tail -1 "$WORK/read.log")" >&2
            exit 2
        fi
        { printf '%s' "$definition" | "$WORK/rewrite" "$name" "$SRC"; echo ";"; } > "$dump"
        "${MYSQL[@]}" -D "$DST" -e "DROP VIEW IF EXISTS $name" > /dev/null 2>&1
        warned=0
        [[ "$(head -1 "$dump")" == "-- Warning: view $name may still read from database $SRC "* ]] && warned=1
        if ! { echo "SET SESSION sql_mode = '$mode';"; cat "$dump"; } | "${MYSQL[@]}" -D "$DST" > "$WORK/restore.log" 2>&1; then
            echo "BUG: $name does not restore: $(tail -1 "$WORK/restore.log")"
            echo "     $(tr '\n' ' ' < "$dump")"
            status=1
            continue
        fi
        if [[ $warned -eq 1 ]]; then
            if [[ "$expected" == plain ]]; then
                echo "BUG: $name was warned about, and the rewrite should have read it"
                echo "     $definition"
                status=1
            else
                echo "$name: warned, restores"
            fi
            continue
        fi
        if [[ "$expected" == warned ]]; then
            echo "BUG: $name carries no warning"
            echo "     $(tr '\n' ' ' < "$dump")"
            status=1
            continue
        fi
        if ! wanted="$("${MYSQL[@]}" -D "$DST" -e "$(query_for "$DST" "$SRC" "$query")" 2> "$WORK/read.log" | sort)"; then
            echo "FAIL: the query of $name does not run on the target: $(tail -1 "$WORK/read.log")" >&2
            exit 2
        fi
        if ! actual="$("${MYSQL[@]}" -D "$DST" -e "SELECT * FROM $name" 2> "$WORK/read.log" | sort)"; then
            echo "BUG: the restored $name does not read: $(tail -1 "$WORK/read.log")"
            status=1
            continue
        fi
        if [[ "$actual" == "$wanted" ]]; then
            echo "$name: reads the target"
        else
            echo "BUG: $name reads $(tr '\n' ' ' <<< "$actual")where the target gives $(tr '\n' ' ' <<< "$wanted")"
            echo "     $(tr '\n' ' ' < "$dump")"
            status=1
        fi
    done
done

[[ $status -eq 0 ]] && echo "OK"
exit $status
