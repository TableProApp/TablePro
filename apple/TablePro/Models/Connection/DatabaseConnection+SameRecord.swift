//
//  DatabaseConnection+SameRecord.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig

extension DatabaseConnection {
    // `==` reads two spellings of é in a file path, which can be two files, as one, so a record that changed only so
    // would read as unchanged. The database file and the access given to it are in the first two; every other file the
    // record names is in `namedFiles`.
    func isSameRecord(as other: DatabaseConnection) -> Bool {
        self == other
            && StoredFilePath.sameText(database, other.database)
            && StoredFilePath.sameText(additionalFields, other.additionalFields)
            && StoredFilePath.sameText(namedFiles, other.namedFiles)
    }

    var namedFiles: [String] {
        sshFiles + sslConfig.namedFiles + cloudflareTunnelMode.namedFiles + cloudSQLProxyMode.namedFiles
            + tunnelCommandMode.namedFiles
    }

    // The tunnel's own configuration and the one its mode carries.
    var sshFiles: [String] {
        sshConfig.namedFiles + sshTunnelMode.namedFiles
    }
}

extension ConnectionFormEdits {
    var namedFiles: [String] {
        sshConfig.namedFiles + sshTunnelMode.namedFiles + sslConfig.namedFiles + cloudflareTunnelMode.namedFiles
            + cloudSQLProxyMode.namedFiles + tunnelCommandMode.namedFiles
    }
}

extension SSHConfiguration {
    // The key, the agent socket and the remote file of the tunnel, then each jump host's key.
    var namedFiles: [String] {
        [privateKeyPath, agentSocketPath, remoteFilePath] + jumpHosts.map(\.privateKeyPath)
    }
}

extension SSHTunnelMode {
    var namedFiles: [String] {
        switch self {
        case .disabled: []
        case .inline(let config), .profile(_, let config): config.namedFiles
        }
    }
}

extension SSLConfiguration {
    var namedFiles: [String] {
        [caCertificatePath, clientCertificatePath, clientKeyPath]
    }
}

extension CloudflareTunnelMode {
    var namedFiles: [String] {
        guard case .inline(let config) = self else { return [] }
        return [config.binaryPath]
    }
}

extension CloudSQLProxyMode {
    var namedFiles: [String] {
        guard case .inline(let config) = self else { return [] }
        return [config.binaryPath]
    }
}

extension TunnelCommandMode {
    // A custom tunnel runs the first word of its command, so the command names a file too.
    var namedFiles: [String] {
        guard case .inline(let config) = self else { return [] }
        return [config.executablePath, config.command]
    }
}
