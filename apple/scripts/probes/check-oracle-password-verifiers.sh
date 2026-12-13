#!/usr/bin/env bash
#
# Check that a login works on every password verifier the server can pick, against a real Oracle server.
#
# O5LOGON's key sizes and padding differ per verifier and per server release, and nothing in it fails loudly: a key
# of the wrong shape reads as ORA-01017, the same as a wrong password (#5004). Measured: 11.2.0.2 sends a 48-byte
# AUTH_SESSKEY for 11G and 10G, and an empty AUTH_VFR_DATA for 10G; 18c sends a 32-byte one and a CSK salt for 10G,
# 11G and 12C. 11.2.0.1 never sets O5LOGON_NP, which pads 11G keys and cuts 10G keys to 32 bytes; this probe cannot
# force that mode, the oracle-nio unit tests pin it.
# This creates an account, logs in with its password and with a wrong one, and on 11g turns case-sensitive logons off
# for a moment, which makes the server pick the account's 10G verifier. An account holding a single verifier, such as
# a 10G-only one on 12.1 to 19c (SQLNET.ALLOWED_LOGON_VERSION_SERVER=8 in the server's sqlnet.ora, then CREATE USER
# ... IDENTIFIED BY VALUES '<16 hex digits>'), goes in TP_ORACLE_EXTRA_USER and TP_ORACLE_EXTRA_PASSWORD.
#
# Usage:
#   TP_ORACLE_PASSWORD=<admin password> scripts/probes/check-oracle-password-verifiers.sh \
#     [host] [port] [service-or-sid] [admin user] [service|sid]
#
# Defaults suit a throwaway Oracle Free container. For 11.2, the oracle-xe:11 image and its SID:
#   docker run -d --platform linux/amd64 --name oracle11-probe -p 1522:1521 -e ORACLE_PASSWORD=probe_pw \
#     gvenzl/oracle-xe:11-slim
#   scripts/probes/check-oracle-password-verifiers.sh 127.0.0.1 1522 XE system sid
#
# The admin needs CREATE USER and DROP USER, and on 11g ALTER SYSTEM and SELECT on V$PARAMETER. The passwords come
# from the environment, never the command line, which other users can read. ORACLE_NIO_CHECKOUT=<path> builds against
# a local oracle-nio checkout instead of the pinned revision. The account it creates is TP_VERIFIER_PROBE, dropped
# again.
# Exits non-zero on a disagreement, 3 when a prerequisite is missing.

set -uo pipefail

HOST="${1:-127.0.0.1}"
PORT="${2:-1521}"
SERVICE="${3:-FREEPDB1}"
ADMIN_USER="${4:-system}"
MODE="${5:-service}"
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
# Resolves to the dependency versions the app ships, not the newest ones.
cp "$ROOT/Packages/TableProOracle/Package.resolved" "$WORK/Package.resolved"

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
let environment = ProcessInfo.processInfo.environment
let usesSID = arguments[5] == "sid"
let probeUser = "TP_VERIFIER_PROBE"
let probePassword = "Verifier_Probe_1"

func options(user: String, password: String) -> OracleConnectionOptions {
    OracleConnectionOptions(
        host: arguments[1], port: Int(arguments[2]) ?? 1_521, user: user, password: password,
        identifierMode: usesSID ? .sid : .service,
        serviceName: usesSID ? "" : arguments[3],
        sid: usesSID ? arguments[3] : "",
        loginTimeoutSeconds: 15
    )
}

let admin = OracleCoreConnection(options: options(user: arguments[4], password: environment["TP_ORACLE_PASSWORD"] ?? "probe_pw"))
do {
    try await admin.connect()
} catch {
    print("cannot connect as \(arguments[4]): \(error)")
    exit(3)
}
let release = admin.serverRelease
print("Oracle \(release.map { "\($0.major).\($0.update)" } ?? "?")")

func run(_ sql: String) async {
    _ = try? await admin.executeQuery(sql)
}

await run("DROP USER \(probeUser) CASCADE")
do {
    _ = try await admin.executeQuery("CREATE USER \(probeUser) IDENTIFIED BY \"\(probePassword)\"")
    _ = try await admin.executeQuery("GRANT CREATE SESSION TO \(probeUser)")
} catch {
    print("cannot create the probe user: \(error)")
    exit(3)
}

var disagreements = 0

@MainActor
func check(_ holds: Bool, _ claim: String) {
    print("\(holds ? "ok  " : "FAIL") \(claim)")
    if !holds { disagreements += 1 }
}

@MainActor
func login(_ user: String, _ password: String, _ claim: String, refused: Bool = false) async {
    let connection = OracleCoreConnection(options: options(user: user, password: password))
    do {
        try await connection.connect()
        let answer = try? await connection.executeQuery("SELECT 'alive' FROM DUAL")
        check(!refused && answer?.rows.first?.first?.stringValue == "alive", claim)
        connection.disconnect()
    } catch {
        let message = String(describing: error)
        check(refused && message.contains("ORA-01017"), refused ? claim : "\(claim): \(message)")
    }
}

await login(probeUser, probePassword, "the account's own password logs in")
await login(probeUser, "Wrong_Probe_1", "a wrong password is refused with ORA-01017", refused: true)

if release?.major == 11 {
    // With case-sensitive logons off, an 11g server picks the account's 10G verifier. The change stays in memory and
    // the server's own value comes back afterwards.
    let parameter = try? await admin.executeQuery(
        "SELECT VALUE FROM V$PARAMETER WHERE NAME = 'sec_case_sensitive_logon'"
    )
    let original = parameter?.rows.first?.first?.stringValue?.uppercased() ?? "TRUE"
    await run("ALTER SYSTEM SET SEC_CASE_SENSITIVE_LOGON = FALSE SCOPE = MEMORY")
    await login(probeUser, probePassword.uppercased(), "on the 10G verifier, the password in upper case logs in")
    await login(probeUser, "Wrong_Probe_1", "on the 10G verifier, a wrong password is refused with ORA-01017", refused: true)
    await run("ALTER SYSTEM SET SEC_CASE_SENSITIVE_LOGON = \(original == "FALSE" ? "FALSE" : "TRUE") SCOPE = MEMORY")
    if original != "FALSE" {
        await login(probeUser, probePassword.uppercased(), "back on the 11G verifier, the password's case counts", refused: true)
    }
}

if let user = environment["TP_ORACLE_EXTRA_USER"], let password = environment["TP_ORACLE_EXTRA_PASSWORD"] {
    await login(user, password, "the account \(user) logs in")
    await login(user, password + "_wrong", "the account \(user) refuses a wrong password with ORA-01017", refused: true)
}

await run("DROP USER \(probeUser) CASCADE")
admin.disconnect()
print(disagreements == 0 ? "\nall checks hold" : "\n\(disagreements) disagreement(s)")
exit(disagreements == 0 ? 0 : 1)
EOF

if [ -n "${ORACLE_NIO_CHECKOUT:-}" ]; then
    (cd "$WORK" && swift package edit oracle-nio --path "$ORACLE_NIO_CHECKOUT" > "$WORK/edit.log" 2>&1) || {
        cat "$WORK/edit.log" >&2
        exit 3
    }
fi

echo "Building the probe against Packages/TableProOracle (the first build takes a minute)"
(cd "$WORK" && swift build -c debug > "$WORK/build.log" 2>&1) || {
    grep -E "error:" "$WORK/build.log" | head -20 >&2
    exit 3
}
"$WORK/.build/debug/Probe" "$HOST" "$PORT" "$SERVICE" "$ADMIN_USER" "$MODE" 2> /dev/null
