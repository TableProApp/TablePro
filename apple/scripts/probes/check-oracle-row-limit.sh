#!/usr/bin/env bash
#
# Check the row-limit spellings OracleRowLimit writes against a real Oracle server.
#
# 11.2 has no row limiting clause, so FETCH FIRST and OFFSET ... FETCH fail there with ORA-00933. OracleRowLimit
# writes them from 12.1 on and ROWNUM forms before that or when the release is unknown. This runs every form the
# server's release takes, and the ROWNUM forms on every server, over a table with a CLOB, a simple view, an aggregate
# view and a column named like the helper alias, and checks which rows come back.
#
# Usage:
#   ORACLE_PASSWORD=<password> scripts/probes/check-oracle-row-limit.sh [host] [port] [service] [user]
#
# Defaults suit a throwaway Oracle Free container that only this Mac can reach:
#   export ORACLE_PASSWORD="$(openssl rand -hex 12)"
#   docker run -d --name oracle-probe -p 127.0.0.1:1521:1521 -e ORACLE_PASSWORD \
#     -e APP_USER=probe -e APP_USER_PASSWORD="$ORACLE_PASSWORD" gvenzl/oracle-free:23-slim-faststart
# For 11.2 (amd64, runs under emulation on Apple silicon), which has no APP_USER:
#   docker run -d --name oracle-probe-11 -p 127.0.0.1:1522:1521 -e ORACLE_PASSWORD gvenzl/oracle-xe:11-slim
#   scripts/probes/check-oracle-row-limit.sh 127.0.0.1 1522 XE system
#
# The user needs CREATE TABLE and CREATE VIEW. Each run creates a table and two views under names of its own,
# prefixed TP_RL_, refuses to run when one exists, and drops only what it created. Exits non-zero on a
# disagreement, 3 when a prerequisite is missing.

set -uo pipefail

HOST="${1:-127.0.0.1}"
PORT="${2:-1521}"
SERVICE="${3:-FREEPDB1}"
USER_NAME="${4:-probe}"
if [[ -z "${ORACLE_PASSWORD:-}" ]]; then
    echo "Set ORACLE_PASSWORD to the password of the user." >&2
    exit 3
fi
export ORACLE_PASSWORD
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

if [ -z "${DEVELOPER_DIR:-}" ]; then
    for candidate in /Applications/Xcode-beta.app /Applications/Xcode.app; do
        if [ -d "$candidate/Contents/Developer" ]; then
            export DEVELOPER_DIR="$candidate/Contents/Developer"
            break
        fi
    done
fi
command -v swift > /dev/null || {
    echo "swift not found" >&2
    exit 3
}

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/Sources/Probe"

cat > "$WORK/Package.swift" <<EOF
// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Probe",
    platforms: [.macOS(.v14)],
    dependencies: [.package(path: "$ROOT/Packages/TableProOracle")],
    targets: [
        .executableTarget(
            name: "Probe",
            dependencies: [.product(name: "TableProOracleCore", package: "TableProOracle")]
        )
    ]
)
EOF

cat > "$WORK/Sources/Probe/main.swift" <<'EOF'
import Foundation
import TableProOracleCore

let arguments = CommandLine.arguments
let password = ProcessInfo.processInfo.environment["ORACLE_PASSWORD"] ?? ""
let connection = OracleCoreConnection(options: OracleConnectionOptions(
    host: arguments[1], port: Int(arguments[2]) ?? 1_521, user: arguments[4], password: password,
    identifierMode: .service, serviceName: arguments[3]
))
do {
    try await connection.connect()
} catch {
    print("cannot connect: \(error)")
    exit(3)
}
guard let serverRelease = connection.serverRelease else {
    print("the server reported no release")
    exit(3)
}
print("info server \(connection.serverReleaseNumber ?? "?"), row limiting clause: \(serverRelease.hasRowLimitingClause)")

@discardableResult
func run(_ sql: String) async -> Error? {
    do {
        _ = try await connection.executeQuery(sql)
        return nil
    } catch {
        return error
    }
}

func ids(_ sql: String) async -> Result<[String], Error> {
    do {
        let result = try await connection.executeQuery(sql)
        let index = result.columns.firstIndex { $0.name.uppercased() == "ID" } ?? 0
        return .success(result.rows.map { $0[index].stringValue ?? "" })
    } catch {
        return .failure(error)
    }
}

var disagreements = 0
@MainActor func expect(_ sql: String, _ expected: [Int], _ rule: String) async {
    switch await ids(sql) {
    case .success(let got):
        let holds = got == expected.map(String.init)
        print("\(holds ? "ok  " : "FAIL") \(rule)\(holds ? "" : " (got \(got))")")
        if !holds { disagreements += 1 }
    case .failure(let error):
        print("FAIL \(rule): \(error)")
        disagreements += 1
    }
}

// A name of this run's own, within the 30 bytes 11.2 allows, so no existing object is touched.
let runTag = String(format: "%08X", UInt32.random(in: 0...UInt32.max))
let table = "TP_RL_\(runTag)_T"
let view = "TP_RL_\(runTag)_V"
let aggregate = "TP_RL_\(runTag)_AGG"
var created: [String] = []

@MainActor func dropCreated() async {
    for statement in created.reversed() {
        await run(statement)
    }
}

for (statement, drop) in [
    ("CREATE TABLE \(table) (ID NUMBER PRIMARY KEY, GRP NUMBER, DOC CLOB, TABLEPRO_RN NUMBER)", "DROP TABLE \(table) PURGE"),
    ("INSERT INTO \(table) SELECT LEVEL, MOD(LEVEL, 5), TO_CLOB('d' || LEVEL), -LEVEL FROM DUAL CONNECT BY LEVEL <= 25", nil),
    ("CREATE VIEW \(view) AS SELECT ID, GRP, DOC FROM \(table)", "DROP VIEW \(view)"),
    ("CREATE VIEW \(aggregate) AS SELECT GRP AS ID, COUNT(*) AS N FROM \(table) GROUP BY GRP", "DROP VIEW \(aggregate)"),
] {
    if let failure = await run(statement) {
        print("cannot set up the fixtures: \(failure)")
        await dropCreated()
        exit(3)
    }
    if let drop { created.append(drop) }
}

var releases: [(String, OracleServerRelease?)] = [("unknown release", nil), ("11.2", OracleServerRelease(major: 11, update: 2))]
if serverRelease.hasRowLimitingClause {
    releases.append(("release \(serverRelease.major)", serverRelease))
}
let columns = ["ID", "GRP", "DOC", "TABLEPRO_RN"]

for (label, release) in releases {
    await expect(
        OracleRowLimit.leadingRows(of: "SELECT * FROM \(table) ORDER BY ID", limit: 5, release: release),
        [1, 2, 3, 4, 5], "\(label): leading rows keep the inner ORDER BY"
    )
    if let page = OracleRowLimit.page(
        of: "SELECT * FROM \(table) ORDER BY ID DESC", columns: columns, limit: 5, offset: 10, release: release
    ) {
        await expect(page, [15, 14, 13, 12, 11], "\(label): a page past the first keeps its order and its columns")
    }
    await expect(
        OracleRowLimit.tablePage(
            from: "\"\(table)\"", where: "\"GRP\" <> 0", orderBy: "ORDER BY \"ID\"", columns: columns,
            limit: 4, offset: 4, release: release
        ),
        [6, 7, 8, 9], "\(label): a filtered table page over a CLOB column"
    )
    await expect(
        OracleRowLimit.tablePage(
            from: "\"\(table)\"", where: nil, orderBy: "ORDER BY \"ID\"", columns: columns,
            limit: 3, offset: 0, release: release
        ),
        [1, 2, 3], "\(label): a first table page by its columns"
    )
    for offset in [0, 3] {
        await expect(
            OracleRowLimit.tablePage(
                from: "\"\(table)\"", where: nil, orderBy: "ORDER BY \"ID\"", columns: ["ID", "ID"],
                limit: 3, offset: offset, release: release
            ),
            Array(offset + 1...offset + 3), "\(label): a table page with a column given twice, offset \(offset)"
        )
    }
    await expect(
        OracleRowLimit.tablePage(
            from: "\"\(table)\"", where: nil, orderBy: "ORDER BY \"ID\" DESC", columns: [],
            limit: 3, offset: 20, release: release
        ),
        [5, 4, 3], "\(label): a table page with no column names"
    )
    await expect(
        OracleRowLimit.tablePage(
            from: "\"\(view)\"", where: nil, orderBy: "ORDER BY \"ID\"", columns: [],
            limit: 3, offset: 3, release: release
        ),
        [4, 5, 6], "\(label): a simple view page with no column names"
    )
    await expect(
        OracleRowLimit.tablePage(
            from: "\"\(aggregate)\"", where: nil, orderBy: "ORDER BY \"ID\"", columns: ["ID", "N"],
            limit: 2, offset: 2, release: release
        ),
        [2, 3], "\(label): an aggregate view page"
    )
}

await dropCreated()
connection.disconnect()
try? await Task.sleep(nanoseconds: 500_000_000)

print(disagreements == 0 ? "Every row-limit form returns the rows it should on this server." : "\(disagreements) disagreement(s).")
exit(disagreements == 0 ? 0 : 1)
EOF

echo "Building the probe against Packages/TableProOracle (the first build takes a minute)"
(cd "$WORK" && swift build -c debug > "$WORK/build.log" 2>&1) || {
    grep -E "error:" "$WORK/build.log" | head -20 >&2
    exit 3
}
"$WORK/.build/debug/Probe" "$HOST" "$PORT" "$SERVICE" "$USER_NAME" 2> /dev/null
