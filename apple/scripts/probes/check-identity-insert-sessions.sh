#!/usr/bin/env bash
#
# Check two session facts the app write transactions rest on, against live servers in Docker:
#   1. SQL Server: the BEGIN in MSSQLSessionTransaction.swift opens exactly one transaction, with
#      IMPLICIT_TRANSACTIONS on or off, and nests inside a transaction the session already holds.
#   2. DM8: a second SET IDENTITY_INSERT ... ON moves the setting without an error, and V$SESSIONS does not say
#      which table holds it, so the app has to remember the table itself.
#
# Usage:
#   scripts/probes/check-identity-insert-sessions.sh
#
# MSSQL_CONTAINER (default tablepro-corpus-mssql) needs sqlcmd at /opt/mssql-tools18/bin and MSSQL_SA_PASSWORD.
# DM_CONTAINER (default tp-dm8) needs disql at /home/dmdba/dmdbms/bin and SYSDBA_PWD in its environment.
# Every table the check creates is named TABLEPRO_IDENT_<5 hex digits>_*, and only those are dropped.
# Exits 0 when every check passes, 1 when one fails, and 3 when a server was missing or the check could not run.

set -uo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
SOURCE="$ROOT_DIR/Packages/TableProCore/Sources/TableProMSSQLCore/MSSQLSessionTransaction.swift"
MSSQL_CONTAINER="${MSSQL_CONTAINER:-tablepro-corpus-mssql}"
DM_CONTAINER="${DM_CONTAINER:-tp-dm8}"
RUN_ID="TABLEPRO_IDENT_$(openssl rand -hex 3 | cut -c1-5 | tr '[:lower:]' '[:upper:]')"
failures=0
skipped=0

fail() {
    echo "FAIL: $1"
    failures=$((failures + 1))
}

pass() {
    echo "ok:   $1"
}

command -v docker >/dev/null || { echo "docker is not installed" >&2; exit 3; }

BEGIN_SQL="$(awk '/public static let begin =/ { getline; sub(/^ *"/, ""); sub(/"$/, ""); print }' "$SOURCE")"
[[ -n "$BEGIN_SQL" ]] || { echo "no begin text in $SOURCE" >&2; exit 3; }

mssql() {
    docker exec -i "$MSSQL_CONTAINER" bash -c \
        '/opt/mssql-tools18/bin/sqlcmd -C -S localhost -U sa -P "$MSSQL_SA_PASSWORD" -h -1 -W -b' 2>&1
}

if docker exec "$MSSQL_CONTAINER" true 2>/dev/null; then
    # The app sends the BEGIN as a batch of its own, so its variable never meets a second one.
    answers="$(mssql <<SQL
SET NOCOUNT ON;
SET IMPLICIT_TRANSACTIONS ON;
GO
$BEGIN_SQL
GO
SELECT 'on ' + CAST(@@TRANCOUNT AS varchar(4));
COMMIT;
SELECT 'on-commit ' + CAST(@@TRANCOUNT AS varchar(4));
GO
$BEGIN_SQL
GO
ROLLBACK;
SELECT 'on-rollback ' + CAST(@@TRANCOUNT AS varchar(4));
SET IMPLICIT_TRANSACTIONS OFF;
GO
$BEGIN_SQL
GO
SELECT 'off ' + CAST(@@TRANCOUNT AS varchar(4));
COMMIT;
BEGIN TRANSACTION;
GO
$BEGIN_SQL
GO
SELECT 'nested ' + CAST(@@TRANCOUNT AS varchar(4));
ROLLBACK;
GO
SQL
)"
    for expected in "on 1" "on-commit 0" "on-rollback 0" "off 1" "nested 2"; do
        if grep -qx "$expected" <<<"$answers"; then pass "SQL Server @@TRANCOUNT $expected"; else fail "SQL Server expected '$expected', got: $answers"; fi
    done
else
    echo "skip: no container $MSSQL_CONTAINER"
    skipped=$((skipped + 1))
fi

disql() {
    docker exec -i "$DM_CONTAINER" bash -c \
        'cat > /tmp/tablepro_ident.sql && LD_LIBRARY_PATH=/home/dmdba/dmdbms/bin /home/dmdba/dmdbms/bin/disql -S SYSDBA/"\"$SYSDBA_PWD\""@localhost:5236 \`/tmp/tablepro_ident.sql; rm -f /tmp/tablepro_ident.sql' 2>&1
}

if docker exec "$DM_CONTAINER" true 2>/dev/null; then
    answers="$(disql <<SQL
CREATE TABLE ${RUN_ID}_A (ID INT IDENTITY(1,1) PRIMARY KEY, V INT);
CREATE TABLE ${RUN_ID}_B (ID INT IDENTITY(1,1) PRIMARY KEY, V INT);
SET IDENTITY_INSERT ${RUN_ID}_A ON;
SELECT 'holder ' || CHK_IDENT FROM V\$SESSIONS WHERE SESS_ID = SESSID();
SET IDENTITY_INSERT ${RUN_ID}_B ON;
SELECT 'switched' FROM DUAL;
INSERT INTO ${RUN_ID}_A (ID, V) VALUES (100, 1);
SET IDENTITY_INSERT ${RUN_ID}_B OFF;
DROP TABLE ${RUN_ID}_A;
DROP TABLE ${RUN_ID}_B;
COMMIT;
EXIT;
SQL
)"
    # disql prints each row after its line number.
    if grep -Eq "^1 +switched" <<<"$answers"; then pass "DM8 takes a second table's ON without an error"; else fail "DM8 refused the second ON: $answers"; fi
    if grep -q -- "-2723" <<<"$answers"; then pass "DM8 then refuses an explicit value for the first table"; else fail "DM8 still took the first table's value: $answers"; fi
    if grep -Eq "^1 +holder N" <<<"$answers"; then pass "DM8 V\$SESSIONS.CHK_IDENT does not name the holder"; else fail "V\$SESSIONS reports the holder now: $answers"; fi
else
    echo "skip: no container $DM_CONTAINER"
    skipped=$((skipped + 1))
fi

[[ $failures -eq 0 ]] || exit 1
[[ $skipped -eq 0 ]] || exit 3
exit 0
