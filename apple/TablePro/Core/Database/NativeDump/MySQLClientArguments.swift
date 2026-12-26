//
//  MySQLClientArguments.swift
//  TablePro
//

import Foundation
import TableProPluginKit

/// The arguments a mysql-family client takes, which depend on which family it belongs to.
///
/// MySQL and MariaDB no longer share an SSL surface. Measured, MariaDB 12.3.3 answers
/// `--ssl-mode=PREFERRED` with `unknown variable 'ssl-mode=PREFERRED'` and exit 7, and MySQL
/// 8.4.11 answers `--ssl` with `unknown option '--ssl'` and exit 2. Every mapping here was measured
/// against a MariaDB server with TLS off, a MariaDB server with a self-signed certificate and a
/// MySQL server with its own, using both client families.
enum MySQLClientArguments {
    // Measured with MariaDB 12.3.3 and MySQL 8.4.11 clients. MariaDB has no "encrypt, do not verify" flag: `--ssl` alone
    // falls back to plaintext against a server without TLS, so Required sends `--ssl-verify-server-cert`, which with no
    // `--ssl-ca` still accepted a `CN=totally.other.invalid` certificate. Its Preferred dials with `--skip-ssl` when the
    // greeting offered no TLS, because `--ssl` unverified sends the typed password to caching_sha2_password
    // (mariadb-dump 13.0.2). `serverOffersTLS` is nil when the greeting was not read.
    static func tls(
        _ ssl: SSLConfiguration,
        flavor: NativeDumpToolFlavor,
        toolPath: String,
        serverOffersTLS: Bool? = nil,
        throughTunnel: Bool = false
    ) throws -> [String] {
        guard ssl.isEnabled, !(flavor == .mariadb && ssl.mode == .preferred && serverOffersTLS == false) else {
            return disabledFlags(flavor: flavor)
        }
        let flags = try modeFlags(ssl.mode, flavor: flavor, toolPath: toolPath)
        let keptThroughTunnel = modesThroughTunnel(flavor: flavor)
        guard !throughTunnel || keptThroughTunnel.contains(ssl.mode) else {
            throw NativeDumpError.uncheckedThroughTunnel(tool: toolPath, mode: ssl.mode, supportedModes: keptThroughTunnel)
        }
        return flags + certificateFlags(ssl)
    }

    // Through a tunnel the tool dials 127.0.0.1 and has no option naming the server behind it. MySQL's checks the name
    // against that address, and MariaDB's accepts any certificate from it.
    static func modesThroughTunnel(flavor: NativeDumpToolFlavor) -> [SSLMode] {
        switch flavor {
        case .mysql: return [.disabled, .preferred, .required, .verifyCa]
        case .mariadb: return [.disabled, .preferred, .required]
        case .unidentified: return [.disabled, .preferred]
        }
    }

    // Hidden where the session might run without TLS. MariaDB's tools are the ones measured to send the password as
    // typed there, and they have no option that refuses it.
    static func hidesPlaintextPasswordPlugins(
        _ connection: DatabaseConnection,
        flavor: NativeDumpToolFlavor,
        serverOffersTLS: Bool?
    ) -> Bool {
        guard flavor == .mariadb, reachesServerOverNetwork(connection) else { return false }
        switch connection.transportSSLConfiguration.mode {
        case .disabled: return true
        // The greeting comes from a connection of its own. Someone on the path who answers the two differently can as
        // well end the unverified TLS Preferred accepts, in the app's driver too; keeping the password from them is
        // what Required is for.
        case .preferred: return serverOffersTLS != true
        case .required, .verifyCa, .verifyIdentity: return false
        }
    }

    static func needsServerGreeting(_ connection: DatabaseConnection, flavor: NativeDumpToolFlavor) -> Bool {
        flavor == .mariadb
            && connection.transportSSLConfiguration.mode == .preferred
            && reachesServerOverNetwork(connection)
    }

    // A unix socket, and a tunnel that encrypts the hop to the server itself, keep the password off the network.
    private static func reachesServerOverNetwork(_ connection: DatabaseConnection) -> Bool {
        MySQLLocalSocket.path(in: connection.additionalFields) == nil && !connection.tunnelSecuresTransport
    }

    // A restore pipes the file into the client, which also reads its own commands from it: `\!` runs
    // a shell command and `\.` reads a file. `--binary-mode` turns off every one of them but
    // charset and delimiter for piped input in both families; the family's own switch is added
    // where the client's version has it.
    static func restoreSafety(tool: NativeDumpResolvedTool) -> [String] {
        let flags = ["--binary-mode", "--local-infile=0"]
        guard let release = MySQLDumpToolIdentifier.release(fromVersionText: tool.versionText) else { return flags }
        switch tool.flavor {
        case .mysql where skipSystemCommandReleases.contains(where: { $0.contains(release) }):
            return flags + ["--skip-system-command"]
        case .mariadb where sandboxReleases.contains(where: { $0.contains(release) }):
            return flags + ["--sandbox"]
        case .mysql, .mariadb, .unidentified:
            return flags
        }
    }

    private static let skipSystemCommandReleases: [Range<NativeDumpToolRelease>] = [
        NativeDumpToolRelease(8, 0, 40)..<NativeDumpToolRelease(8, 1, 0),
        NativeDumpToolRelease(8, 4, 3)..<NativeDumpToolRelease(8, 5, 0),
        NativeDumpToolRelease(9, 1, 0)..<NativeDumpToolRelease(Int.max, 0, 0)
    ]

    private static let sandboxReleases: [Range<NativeDumpToolRelease>] = [
        NativeDumpToolRelease(10, 6, 18)..<NativeDumpToolRelease(10, 7, 0),
        NativeDumpToolRelease(10, 11, 8)..<NativeDumpToolRelease(10, 12, 0),
        NativeDumpToolRelease(11, 4, 2)..<NativeDumpToolRelease(Int.max, 0, 0)
    ]

    static func pluginDirectory(_ folder: URL) -> [String] {
        ["--plugin-dir=\(folder.path)"]
    }

    static var plaintextPasswordRefusal: String {
        String(
            localized: "The server asked for the password in plain text, which TablePro sends only over TLS. Set SSL Mode to Required, or turn TLS on for the server."
        )
    }

    /// The protocol is always named, because both families read a host spelled `localhost` as their
    /// default socket. A socket also names `localhost`: measured with mysql 8.4.6 and mariadb
    /// 13.0.2, a `host=127.0.0.1` in an option file made MariaDB dial TCP and MySQL fail with 2047
    /// despite `--protocol=SOCKET`.
    static func endpoint(host: String, port: Int, socketPath: String?) -> [String] {
        guard let socketPath else { return ["--protocol=TCP", "-h", host, "-P", String(port)] }
        return ["--protocol=SOCKET", "-h", "localhost", "--socket=\(socketPath)"]
    }

    /// An IAM token reaches the server as a cleartext password over TLS. MySQL's clients refuse to
    /// send one unless told to; MariaDB's send it when the server asks and have no such flag.
    static func cleartextAuthentication(flavor: NativeDumpToolFlavor) -> [String] {
        switch flavor {
        case .mysql: return ["--enable-cleartext-plugin"]
        case .mariadb, .unidentified: return []
        }
    }

    /// Everything the connection holds beyond the mode. The certificate implies `--ssl` on MariaDB,
    /// so none of it is sent for a connection whose SSL is off, whatever the form left behind.
    private static func certificateFlags(_ ssl: SSLConfiguration) -> [String] {
        var flags: [String] = []
        if ssl.verifiesCertificate, !ssl.caCertificatePath.isEmpty {
            flags.append("--ssl-ca=\(ssl.caCertificatePath)")
        }
        if !ssl.clientCertificatePath.isEmpty {
            flags.append("--ssl-cert=\(ssl.clientCertificatePath)")
        }
        if !ssl.clientKeyPath.isEmpty {
            flags.append("--ssl-key=\(ssl.clientKeyPath)")
        }
        return flags
    }

    private static func disabledFlags(flavor: NativeDumpToolFlavor) -> [String] {
        switch flavor {
        case .mysql: return ["--ssl-mode=DISABLED"]
        case .mariadb: return ["--skip-ssl"]
        case .unidentified: return []
        }
    }

    private static func modeFlags(
        _ mode: SSLMode,
        flavor: NativeDumpToolFlavor,
        toolPath: String
    ) throws -> [String] {
        switch flavor {
        case .mysql:
            return [mysqlSSLMode(mode)]
        case .mariadb:
            return mode == .preferred
                ? ["--ssl", "--skip-ssl-verify-server-cert"]
                : ["--ssl", "--ssl-verify-server-cert"]
        case .unidentified:
            guard mode == .preferred else { throw unidentifiedToolError(toolPath) }
            return []
        }
    }

    /// A tool that answered nothing is not guessed at for a mode that promises encryption: picking
    /// the wrong family's spelling either fails the dump or, for the flag MariaDB accepts and
    /// ignores, sends it in cleartext.
    private static func unidentifiedToolError(_ toolPath: String) -> NativeDumpError {
        .incompatibleTool(
            message: String(
                format: String(
                    localized: """
                        TablePro could not tell whether %@ is MySQL's client or MariaDB's. They take \
                        different SSL options, and it will not guess for a connection that asks for \
                        an encrypted one. Reinstall the client tools and try again.
                        """),
                toolPath
            )
        )
    }

    static func mysqlSSLMode(_ mode: SSLMode) -> String {
        switch mode {
        case .disabled: return "--ssl-mode=DISABLED"
        case .preferred: return "--ssl-mode=PREFERRED"
        case .required: return "--ssl-mode=REQUIRED"
        case .verifyCa: return "--ssl-mode=VERIFY_CA"
        case .verifyIdentity: return "--ssl-mode=VERIFY_IDENTITY"
        }
    }

    /// What only MySQL's own `mysqldump` takes. MariaDB's stops on each with `unknown variable` or `unknown option`.
    /// Backup only: neither restore client knows them.
    ///
    /// On a server with GTIDs on, `mysqldump` writes the whole server's GTID history into the file unless told not to.
    /// Measured with 8.4.13: restoring that into the same server stops with error 3546 before any table is created,
    /// and an account without `RELOAD` or `FLUSH_TABLES` cannot make the dump at all.
    static func dumpCompatibility(tool: NativeDumpResolvedTool, serverVersion: String?) -> [String] {
        guard tool.flavor == .mysql else { return [] }
        return ["--set-gtid-purged=OFF"] + columnStatisticsFlags(tool: tool, serverVersion: serverVersion)
    }

    /// `mysqldump` 8.0 and newer read `information_schema.COLUMN_STATISTICS`, which no MariaDB
    /// server and no MySQL server before 8.0 has. Measured against MariaDB 12.3.3: the dump stops
    /// on `Unknown table 'column_statistics' in information_schema (1109)` and exits 2 having
    /// written part of the file. With this flag it exits 0.
    private static func columnStatisticsFlags(tool: NativeDumpResolvedTool, serverVersion: String?) -> [String] {
        guard let major = MySQLDumpToolIdentifier.majorVersion(fromVersionText: tool.versionText), major >= 8 else {
            return []
        }
        guard !serverHasColumnStatistics(serverVersion) else { return [] }
        return ["--skip-column-statistics"]
    }

    /// Answered from the server's own banner, and `true` when it cannot be read, so an unknown
    /// server keeps the argument list it has always had.
    static func serverHasColumnStatistics(_ serverVersion: String?) -> Bool {
        guard let serverVersion, !serverVersion.isEmpty else { return true }
        guard !serverVersion.lowercased().contains("mariadb") else { return false }
        guard let major = Int(serverVersion.prefix { $0.isNumber }) else { return true }
        return major >= 8
    }
}
