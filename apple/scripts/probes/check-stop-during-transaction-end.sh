#!/usr/bin/env bash
#
# Measures what a server does with a cancel that reaches it while the app ends a transaction.
#
# The app's Stop cancels the task awaiting a statement, then asks the driver to cancel, sometimes later from a
# background queue. By then the app may be ending the transaction the stopped statement left open: a ROLLBACK after a
# stopped script, a COMMIT after a save. MySQL and MariaDB cancel with `KILL QUERY <id>`, PostgreSQL with
# `pg_cancel_backend(pid)`, and either targets whatever the session runs when it lands. This records, per engine:
#   - a cancel during a ROLLBACK that has many rows to undo (MySQL, MariaDB; a PostgreSQL ROLLBACK is instant)
#   - a cancel during a COMMIT that runs a deferred trigger (PostgreSQL)
#   - a cancel that lands while the session sits idle in its transaction, followed by COMMIT, and by ROLLBACK
# For each it prints the client's answer to the ending statement and whether the transaction is still open or its rows
# are still there afterwards.
#
# Measured 3 runs each against throwaway MariaDB 13.0.2 and PostgreSQL 18.7 (Homebrew):
#   - MariaDB: a KILL QUERY during a ROLLBACK of 1,000,000 rows is ignored; the ROLLBACK finishes with no error and no
#     transaction stays open. A KILL QUERY on a session idle in its transaction is dropped: the COMMIT or ROLLBACK
#     after it works.
#   - PostgreSQL: a cancel during a COMMIT that runs a deferred trigger fails it with 57014 and rolls the whole
#     transaction back, so nothing is committed. A cancel on a session idle in its transaction is dropped.
# So the server alone keeps a MariaDB ROLLBACK, while a PostgreSQL COMMIT needs the driver to send no cancel.
#
# Usage:
#   scripts/probes/check-stop-during-transaction-end.sh mysql <host> <port> <user>
#   scripts/probes/check-stop-during-transaction-end.sh postgres <host> <port> <user>
#
# Passwords come from MYSQL_PWD and PGPASSWORD only. Each run creates a scratch database or table of its own and
# drops only that. Needs the mysql or psql client.

set -uo pipefail

ENGINE="${1:?mysql or postgres}"
HOST="${2:-127.0.0.1}"
PORT="${3:?port}"
USER="${4:-root}"
ROWS="${ROWS:-1000000}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
# Every object this run creates carries its own name, so it never touches one it did not make.
NAME="stop_probe_$$_$RANDOM"

mysql_run() { mysql --no-defaults --protocol=TCP --skip-ssl -h "$HOST" -P "$PORT" -u "$USER" -N -B "$@"; }
pg_run() { psql -X -q -h "$HOST" -p "$PORT" -U "$USER" -At "$@"; }

# Waits until the query answers a non-empty line, and prints it.
mysql_wait_for() {
    local query="$1" answer
    for _ in $(seq 1 600); do
        answer="$(mysql_run -e "$query" 2>/dev/null | head -1)" || true
        if [ -n "$answer" ]; then
            echo "$answer"
            return 0
        fi
        sleep 0.05
    done
    return 1
}

mysql_case() {
    local name="$1" ending="$2" kill_when="$3"
    mysql_run -e "CREATE DATABASE $NAME" || { echo "$name: could not create $NAME"; return; }
    mysql_run -e "CREATE TABLE $NAME.t (id INT PRIMARY KEY, pad CHAR(200)) ENGINE=InnoDB;
        CREATE TABLE $NAME.ready (id BIGINT) ENGINE=MyISAM;"
    local fill="INSERT INTO $NAME.t SELECT seq, REPEAT('x', 200) FROM seq_1_to_$ROWS;"
    [ "$kill_when" = idle ] && fill="INSERT INTO $NAME.t VALUES (1, 'x');"
    # The marker row, in a table outside the transaction, tells the other session which connection to cancel.
    mysql_run --force > "$WORK/$name.out" 2>&1 <<SQL &
USE $NAME;
BEGIN;
$fill
INSERT INTO $NAME.ready VALUES (CONNECTION_ID());
$( [ "$kill_when" = idle ] && echo "\\! sleep 2" )
$ending;
SELECT CONCAT('in_transaction=', @@in_transaction);
SELECT CONCAT('rows_seen_by_session=', COUNT(*)) FROM $NAME.t;
SQL
    local session=$!
    local id
    id="$(mysql_wait_for "SELECT id FROM $NAME.ready")" || {
        echo "$name: no session id"
        mysql_run -e "DROP DATABASE $NAME"
        return
    }
    if [ "$kill_when" = running ]; then
        mysql_wait_for "SELECT 1 FROM information_schema.processlist WHERE id = $id AND info = '$ending'" > /dev/null \
            || echo "$name: never saw $ending running"
    else
        sleep 0.5
    fi
    mysql_run -e "KILL QUERY $id" 2>&1 | sed "s/^/$name kill: /"
    wait "$session"
    echo "$name: $(tr '\n' ' ' < "$WORK/$name.out")"
    echo "$name: rows_committed=$(mysql_run -e "SELECT COUNT(*) FROM $NAME.t")" \
        "open_trx=$(mysql_run -e "SELECT COUNT(*) FROM information_schema.innodb_trx")"
    mysql_run -e "DROP DATABASE $NAME"
}

pg_case() {
    local name="$1" ending="$2" cancel_when="$3"
    pg_run -c "CREATE TABLE $NAME (id int)" || { echo "$name: could not create $NAME"; return; }
    pg_run -c "CREATE FUNCTION ${NAME}_slow() RETURNS trigger LANGUAGE plpgsql AS
            \$\$ BEGIN PERFORM pg_sleep(3); RETURN NULL; END \$\$;"
    if [ "$cancel_when" = running ]; then
        pg_run -c "CREATE CONSTRAINT TRIGGER ${NAME}_slow AFTER INSERT ON $NAME
            DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION ${NAME}_slow();"
    fi
    # The other session finds this one by its application name: a marker row written inside the transaction is
    # invisible to it.
    PGAPPNAME="${NAME}_$name" pg_run -v ON_ERROR_STOP=0 > "$WORK/$name.out" 2>&1 <<SQL &
BEGIN;
INSERT INTO $NAME VALUES (1);
\\! sleep $( [ "$cancel_when" = idle ] && echo 2 || echo 1 )
$ending;
SELECT 'transaction_status_after=' || CASE WHEN now() = statement_timestamp() THEN 'idle' ELSE 'in_block' END;
SQL
    local session=$!
    local pid
    for _ in $(seq 1 200); do
        pid="$(pg_run -c "SELECT pid FROM pg_stat_activity WHERE application_name = '${NAME}_$name'" 2>/dev/null | head -1)"
        [ -n "$pid" ] && break
        sleep 0.05
    done
    [ -n "$pid" ] || {
        echo "$name: no backend pid"
        pg_run -c "DROP TABLE $NAME; DROP FUNCTION ${NAME}_slow();"
        return
    }
    if [ "$cancel_when" = running ]; then
        for _ in $(seq 1 200); do
            [ "$(pg_run -c "SELECT 1 FROM pg_stat_activity WHERE pid = $pid AND state = 'active' AND query = '$ending;'")" = 1 ] && break
            sleep 0.05
        done
    else
        sleep 0.5
    fi
    echo "$name cancel: $(pg_run -c "SELECT pg_cancel_backend($pid)")"
    wait "$session"
    echo "$name: $(tr '\n' ' ' < "$WORK/$name.out")"
    echo "$name: rows_committed=$(pg_run -c "SELECT count(*) FROM $NAME")"
    pg_run -c "DROP TABLE $NAME; DROP FUNCTION ${NAME}_slow();"
}

case "$ENGINE" in
    mysql)
        echo "server: $(mysql_run -e "SELECT VERSION()")"
        mysql_case rollback_running ROLLBACK running
        mysql_case commit_after_idle_kill COMMIT idle
        mysql_case rollback_after_idle_kill ROLLBACK idle
        ;;
    postgres)
        echo "server: $(pg_run -c "SHOW server_version")"
        pg_case commit_running COMMIT running
        pg_case commit_after_idle_cancel COMMIT idle
        pg_case rollback_after_idle_cancel ROLLBACK idle
        ;;
    *)
        echo "usage: $0 mysql|postgres <host> <port> <user>" >&2
        exit 2
        ;;
esac
