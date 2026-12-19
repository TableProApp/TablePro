//
//  MariaDBPluginConnection+Transport.swift
//  MySQLDriverPlugin
//

import CMariaDB
import Foundation
import os
import TableProMySQLCore
import TableProPluginKit

enum MySQLTransport: Sendable, Equatable {
    private static let logger = Logger(subsystem: "com.TablePro", category: "MySQLTransport")

    case tcp(host: String, port: UInt32)
    case unixSocket(path: String)

    init(host: String, port: Int, additionalFields: [String: String]) {
        if let path = MySQLLocalSocket.path(in: additionalFields) {
            self = .unixSocket(path: path)
        } else {
            self = .tcp(host: host, port: UInt32(clamping: port))
        }
    }

    var isUnixSocket: Bool {
        if case .unixSocket = self { return true }
        return false
    }

    var pathIssue: MySQLLocalSocket.PathIssue? {
        guard case .unixSocket(let path) = self else { return nil }
        return MySQLLocalSocket.issue(for: path)
    }

    // A socket dial hands Connector/C the literal `localhost`, so only a TCP host reaches it as typed.
    var hostIssue: String? {
        guard case .tcp(let host, _) = self, MySQLHostArgument.isConnectionString(host) else { return nil }
        return MySQLHostArgument.refusalMessage
    }

    func configureProtocol(on handle: UnsafeMutablePointer<MYSQL>) {
        let selected = isUnixSocket ? MYSQL_PROTOCOL_SOCKET : MYSQL_PROTOCOL_TCP
        var value = UInt32(selected.rawValue)
        mysql_options(handle, MYSQL_OPT_PROTOCOL, &value)
    }

    // An UPDATE then reports the rows it matched, not only those whose value changed, so a save can tell a row that
    // already held the value from one that is gone.
    static let clientFlags = UInt(CLIENT_FOUND_ROWS)

    /// Connector/C takes the socket path only when the host is NULL or exactly `localhost`.
    func realConnect(
        _ handle: UnsafeMutablePointer<MYSQL>,
        user: String,
        password: String?,
        database: String?
    ) -> UnsafeMutablePointer<MYSQL>? {
        switch self {
        case .tcp(let host, let port):
            let connected = mysql_real_connect(handle, host, user, password, database, port, nil, Self.clientFlags)
            // Every session and kill connection dials through here, and a session's socket outlives the connect.
            if connected != nil, !MySQLSocketKeepalive.enable(on: mysql_get_socket(handle)) {
                Self.logger.warning("TCP keepalive could not be set: errno \(errno, privacy: .public)")
            }
            return connected
        case .unixSocket(let path):
            return mysql_real_connect(handle, "localhost", user, password, database, 0, path, Self.clientFlags)
        }
    }
}

extension MariaDBPluginError {
    init(_ issue: MySQLLocalSocket.PathIssue) {
        self.init(code: 0, message: issue.message, sqlState: nil)
    }
}
