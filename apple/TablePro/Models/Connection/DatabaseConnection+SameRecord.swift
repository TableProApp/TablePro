//
//  DatabaseConnection+SameRecord.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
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

    private var namedFiles: [String] {
        var files = sshConfig.namedFiles
        switch sshTunnelMode {
        case .disabled: break
        case .inline(let config), .profile(_, let config): files += config.namedFiles
        }
        files += [sslConfig.caCertificatePath, sslConfig.clientCertificatePath, sslConfig.clientKeyPath]
        if case .inline(let config) = cloudflareTunnelMode { files.append(config.binaryPath) }
        if case .inline(let config) = cloudSQLProxyMode { files.append(config.binaryPath) }
        if case .inline(let config) = tunnelCommandMode { files.append(config.executablePath) }
        return files
    }
}

extension SSHConfiguration {
    // The key, the agent socket and the remote file of the tunnel, then each jump host's key.
    var namedFiles: [String] {
        [privateKeyPath, agentSocketPath, remoteFilePath] + jumpHosts.map(\.privateKeyPath)
    }
}
