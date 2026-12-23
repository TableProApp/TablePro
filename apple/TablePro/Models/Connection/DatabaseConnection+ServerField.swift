//
//  DatabaseConnection+ServerField.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary

// libSQL and Cloudflare D1 read their server from a field of their own and never from Host, which keeps whatever the
// form or a pasted URL left there.
extension DatabaseType {
    var keepsServerInOwnField: Bool {
        ["libSQL", "Cloudflare D1"].contains(pluginTypeId)
    }

    // The fields a URL to this server fills, none for a type that dials Host. nil when the name is no host once it is
    // part of an address: `one.example%2F.two.example` decodes to a name that would open one.example.
    func serverFields(host: String, port: Int?) -> [String: String]? {
        switch pluginTypeId {
        case "libSQL":
            let server = HostListEndpoint.urlHost(host) + (port.map { ":\($0)" } ?? "")
            guard let address = URLComponents(string: "https://\(server)"),
                  address.host.map(ConnectionURLParser.bareHost) == host,
                  let databaseURL = address.string else { return nil }
            return ["libsqlMode": "remote", "databaseUrl": databaseURL]
        case "Cloudflare D1":
            return ["cfAccountId": host]
        default:
            return [:]
        }
    }
}

extension DatabaseConnection {
    // This connection with Host and Port saying what the driver reads. nil when no URL can name its server: a libSQL
    // file, an `http://` address or one with a path, and an empty field.
    var withServerInHost: DatabaseConnection? {
        var addressed = self
        switch type.pluginTypeId {
        case "libSQL":
            let field = additionalFields["databaseUrl"]?.trimmingCharacters(in: .whitespaces) ?? ""
            guard additionalFields["libsqlMode"] != "local",
                  let url = URLComponents(string: field), ["https", "libsql"].contains(url.scheme?.lowercased()),
                  ["", "/"].contains(url.path), let host = url.host, !host.isEmpty else { return nil }
            addressed.host = ConnectionURLParser.bareHost(host)
            addressed.port = url.port ?? type.defaultPort
        case "Cloudflare D1":
            let account = additionalFields["cfAccountId"]?.trimmingCharacters(in: .whitespaces) ?? ""
            guard !account.isEmpty else { return nil }
            addressed.host = account
            addressed.port = type.defaultPort
        default:
            break
        }
        return addressed
    }

    // The server a link connects to, which its consent alert names and its trust covers.
    var linkedServer: (host: String, port: Int) {
        (withServerInHost ?? self).serverEndpoint
    }
}
