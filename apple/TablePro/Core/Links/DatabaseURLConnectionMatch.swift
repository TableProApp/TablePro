//
//  DatabaseURLConnectionMatch.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProCoreTypes
import TableProPluginKit
import TableProSSHConfig

internal enum DatabaseURLConnectionMatch {
    // A socket URL always says localhost, so only the socket file tells two local servers apart.
    internal static func matches(saved: DatabaseConnection, parsed: ParsedConnectionURL) -> Bool {
        guard saved.type == parsed.type else { return false }
        if parsed.namesDatabaseFile {
            // A relative path, which a link may carry, matches only its own text. Memory and an empty path name no file.
            return localFilePath(of: saved).map {
                (!$0.isEmpty && $0 != ":memory:" && StoredFilePath.sameText($0, parsed.database))
                    || StoredFilePath.namesSameFile($0, parsed.database)
            } ?? false
        }
        guard sharesSSHServer(saved: saved, parsed: parsed), let saved = saved.withServerInHost else { return false }
        let snapshot = PluginMetadataRegistry.shared.snapshot(for: saved.type)
        if let endpoint = snapshot?.capabilities.serverEndpointFields, parsed.additionalFields[endpoint.hostFieldId] != nil {
            guard saved.activeServerEndpointFields != nil else { return false }
            return sharesServerFields(saved: saved, parsed: parsed, fields: snapshot?.connection.additionalConnectionFields ?? [])
        }
        guard saved.database == parsed.database,
              parsed.username.isEmpty || saved.username == parsed.username,
              saved.localSocketFile == parsed.localSocketFile
        else { return false }
        guard parsed.localSocketFile == nil else { return true }
        guard sharesHost(saved: saved, parsed: parsed) else { return false }
        // Without a password a link that names no port opens the connection on any. The parser reports a written
        // default port as none too, so a password, which must not reach another server, goes only to the port it means.
        guard !parsed.password.isEmpty else { return parsed.port == nil || saved.port == parsed.port }
        return saved.port == parsed.resolvedPort && !saved.reachesItsServerAnotherWay
    }

    // A URL that writes a SQL Server instance's port is read without the instance's name, so a name saved beside that port
    // is left out here too.
    private static func sharesHost(saved: DatabaseConnection, parsed: ParsedConnectionURL) -> Bool {
        if saved.host == parsed.host { return true }
        guard saved.type == .mssql, saved.port == parsed.resolvedPort else { return false }
        let server = ServerInstanceName(saved.host)
        return server.instanceToFind(port: saved.port) == nil && server.host == parsed.host
    }

    // Behind SSH, `localhost` is another server on each SSH host, and the link's passwords would go to the wrong one.
    private static func sharesSSHServer(saved: DatabaseConnection, parsed: ParsedConnectionURL) -> Bool {
        guard let host = parsed.sshHost else { return true }
        let ssh = saved.resolvedSSHConfig
        let username = parsed.sshUsername ?? ""
        return ssh.enabled && ssh.host == host
            && (ssh.port ?? 22) == (parsed.sshPort ?? 22)
            && (username.isEmpty || ssh.username == username)
    }

    // A saved file connection keeps whatever host and port the form defaulted to, and DuckDB keeps its path in a
    // field of its own, falling back to `database` as its driver does. A row that dials a server, reads its file
    // over SSH, or hides its file field (a MotherDuck row keeps the path it had in Local File) opens no local file.
    private static func localFilePath(of saved: DatabaseConnection) -> String? {
        guard saved.activeServerEndpointFields == nil, !saved.opensRemoteDatabaseFile,
              !saved.opensRemoteDatabaseSession else { return nil }
        let snapshot = PluginMetadataRegistry.shared.snapshot(for: saved.type)
        let field = snapshot?.capabilities.localFilePathField ?? .database
        if case .additionalField(let id) = field, let fields = snapshot?.connection.additionalConnectionFields,
           let pathField = fields.first(where: { $0.id == id }),
           !fields.isVisible(pathField, forValues: saved.additionalFields) {
            return nil
        }
        let path = saved.localFilePath(in: field)
        return path.isEmpty ? saved.database : path
    }

    // Such a row leaves the built-in host and database at placeholders, so the fields the link sets decide. TLS is left
    // out as on every other link, and a field the link leaves out matches any value, as a port does.
    private static func sharesServerFields(
        saved: DatabaseConnection,
        parsed: ParsedConnectionURL,
        fields: [ConnectionField]
    ) -> Bool {
        let tlsFieldIds = Set(fields.filter(DriverTLSMode.isModeField).map(\.id))
        return fields.allSatisfy { field in
            guard let linked = parsed.additionalFields[field.id],
                  !tlsFieldIds.contains(field.id), !tlsFieldIds.contains(field.visibleWhen?.fieldId ?? ""),
                  fields.isVisible(field, forValues: saved.additionalFields)
            else { return true }
            let stored = (saved.additionalFields[field.id] ?? "").trimmingCharacters(in: .whitespaces)
            return (stored.isEmpty ? (field.defaultValue ?? "") : stored) == linked
        }
    }
}
