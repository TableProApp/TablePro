#!/usr/bin/env bash
# T-DWN for the saved queries, favourites, table folders and history (core ADR 0010, slices 3 and 9): the previous
# stable keeps reading the stores this build writes, and this build's core copy takes in what was written there while
# it was not running. Both apps run in one storage sandbox, one at a time. The edits between runs are written straight
# into the stores, in the formats the previous stable writes, since its UI cannot be scripted.
#
# The previous stable never opens the core's `saved_queries.db` or `history/history.db` (core ADR 0069), so after this
# build runs, the probe checks the stores the previous stable does read.
#
# Usage: check-history-downgrade.sh <this build's TablePro.app> <previous stable's TablePro.app>
set -euo pipefail

NEW_APP="$(cd "${1:?the TablePro.app of this build}" && pwd)"
OLD_APP="$(cd "${2:?the TablePro.app of the previous stable}" && pwd)"
# Another TablePro, such as the installed one, keeps its own storage; only these two builds must not be running.
if pgrep -f "^($NEW_APP|$OLD_APP)/Contents/MacOS/TablePro" >/dev/null; then
    echo "Quit this build and the previous stable first: a run here must be the only one of them" >&2
    exit 2
fi
SANDBOX="$(mktemp -d "${TMPDIR:-/tmp}/tablepro-history-downgrade.XXXXXX")"
SUPPORT="$SANDBOX/TablePro"
mkdir -p "$SUPPORT"
touch "$SUPPORT/.defaults-suite"
FAVORITES="$SUPPORT/sql_favorites.db"
HISTORY="$SUPPORT/query_history.db"
SAVED="$SUPPORT/Core/state/saved_queries.db"
CORE_HISTORY="$SUPPORT/Core/state/history/history.db"

# PluginHostStorage.suiteName(forSandboxAt:): FNV-1a over the sandbox path.
SUITE="$(python3 -I -c '
import sys
h = 0xcbf29ce484222325
for b in sys.argv[1].encode():
    h = ((h ^ b) * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
print("com.TablePro.uitest.%016x" % h)
' "$SANDBOX")"

cleanup() {
    [ -z "${PID:-}" ] || kill "$PID" 2>/dev/null || true
    defaults delete "$SUITE" >/dev/null 2>&1 || true
    rm -rf "$SANDBOX"
}
trap cleanup EXIT

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

# Empty until the file exists, so a wait can poll before this build made it.
query() {
    [ -f "$1" ] || return 0
    sqlite3 -readonly "$1" "$2" 2>/dev/null | paste -sd'|' -
}
saved() { query "$SAVED" "$1"; }
core_history() { query "$CORE_HISTORY" "$1"; }
favorites() { query "$FAVORITES" "$1"; }
history() { query "$HISTORY" "$1"; }

# Whether a defaults key holds JSON data, as the previous stable decodes it, with every seeded record and field.
# Fields this build adds are allowed: the previous stable's decoder skips them.
stored() {
    defaults export "$SUITE" - 2>/dev/null | python3 -I -c '
import json, plistlib, sys
data = plistlib.loads(sys.stdin.buffer.read()).get(sys.argv[1])
expected = json.loads(bytes.fromhex(sys.argv[2]))
def holds(actual, wanted):
    if isinstance(wanted, dict):
        return isinstance(actual, dict) and all(k in actual and holds(actual[k], v) for k, v in wanted.items())
    if isinstance(wanted, list):
        return isinstance(actual, list) and len(actual) == len(wanted) and all(map(holds, actual, wanted))
    # The previous stable decodes a UUID in either case, and the core keeps ids in lower case.
    if isinstance(wanted, str) and isinstance(actual, str) and len(wanted) == 36 and wanted.count("-") == 4:
        return actual.upper() == wanted.upper()
    return actual == wanted
if not isinstance(data, bytes) or not holds(json.loads(data), expected):
    print(data)
    sys.exit(1)
' "$1" "$2"
}

# Launches the app until `check` passes or 90 seconds go by, then stops it.
run() {
    local app="$1" check="$2"
    TABLEPRO_UI_TEST_SANDBOX="$SANDBOX" "$app/Contents/MacOS/TablePro" >/dev/null 2>&1 &
    PID=$!
    for _ in $(seq 1 90); do
        eval "$check" && break
        sleep 1
    done
    sleep 3
    kill "$PID" 2>/dev/null || true
    wait "$PID" 2>/dev/null || true
    PID=""
}

CONNECTION=55555555-5555-4555-8555-555555555555
FOLDER=66666666-6666-4666-8666-666666666666
OLDER=77777777-7777-4777-8777-777777777777
NEWER=88888888-8888-4888-8888-888888888888
FIRST_RUN=99999999-9999-4999-8999-999999999999
SECOND_RUN=AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA
THIRD_RUN=CCCCCCCC-CCCC-4CCC-8CCC-CCCCCCCCCCCC
TABLE_FOLDER=BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB
# Within the default 90-day history window, so the launch's retention pass keeps the runs.
NOW="$(date +%s)"

# The previous stable makes its own stores first.
run "$OLD_APP" '[ -f "$HISTORY" ]'
[ -f "$HISTORY" ] || fail "the previous stable made no query history"

# What it holds before this build ever ran: two saved queries of one name in one connection and a folder, two runs,
# a favourite table and database, and a table folder with a table in it. The saved queries' schema and full-text
# index are the ones the app keeps, so a row written here is one the app can update.
sqlite3 "$FAVORITES" <<SQL
CREATE TABLE IF NOT EXISTS favorites (id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, keyword TEXT,
    folder_id TEXT, connection_id TEXT, sort_order INTEGER NOT NULL DEFAULT 0, created_at REAL NOT NULL,
    updated_at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS folders (id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, connection_id TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0, created_at REAL NOT NULL, updated_at REAL NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS favorites_fts USING fts5(name, query, keyword, content='favorites',
    content_rowid='rowid');
CREATE TRIGGER IF NOT EXISTS favorites_ai AFTER INSERT ON favorites BEGIN
    INSERT INTO favorites_fts(rowid, name, query, keyword) VALUES (new.rowid, new.name, new.query, new.keyword);
END;
CREATE TRIGGER IF NOT EXISTS favorites_ad AFTER DELETE ON favorites BEGIN
    INSERT INTO favorites_fts(favorites_fts, rowid, name, query, keyword)
        VALUES('delete', old.rowid, old.name, old.query, old.keyword);
END;
CREATE TRIGGER IF NOT EXISTS favorites_au AFTER UPDATE ON favorites BEGIN
    INSERT INTO favorites_fts(favorites_fts, rowid, name, query, keyword)
        VALUES('delete', old.rowid, old.name, old.query, old.keyword);
    INSERT INTO favorites_fts(rowid, name, query, keyword) VALUES (new.rowid, new.name, new.query, new.keyword);
END;
PRAGMA user_version = 2;
INSERT INTO folders VALUES ('$FOLDER', 'Reports', NULL, '$CONNECTION', 0, 1700000000.5, 1700000000.5);
INSERT INTO favorites VALUES ('$OLDER', 'Report', 'SELECT 1', 'rep', '$FOLDER', '$CONNECTION', 0, 1700000001.25,
    1700000001.25);
INSERT INTO favorites VALUES ('$NEWER', 'Report', 'SELECT 2', NULL, NULL, '$CONNECTION', 1, 1700000002.75,
    1700000002.75);
SQL
sqlite3 "$HISTORY" <<SQL
INSERT INTO history (id, query, connection_id, database_name, database_type, executed_at, execution_time, row_count,
    was_successful) VALUES ('$FIRST_RUN', 'SELECT 1', '$CONNECTION', 'shop', 'PostgreSQL', $((NOW - 300)), 0.5, 1, 1);
INSERT INTO history (id, query, connection_id, database_name, database_type, executed_at, execution_time, row_count,
    was_successful, error_message) VALUES ('$SECOND_RUN', 'SELECT broken', '$CONNECTION', 'shop', 'PostgreSQL',
    $((NOW - 200)), 0.1, 0, 0, 'syntax error');
SQL
# Each defaults value as the store encodes it: JSON, and a Date as Foundation's default, seconds since 2001.
defaults_json() {
    python3 -I - "$CONNECTION" "$TABLE_FOLDER" "$1" <<'PY'
import json, sys
connection, folder, which = sys.argv[1:]
scope = {"connectionId": connection, "database": "shop", "schema": "public"}
values = {
    "tables": [{"connectionId": connection, "database": "shop", "schema": "public", "name": "orders"}],
    "databases": [{"connectionId": connection, "database": "shop", "environment": "production"}],
    "folders": {"folders": [{"id": folder, "scope": scope, "name": "Billing", "createdAt": 721692800,
                             "updatedAt": 721692800}],
                "items": [{"scope": scope, "name": "invoices", "folderId": folder}]},
    "none": [],
}
print(json.dumps(values[which]).encode().hex())
PY
}
defaults write "$SUITE" com.TablePro.favoriteTables -data "$(defaults_json tables)"
defaults write "$SUITE" com.TablePro.favoriteDatabases -data "$(defaults_json databases)"
defaults write "$SUITE" "com.TablePro.tableFolders.$CONNECTION" -data "$(defaults_json folders)"
# The schema versions the previous stable stamped; a newer one would be a format it cannot read.
FAVORITES_VERSION="$(favorites "PRAGMA user_version")"
HISTORY_VERSION="$(history "PRAGMA user_version")"

# Everything the previous stable reads, as this build must leave it: the settled name is this build's own write.
previous_stable_reads() {
    local when="$1"
    [ "$(favorites "PRAGMA user_version")" = "$FAVORITES_VERSION" ] || fail "$when: sql_favorites.db is at another schema version"
    [ "$(history "PRAGMA user_version")" = "$HISTORY_VERSION" ] || fail "$when: query_history.db is at another schema version"
    [ "$(favorites "PRAGMA quick_check")" = ok ] || fail "$when: sql_favorites.db is damaged"
    [ "$(history "PRAGMA quick_check")" = ok ] || fail "$when: query_history.db is damaged"
    local rows
    rows="$(favorites "SELECT upper(id), name, query, ifnull(keyword, ''), ifnull(upper(folder_id), ''), upper(connection_id), sort_order, printf('%.3f', created_at) FROM favorites ORDER BY created_at")"
    [ "$rows" = "$OLDER|Report|SELECT 1|rep|$FOLDER|$CONNECTION|0|1700000001.250|$NEWER|Report (2)|SELECT 2|||$CONNECTION|1|1700000002.750" ] || fail "$when: sql_favorites.db holds $rows"
    rows="$(favorites "SELECT upper(id), name, ifnull(parent_id, ''), upper(connection_id), sort_order, printf('%.3f', created_at) FROM folders")"
    [ "$rows" = "$FOLDER|Reports||$CONNECTION|0|1700000000.500" ] || fail "$when: sql_favorites.db holds the folders $rows"
    [ "$(favorites "SELECT count(*) FROM favorites_fts WHERE favorites_fts MATCH 'Report'")" = 2 ] || fail "$when: the saved queries' search index lost a row"
    rows="$(history "SELECT upper(id), query, upper(connection_id), database_name, database_type, printf('%.3f', executed_at), printf('%.3f', execution_time), row_count, was_successful, ifnull(error_message, '') FROM history ORDER BY executed_at")"
    [ "$rows" = "$FIRST_RUN|SELECT 1|$CONNECTION|shop|PostgreSQL|$((NOW - 300)).000|0.500|1|1||$SECOND_RUN|SELECT broken|$CONNECTION|shop|PostgreSQL|$((NOW - 200)).000|0.100|0|0|syntax error" ] || fail "$when: query_history.db holds $rows"
    stored com.TablePro.favoriteTables "$(defaults_json tables)" >/dev/null || fail "$when: the favourite tables key holds $(stored com.TablePro.favoriteTables "$(defaults_json tables)")"
    stored com.TablePro.favoriteDatabases "$(defaults_json databases)" >/dev/null || fail "$when: the favourite databases key holds $(stored com.TablePro.favoriteDatabases "$(defaults_json databases)")"
    stored "com.TablePro.tableFolders.$CONNECTION" "$(defaults_json folders)" >/dev/null || fail "$when: the table folders key holds $(stored "com.TablePro.tableFolders.$CONNECTION" "$(defaults_json folders)")"
    if find "$SUPPORT" -maxdepth 1 -name '*.damaged-*' | grep -q .; then
        fail "$when: a store was set aside as damaged"
    fi
}

MOVED='[ "$(saved "SELECT count(*) FROM saved_queries")" = 2 ] && [ "$(core_history "SELECT count(*) FROM history")" = 2 ] && [ "$(saved "SELECT count(*) FROM table_folder_items")" = 1 ] && [ "$(saved "SELECT count(*) FROM favourite_databases")" = 1 ] && [ "$(favorites "SELECT name FROM favorites WHERE upper(id) = '"'"'$NEWER'"'"'")" = "Report (2)" ]'
run "$NEW_APP" "$MOVED"
eval "$MOVED" || fail "this build did not move the stores into the core and write the settled name back"
[ "$(saved "SELECT upper(record_id) FROM saved_queries ORDER BY created_at")" = "$OLDER|$NEWER" ] || fail "a saved query lost its id"
[ "$(saved "SELECT name FROM saved_queries ORDER BY created_at")" = "Report|Report (2)" ] || fail "the core did not settle the two names"
[ "$(saved "SELECT upper(folder_record_id) FROM saved_queries WHERE upper(record_id) = '$OLDER'")" = "$FOLDER" ] || fail "a saved query left its folder"
[ "$(core_history "SELECT upper(record_id) FROM history ORDER BY executed_at")" = "$FIRST_RUN|$SECOND_RUN" ] || fail "a run lost its id"
[ "$(saved "SELECT upper(id) FROM table_folders")" = "$TABLE_FOLDER" ] || fail "the table folder lost its id"
[ "$(saved "SELECT name FROM favourite_tables")" = "orders" ] || fail "the favourite table did not move in"
previous_stable_reads "after this build ran"

run "$OLD_APP" 'false'
previous_stable_reads "after the previous stable ran"

# The previous stable's own edits: a renamed saved query, a deleted run, a cleared favourite table and a new run.
sqlite3 "$FAVORITES" "UPDATE favorites SET name = 'Report, edited on the previous stable', updated_at = 1700000300 WHERE id = '$OLDER';"
sqlite3 "$HISTORY" "DELETE FROM history WHERE id = '$FIRST_RUN';"
sqlite3 "$HISTORY" "INSERT INTO history (id, query, connection_id, database_name, database_type, executed_at, execution_time, row_count, was_successful) VALUES ('$THIRD_RUN', 'SELECT 3', '$CONNECTION', 'shop', 'PostgreSQL', $((NOW - 100)), 0.2, 1, 1);"
defaults write "$SUITE" com.TablePro.favoriteTables -data "$(defaults_json none)"

TAKEN='[ "$(saved "SELECT name FROM saved_queries WHERE upper(record_id) = '"'"'$OLDER'"'"'")" = "Report, edited on the previous stable" ] && [ "$(core_history "SELECT upper(record_id) FROM history ORDER BY executed_at")" = "$SECOND_RUN|$THIRD_RUN" ] && [ "$(saved "SELECT count(*) FROM favourite_tables")" = 0 ]'
run "$NEW_APP" "$TAKEN"
eval "$TAKEN" || fail "this build did not take in the previous stable's edits"

echo "PASS: the previous stable reads what this build wrote, and the core takes in what the previous stable wrote"
