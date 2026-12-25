#!/usr/bin/env bash
#
# Restores PostgreSQL SQL dumps of tables and sequences and checks where each sequence stands after the restore.
#
# Builds this checkout's PostgreSQL driver and SQL export plugin with SwiftPM. Each case creates a source database,
# dumps the objects it names through the real export, once with each table's own reads and once with the schema-wide
# reads, prepares a target database, restores the dump into it with ON_ERROR_STOP, and compares one query's answer.
# Covers shared identity sequences across schemas and in one, pending restarts, restores without Drop, Data alone,
# a default reading another schema's sequence, chosen identity sequences, CYCLE and descending sequences, a numeric
# key column, computed defaults, inheritance children, a stride, an owner whose foreign key references its reader,
# and a Data-alone reader whose target column reads the sequence or does not. Cases that need identity columns are
# skipped before PostgreSQL 10.
#
# Usage: scripts/probes/check-postgres-dump-sequences.sh [host] [port]
# Environment: PGUSER (default the current user), PGPASSWORD, PSQL, PROBE_APPLE_ROOT (the apple/ folder to build,
# default this checkout's), PROBE_CASES (a comma list of the cases to run, default all), PROBE_KEEP (1 keeps the dumps
# and prints where). Creates and drops a source and a target database named for the run.
# Prints OK, or BUG with each case that failed. Exits 0, 1 on a failed case, 2 when it cannot run.
set -euo pipefail

ROOT="${PROBE_APPLE_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
PROBES="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HOST="${1:-127.0.0.1}"
PORT="${2:-5432}"
USER_NAME="${PGUSER:-$(id -un)}"
# Named for the run, so a second run against the same server never drops this one's databases.
SOURCE="tablepro_sequences_source_$$_$RANDOM"
TARGET="tablepro_sequences_target_$$_$RANDOM"
PSQL="${PSQL:-$(command -v psql || true)}"
[[ -n "$PSQL" ]] || { echo "FAIL: psql not found; set PSQL" >&2; exit 2; }

WORK="$(mktemp -d)"
CREATED=0
cleanup() {
    if [[ $CREATED -eq 1 ]]; then
        for database in "$SOURCE" "$TARGET"; do
            "$PSQL" -X -q -h "$HOST" -p "$PORT" -U "$USER_NAME" -d postgres -c "DROP DATABASE IF EXISTS $database" \
                > /dev/null 2>&1 || true
        done
    fi
    if [[ "${PROBE_KEEP:-}" == 1 ]]; then
        echo "Dumps kept in $WORK"
    else
        rm -rf "$WORK"
    fi
}
trap cleanup EXIT

run_sql() { "$PSQL" -X -q -v ON_ERROR_STOP=1 -h "$HOST" -p "$PORT" -U "$USER_NAME" "$@"; }

run_sql -d postgres -Atc 'SELECT 1' > /dev/null || { echo "FAIL: cannot connect to $HOST:$PORT" >&2; exit 2; }
VERSION="$(run_sql -d postgres -Atc 'SHOW server_version_num')"
echo "PostgreSQL $(run_sql -d postgres -Atc 'SHOW server_version') at $HOST:$PORT, plugins from $ROOT"
for database in "$SOURCE" "$TARGET"; do
    if [[ -n "$(run_sql -d postgres -Atc "SELECT 1 FROM pg_catalog.pg_database WHERE datname = '$database'")" ]]; then
        echo "FAIL: database $database already exists; drop it first" >&2
        exit 2
    fi
done

mkdir -p "$WORK/Sources/ProbeDriver" "$WORK/Sources/ProbeSQLExport" "$WORK/Sources/Probe"
for source in "$ROOT"/Plugins/PostgreSQLDriverPlugin/*.swift; do
    ln -s "$source" "$WORK/Sources/ProbeDriver/$(basename "$source")"
done
for shared in PluginConnectTimeout PluginQueryTimeout PluginURLSessionTaskBox PluginRedirectRefusingDelegate \
    PluginNameSpellings PluginRowBatcher PluginStatementTickets; do
    [[ -f "$ROOT/Plugins/Shared/$shared.swift" ]] || continue
    ln -s "$ROOT/Plugins/Shared/$shared.swift" "$WORK/Sources/ProbeDriver/$shared.swift"
done
for source in "$ROOT"/Plugins/SQLExportPlugin/*.swift; do
    ln -s "$source" "$WORK/Sources/ProbeSQLExport/$(basename "$source")"
done
for shared in PluginExportOutputBuffer PluginExportSpelling PluginHexText; do
    ln -s "$ROOT/Plugins/Shared/$shared.swift" "$WORK/Sources/ProbeSQLExport/$shared.swift"
done
ln -s "$PROBES/postgres-dump-sequences-probe.swift" "$WORK/Sources/Probe/Probe.swift"
ln -s "$ROOT/Plugins/PostgreSQLDriverPlugin/CLibPQ" "$WORK/CModule"
cat > "$WORK/Package.swift" <<MANIFEST
// swift-tools-version: 6.0
import PackageDescription
let settings: [SwiftSetting] = [
    .swiftLanguageMode(.v6),
    .enableUpcomingFeature("MemberImportVisibility"),
    .enableUpcomingFeature("NonisolatedNonsendingByDefault"),
    .enableUpcomingFeature("InferIsolatedConformances"),
    .unsafeFlags(["-Xcc", "-I$ROOT/Plugins/PostgreSQLDriverPlugin/CLibPQ/include"])
]
func core(_ name: String) -> Target.Dependency { .product(name: name, package: "TableProCore") }
let package = Package(
    name: "DumpSequencesProbe", platforms: [.macOS(.v14)],
    dependencies: [.package(path: "$ROOT/Packages/TableProCore")],
    targets: [
        .systemLibrary(name: "CLibPQ", path: "CModule"),
        .target(name: "ProbeDriver", dependencies: [
            "CLibPQ", core("TableProPluginKit"), core("TableProCoreTypes"), core("TableProKerberos"),
            core("TableProGeometry"), core("TableProPostgreSQLCore"), core("TableProSQLVocabulary"),
            core("TableProSQLQuoting"), core("TableProTLSClientIdentity"), core("TableProLogRedaction"),
            core("TableProSQLGrammar")
        ], path: "Sources/ProbeDriver", swiftSettings: settings),
        .target(name: "ProbeSQLExport", dependencies: [core("TableProPluginKit"), core("TableProGzip"), core("TableProMSSQLCore")],
            path: "Sources/ProbeSQLExport", swiftSettings: settings),
        .executableTarget(name: "Probe", dependencies: ["ProbeDriver", "ProbeSQLExport", core("TableProPluginKit")],
            path: "Sources/Probe", swiftSettings: settings,
            linkerSettings: [.unsafeFlags([
                "-L$ROOT/Libs", "-L$ROOT/Libs/dylibs", "-Xlinker", "-rpath", "-Xlinker", "$ROOT/Libs/dylibs",
                "$ROOT/Libs/libpq.a", "$ROOT/Libs/libpgcommon.a", "$ROOT/Libs/libpgport.a",
                "-lssl.3", "-lcrypto.3", "-lz", "-framework", "GSS"
            ])])
    ])
MANIFEST
echo "Building the driver and the SQL export..."
if ! (cd "$WORK" && swift build --jobs 2 > "$WORK/build.log" 2>&1); then
    grep -E "error:" "$WORK/build.log" | head -20 >&2
    exit 2
fi
CREATED=1

fresh() {
    run_sql -d postgres -c "DROP DATABASE IF EXISTS $1" -c "CREATE DATABASE $1" > /dev/null 2>&1
    run_sql -d "$1" -c "SET client_min_messages = warning" -c "$2" > /dev/null
}

failures=0
# A case: name, lowest server_version_num, source SQL, object spec, target SQL, check query, expected answer.
# An expected answer of `warning: text` passes when the export warns with that text instead.
check() {
    local name="$1" lowest="$2" source="$3" spec="$4" target="$5" query="$6" expected="$7"
    [[ -z "${PROBE_CASES:-}" || ",$PROBE_CASES," == *",$name,"* ]] || return 0
    if (( VERSION < lowest )); then
        echo "skip  $name (needs $lowest)"
        return
    fi
    local reads
    for reads in table schema; do
        local dump="$WORK/$name-$reads.sql" log="$WORK/$name-$reads.log"
        fresh "$SOURCE" "$source"
        if ! "$WORK/.build/debug/Probe" "$HOST" "$PORT" "$USER_NAME" "$SOURCE" "$spec" "$reads" "$dump" > "$log" 2>&1; then
            echo "BUG   $name ($reads reads): the export failed: $(tail -1 "$log")"
            failures=$((failures + 1))
            continue
        fi
        if [[ "$expected" == warning:* ]]; then
            if grep -qF "${expected#warning: }" "$log"; then
                echo "ok    $name ($reads reads): warned"
            else
                echo "BUG   $name ($reads reads): no warning"
                failures=$((failures + 1))
            fi
            continue
        fi
        fresh "$TARGET" "$target"
        if ! run_sql -d "$TARGET" -f "$dump" > "$log.restore" 2>&1; then
            echo "BUG   $name ($reads reads): the restore failed: $(grep -m1 ERROR "$log.restore" || tail -1 "$log.restore")"
            failures=$((failures + 1))
            continue
        fi
        local answer
        answer="$(run_sql -d "$TARGET" -Atc "$query" 2>&1 | tr '\n' ' ' | sed 's/ $//')"
        if [[ "$answer" == "$expected" ]]; then
            echo "ok    $name ($reads reads): $answer"
        else
            echo "BUG   $name ($reads reads): got $answer, expected $expected"
            failures=$((failures + 1))
        fi
    done
}

SHARED="CREATE SCHEMA a; CREATE SCHEMA b;
CREATE TABLE a.allocator (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);
CREATE TABLE b.idref (id bigint PRIMARY KEY DEFAULT nextval('a.allocator_id_seq'));
INSERT INTO a.allocator DEFAULT VALUES; INSERT INTO b.idref DEFAULT VALUES;"
SCHEMAS="CREATE SCHEMA a; CREATE SCHEMA b;"
EMPTY_PAIR="$SCHEMAS
CREATE TABLE a.allocator (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);
CREATE TABLE b.idref (id bigint PRIMARY KEY DEFAULT nextval('a.allocator_id_seq'));"
NEXT_SHARED="SELECT nextval('a.allocator_id_seq')"

check shared-identity-across-schemas 100000 "$SHARED" "a.allocator:table:SDT,b.idref:table:SDT" "$SCHEMAS" \
    "$NEXT_SHARED" 3
check shared-identity-owner-data-alone 100000 "$SHARED" "a.allocator:table:--T,b.idref:table:SDT" \
    "$SCHEMAS CREATE TABLE a.allocator (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);" "$NEXT_SHARED" 3
check shared-identity-both-data-alone 100000 "$SHARED" "a.allocator:table:--T,b.idref:table:--T" "$EMPTY_PAIR" \
    "$NEXT_SHARED" 3
check shared-identity-target-further 100000 "$SHARED" "a.allocator:table:--T,b.idref:table:--T" \
    "$EMPTY_PAIR SELECT setval('a.allocator_id_seq', 50);" "$NEXT_SHARED" 51
check shared-identity-one-schema 100000 "CREATE SCHEMA s;
CREATE TABLE s.allocator (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);
CREATE TABLE s.idref (id bigint PRIMARY KEY DEFAULT nextval('s.allocator_id_seq'));
INSERT INTO s.allocator DEFAULT VALUES; INSERT INTO s.idref DEFAULT VALUES;" \
    "s.idref:table:SDT,s.allocator:table:SDT" "CREATE SCHEMA s;" "SELECT nextval('s.allocator_id_seq')" 3
check identity-readers-in-a-cycle 100000 "CREATE SCHEMA s;
CREATE TABLE s.p (id int GENERATED ALWAYS AS IDENTITY, other int);
CREATE TABLE s.q (id int GENERATED ALWAYS AS IDENTITY, other int DEFAULT nextval('s.p_id_seq'));
ALTER TABLE s.p ALTER COLUMN other SET DEFAULT nextval('s.q_id_seq');" \
    "s.p:table:SDT,s.q:table:SDT" "" "" "warning: read each other's identity sequences"
check restarted-identity-start 100000 "CREATE SCHEMA a; CREATE SCHEMA b;
CREATE TABLE a.allocator (id bigint GENERATED ALWAYS AS IDENTITY (START WITH 1000) PRIMARY KEY);
CREATE TABLE b.idref (id bigint PRIMARY KEY DEFAULT nextval('a.allocator_id_seq'));
INSERT INTO b.idref DEFAULT VALUES; ALTER TABLE a.allocator ALTER COLUMN id RESTART WITH 1;" \
    "a.allocator:table:SDT,b.idref:table:SDT" "$SCHEMAS" "$NEXT_SHARED" 1001
check restarted-identity-start-owner-alone 100000 "CREATE SCHEMA a;
CREATE TABLE a.allocator (id bigint GENERATED ALWAYS AS IDENTITY (START WITH 1000) PRIMARY KEY);
INSERT INTO a.allocator DEFAULT VALUES; DELETE FROM a.allocator;
ALTER TABLE a.allocator ALTER COLUMN id RESTART WITH 1;" "a.allocator:table:SDT" "CREATE SCHEMA a;" "$NEXT_SHARED" 1

ORDINARY="CREATE SCHEMA s; CREATE SEQUENCE s.counter; SELECT setval('s.counter', 140);
CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'), note text);"
check ordinary-called 90600 "$ORDINARY" "s.t:table:SDT" "CREATE SCHEMA s;" "SELECT nextval('s.counter')" 141
check ordinary-target-pending-further 90600 "$ORDINARY" "s.t:table:S-T" \
    "CREATE SCHEMA s; CREATE SEQUENCE s.counter; ALTER SEQUENCE s.counter RESTART WITH 5000;" \
    "SELECT nextval('s.counter')" 5000
check ordinary-target-called-further 90600 "$ORDINARY" "s.t:table:S-T" \
    "CREATE SCHEMA s; CREATE SEQUENCE s.counter; SELECT setval('s.counter', 900);" "SELECT nextval('s.counter')" 901
check ordinary-target-behind-no-drop 90600 "$ORDINARY" "s.t:table:S-T" \
    "CREATE SCHEMA s; CREATE SEQUENCE s.counter; SELECT setval('s.counter', 20);" "SELECT nextval('s.counter')" 141
check ordinary-pending-restart 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter;
ALTER SEQUENCE s.counter RESTART WITH 1001; CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'));" \
    "s.t:table:SDT" "CREATE SCHEMA s;" "SELECT nextval('s.counter')" 1001
check ordinary-target-pending-dropped 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter;
SELECT setval('s.counter', 3, false); CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'));" "s.t:table:SDT" \
    "CREATE SCHEMA s; CREATE SEQUENCE s.counter; ALTER SEQUENCE s.counter RESTART WITH 1000;" \
    "SELECT nextval('s.counter')" 3
check ordinary-target-pending-kept 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter;
SELECT setval('s.counter', 3, false); CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'));" "s.t:table:SDT" \
    "CREATE SCHEMA s; CREATE SEQUENCE s.counter; ALTER SEQUENCE s.counter RESTART WITH 1000;
CREATE TABLE s.keeper (n bigint DEFAULT nextval('s.counter'));" "SELECT nextval('s.counter')" 1000
check drop-keeps-a-default-left-out 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter;
CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'));" "s.t:table:SDT" \
    "CREATE SCHEMA s; CREATE SEQUENCE s.counter; CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'));
CREATE TABLE s.other (id bigint DEFAULT nextval('s.counter'));" \
    "SELECT pg_get_expr(adbin, adrelid) FROM pg_attrdef WHERE adrelid = 's.other'::regclass" \
    "nextval('s.counter'::regclass)"
check chosen-sequence-drop-keeps-data-alone-default 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter;
SELECT setval('s.counter', 7); CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'));
INSERT INTO s.t DEFAULT VALUES;" "s.counter:sequence:SD-,s.t:table:--T" \
    "CREATE SCHEMA s; CREATE SEQUENCE s.counter; CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'));" \
    "SELECT pg_get_expr(adbin, adrelid) || ' ' || nextval('s.counter') FROM pg_attrdef WHERE adrelid = 's.t'::regclass" \
    "nextval('s.counter'::regclass) 9"
check default-in-another-schema 90600 "CREATE SCHEMA sales; CREATE SCHEMA audit;
CREATE SEQUENCE sales.counter; CREATE SEQUENCE audit.counter START 500;
CREATE TABLE sales.orders (id bigint DEFAULT nextval('sales.counter'), seen bigint DEFAULT nextval('audit.counter'));
INSERT INTO sales.orders DEFAULT VALUES;" "sales.orders:table:SDT" "CREATE SCHEMA sales; CREATE SCHEMA audit;" \
    "SELECT nextval('sales.counter') || ' ' || nextval('audit.counter')" "2 501"
check numeric-key-column 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter;
CREATE TABLE s.t (id numeric(18,0) DEFAULT nextval('s.counter'));
INSERT INTO s.t VALUES (1), (2), (5);" "s.t:table:SDT" "CREATE SCHEMA s;" "SELECT nextval('s.counter')" 6
check descending-target-further 90600 "CREATE SCHEMA s;
CREATE SEQUENCE s.down INCREMENT -1 MINVALUE -100 MAXVALUE -1 START -1; SELECT setval('s.down', -40);
CREATE TABLE s.t (id bigint DEFAULT nextval('s.down'));" "s.t:table:S-T" \
    "CREATE SCHEMA s; CREATE SEQUENCE s.down INCREMENT -1 MINVALUE -100 MAXVALUE -1 START -1;
SELECT setval('s.down', -20);" "SELECT nextval('s.down')" -41
check descending-fresh 90600 "CREATE SCHEMA s;
CREATE SEQUENCE s.down INCREMENT -1 MINVALUE -100 MAXVALUE -1 START -1; SELECT setval('s.down', -40);
CREATE TABLE s.t (id bigint DEFAULT nextval('s.down'));" "s.t:table:SDT" "CREATE SCHEMA s;" \
    "SELECT nextval('s.down')" -41
check data-alone-leaves-an-unrelated-sequence 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter;
SELECT setval('s.counter', 140); CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter'));
INSERT INTO s.t VALUES (5);" "s.t:table:--T" "CREATE SCHEMA s; CREATE SEQUENCE s.counter; CREATE SEQUENCE s.other;
CREATE TABLE s.t (id bigint DEFAULT nextval('s.other'));" "SELECT nextval('s.counter')" 1
check inheritance-child-keys-stay-its-own 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter; CREATE SEQUENCE s.own;
CREATE TABLE s.parent (id bigint DEFAULT nextval('s.counter'));
CREATE TABLE s.child () INHERITS (s.parent); ALTER TABLE s.child ALTER COLUMN id SET DEFAULT nextval('s.own');
INSERT INTO s.parent DEFAULT VALUES; INSERT INTO s.parent DEFAULT VALUES; INSERT INTO s.child VALUES (900);" \
    "s.parent:table:SDT,s.child:table:SDT" "CREATE SCHEMA s;" \
    "SELECT nextval('s.counter') || ' ' || nextval('s.own')" "3 901"
check computed-default-is-not-a-key 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter MAXVALUE 100;
CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter') * 100); INSERT INTO s.t DEFAULT VALUES;" "s.t:table:SDT" \
    "CREATE SCHEMA s;" "SELECT nextval('s.counter')" 2
check stride-kept-past-a-lower-key 90600 "CREATE SCHEMA s; CREATE SEQUENCE s.counter INCREMENT 10;
CREATE TABLE s.t (id bigint DEFAULT nextval('s.counter')); INSERT INTO s.t DEFAULT VALUES; INSERT INTO s.t VALUES (2);" \
    "s.t:table:SDT" "CREATE SCHEMA s;" "SELECT nextval('s.counter')" 11

check identity-owner-references-its-reader 100000 "CREATE SCHEMA s;
CREATE TABLE s.allocator (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, reader_id bigint);
CREATE TABLE s.reader (id bigint PRIMARY KEY DEFAULT nextval('s.allocator_id_seq'));
ALTER TABLE s.allocator ADD FOREIGN KEY (reader_id) REFERENCES s.reader (id);
INSERT INTO s.reader DEFAULT VALUES; INSERT INTO s.allocator (reader_id) VALUES (1);" \
    "s.reader:table:SDT,s.allocator:table:SDT" "CREATE SCHEMA s;" "SELECT nextval('s.allocator_id_seq')" 3
READER="CREATE SCHEMA s;
CREATE TABLE s.allocator (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);
CREATE TABLE s.reader (id bigint PRIMARY KEY DEFAULT nextval('s.allocator_id_seq'));
INSERT INTO s.allocator DEFAULT VALUES; INSERT INTO s.reader DEFAULT VALUES;"
check data-alone-reader-leaves-a-sequence-its-target-does-not-read 100000 "$READER" "s.reader:table:--T" \
    "CREATE SCHEMA s; CREATE TABLE s.allocator (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);
CREATE TABLE s.reader (id bigint PRIMARY KEY);" "SELECT nextval('s.allocator_id_seq')" 1
check data-alone-reader-moves-a-sequence-its-computed-default-reads 100000 "$READER" "s.reader:table:--T" \
    "CREATE SCHEMA s; CREATE TABLE s.allocator (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);
CREATE TABLE s.reader (id bigint PRIMARY KEY DEFAULT nextval('s.allocator_id_seq') * 100);" \
    "SELECT nextval('s.allocator_id_seq')" 3
IDENTITY="CREATE SCHEMA s; CREATE TABLE s.t (id int GENERATED ALWAYS AS IDENTITY, note text);"
check identity-pending-restart 100000 "$IDENTITY INSERT INTO s.t (note) VALUES ('a');
ALTER TABLE s.t ALTER COLUMN id RESTART WITH 1001;" "s.t:table:SDT" "CREATE SCHEMA s;" \
    "SELECT nextval(pg_get_serial_sequence('s.t', 'id'))" 1001
check identity-restarted-no-drop-empty-target 100000 "CREATE SCHEMA s;
CREATE TABLE s.t (id int GENERATED ALWAYS AS IDENTITY (START WITH 1000), note text);
ALTER TABLE s.t ALTER COLUMN id RESTART WITH 3;" "s.t:table:S-T" "CREATE SCHEMA s;" \
    "SELECT nextval(pg_get_serial_sequence('s.t', 'id'))" 3
check identity-data-alone-renamed-target 100000 "$IDENTITY INSERT INTO s.t (note) VALUES ('a'), ('b'), ('c');" \
    "s.t:table:--T" "$IDENTITY ALTER SEQUENCE s.t_id_seq RENAME TO live_ids; CREATE SEQUENCE s.t_id_seq;" \
    "SELECT nextval('s.live_ids') || ' ' || nextval('s.t_id_seq')" "4 1"
check identity-data-alone-shared-on-target 100000 "$SHARED" "a.allocator:table:--T" \
    "$EMPTY_PAIR INSERT INTO b.idref DEFAULT VALUES; INSERT INTO b.idref DEFAULT VALUES;
INSERT INTO b.idref DEFAULT VALUES; INSERT INTO b.idref DEFAULT VALUES; INSERT INTO b.idref DEFAULT VALUES;" \
    "$NEXT_SHARED" 6
check identity-drop-alone 100000 "$IDENTITY INSERT INTO s.t (note) VALUES ('a');" "s.t:table:-D-" \
    "$IDENTITY" "SELECT count(*) FROM pg_class WHERE relname = 't'" 0
check identity-cycle 100000 "CREATE SCHEMA s;
CREATE TABLE s.t (id int GENERATED BY DEFAULT AS IDENTITY (MINVALUE 1 MAXVALUE 3 CYCLE), note text);
INSERT INTO s.t (note) VALUES ('a'), ('b'), ('c'); DELETE FROM s.t WHERE id = 2;
SELECT setval(pg_get_serial_sequence('s.t', 'id'), 1);" "s.t:table:SDT" "CREATE SCHEMA s;" \
    "SELECT nextval(pg_get_serial_sequence('s.t', 'id'))" 2
check chosen-identity-sequence-alone 100000 "$IDENTITY ALTER TABLE s.t ALTER COLUMN id RESTART WITH 1001;" \
    "s.t_id_seq:sequence:SD-" "$IDENTITY" "SELECT nextval(pg_get_serial_sequence('s.t', 'id'))" 1001
check chosen-identity-sequence-with-owner 100000 "$IDENTITY ALTER TABLE s.t ALTER COLUMN id RESTART WITH 1001;" \
    "s.t_id_seq:sequence:SD-,s.t:table:SDT" "CREATE SCHEMA s;" "SELECT nextval(pg_get_serial_sequence('s.t', 'id'))" 1001
check identity-keeps-its-called-state 100000 "$IDENTITY INSERT INTO s.t (note) VALUES ('a'), ('b'), ('c'), ('d'), ('e');" \
    "s.t:table:SDT" "CREATE SCHEMA s;" "SELECT last_value || ' ' || is_called FROM s.t_id_seq" "5 true"

if [[ $failures -eq 0 ]]; then
    echo "OK"
    exit 0
fi
echo "BUG: $failures case(s) failed"
exit 1
