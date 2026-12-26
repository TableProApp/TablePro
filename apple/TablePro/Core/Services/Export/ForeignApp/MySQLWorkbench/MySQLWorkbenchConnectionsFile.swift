//
//  MySQLWorkbenchConnectionsFile.swift
//  TablePro
//

import Foundation
import TableProImport
import TableProPluginKit

// Workbench 8.0's connections.xml, a dump of its `db.mgmt.Connection` objects.
enum MySQLWorkbenchConnectionsFile {
    private static let connectionStruct = "db.mgmt.Connection"
    private static let driverPrefix = "com.mysql.rdbms.mysql.driver."
    private static let defaultSocket = "/tmp/mysql.sock"
    private static let sslModes: [SSLMode] = [.disabled, .preferred, .required, .verifyCa, .verifyIdentity]

    static func connections(in data: Data) throws -> [MySQLWorkbenchConnection] {
        // Workbench writes UTF-8 with no document type, so neither an entity nor another encoding is read.
        guard let text = String(data: data, encoding: .utf8), !text.contains("<!DOCTYPE") else {
            throw ForeignAppImportError.parseError("connections.xml is not a Workbench file")
        }
        let document: XMLDocument
        do {
            document = try XMLDocument(data: data, options: [.nodeLoadExternalEntitiesNever])
        } catch {
            throw ForeignAppImportError.parseError(error.localizedDescription)
        }
        guard document.dtd == nil, let root = document.rootElement(),
              let list = values(of: root).first(where: { attribute($0, "content-struct-name") == connectionStruct }) else {
            throw ForeignAppImportError.unsupportedFormat("connections.xml has no connection list")
        }
        return try values(of: list)
            .filter { attribute($0, "struct-name") == connectionStruct }
            .map { element in
                try Task.checkCancellation()
                return connection(from: element)
            }
    }

    // MARK: - Connection

    private static func connection(from element: XMLElement) -> MySQLWorkbenchConnection {
        let parameters = Parameters(element: keyed(element, "parameterValues"))
        let driverId = element.elements(forName: "link").first { attribute($0, "key") == "driver" }?.stringValue ?? ""
        let driver = driverId.hasPrefix(driverPrefix) ? String(driverId.dropFirst(driverPrefix.count)) : driverId
        let isSocket = driver == "native_socket"
        let (group, name) = splitGroup(keyed(element, "name")?.stringValue ?? "")

        let host = parameters.filled("hostName") ?? MySQLWorkbenchConnection.defaultHost
        let port = parameters.filled("port").flatMap { UInt16($0) }.map(Int.init) ?? MySQLWorkbenchConnection.defaultPort
        let username = parameters.text("userName")
        let socket = parameters.filled("socket")
        let sshHost = parameters.text("sshHost")

        let settings = ExportableConnection(
            name: name,
            host: isSocket ? MySQLWorkbenchConnection.defaultHost : host,
            port: port,
            database: parameters.text("schema"),
            username: username,
            type: type(of: driver, isWorkbenchDriver: driverId.hasPrefix(driverPrefix), parameters: parameters),
            sshConfig: driver == "native_sshtun" ? ssh(parameters, address: sshHost) : nil,
            sslConfig: ssl(parameters),
            additionalFields: isSocket
                ? [MySQLWorkbenchConnection.socketPathField: expandingTilde(socket ?? defaultSocket)]
                : nil
        )

        var identifier = keyed(element, "hostIdentifier")?.stringValue ?? ""
        if identifier.isEmpty {
            identifier = switch driver {
            case "native_socket": "Mysql@local:\(socket ?? "")"
            case "native_sshtun": "Mysql@\(host):\(port)@\(sshHost)"
            default: "Mysql@\(host):\(port)"
            }
        }
        var connection = MySQLWorkbenchConnection(
            sourceId: attribute(element, "id"),
            settings: settings,
            groupPath: group.map { [$0] } ?? [],
            password: .init(service: identifier, account: username)
        )
        if let ssh = settings.sshConfig {
            if let keyFile = parameters.filled("sshKeyFile") {
                connection.keyPassphrase = .init(service: "ssh_keyfile@\(expandingTilde(keyFile))", account: ssh.username)
            } else {
                connection.sshPassword = .init(service: "ssh@\(ssh.host):\(ssh.port ?? 22)", account: ssh.username)
            }
        }
        return connection
    }

    // Workbench has one MySQL driver and saves the version text of the server it last reached, which MariaDB signs.
    // A sign-in or driver TablePro lacks keeps its own name, so the review says why the row is unchecked.
    private static func type(of driver: String, isWorkbenchDriver: Bool, parameters: Parameters) -> String {
        guard isWorkbenchDriver else { return driver.isEmpty ? "unknown" : driver }
        switch driver {
        case "native", "native_socket", "native_sshtun":
            return parameters.text("serverVersion").lowercased().contains("mariadb") ? "MariaDB" : "MySQL"
        case "ldap_user_password", "ldap_sasl_kerberos":
            return "MySQL LDAP"
        case "ldap_kerberos":
            return "MySQL Kerberos"
        default:
            return driverPrefix + driver
        }
    }

    // Workbench's home screen groups by the text before the first slash of a name, one level deep.
    private static func splitGroup(_ name: String) -> (group: String?, name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let slash = trimmed.firstIndex(of: "/") else { return (nil, trimmed) }
        let group = trimmed[..<slash].trimmingCharacters(in: .whitespacesAndNewlines)
        let rest = trimmed[trimmed.index(after: slash)...].trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rest.isEmpty else { return (nil, trimmed) }
        return (group.isEmpty ? nil : group, rest)
    }

    private static func ssh(_ parameters: Parameters, address: String) -> ExportableSSHConfig {
        let (host, port) = MySQLWorkbenchConnection.splitPort(address.trimmingCharacters(in: .whitespacesAndNewlines))
        return MySQLWorkbenchConnection.ssh(
            host: host,
            port: port,
            username: parameters.text("sshUserName"),
            keyFile: parameters.filled("sshKeyFile")
        )
    }

    private static func ssl(_ parameters: Parameters) -> ExportableSSLConfig? {
        guard let written = parameters.filled("useSSL"), written != "0" else { return nil }
        let mode = Int(written).flatMap { sslModes.indices.contains($0) ? sslModes[$0].rawValue : nil }
        return ExportableSSLConfig(
            mode: mode ?? written,
            caCertificatePath: parameters.filled("sslCA"),
            clientCertificatePath: parameters.filled("sslCert"),
            clientKeyPath: parameters.filled("sslKey")
        )
    }

    // MARK: - XML

    private struct Parameters {
        let element: XMLElement?

        // A number is typed int or string depending on which form saved it, so every value is read as text.
        func text(_ key: String) -> String {
            element.flatMap { keyed($0, key) }?.stringValue ?? ""
        }

        func filled(_ key: String) -> String? {
            let value = text(key).trimmingCharacters(in: .whitespacesAndNewlines)
            return value.isEmpty ? nil : value
        }
    }

    private static func values(of element: XMLElement) -> [XMLElement] {
        element.elements(forName: "value")
    }

    private static func keyed(_ element: XMLElement, _ key: String) -> XMLElement? {
        values(of: element).first { attribute($0, "key") == key }
    }

    private static func attribute(_ element: XMLElement, _ name: String) -> String? {
        element.attribute(forName: name)?.stringValue
    }

    private static func expandingTilde(_ path: String) -> String {
        (path as NSString).expandingTildeInPath
    }
}
