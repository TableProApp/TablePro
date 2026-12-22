//
//  ConnectionDraft+FileBoundGrant.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProSSHConfig

extension ConnectionDraft {
    var fileBoundGrant: FileBoundGrant? { FileBoundGrant.of(typeId: type.rawValue) }

    func openedFile(of grant: FileBoundGrant) -> String? {
        grant.openedFile(database: database, fields: fieldValues)
    }

    // `==` reads two spellings of é as one, so picking the other one of a file would leave the draft as it was.
    func isSameDraft(as other: ConnectionDraft) -> Bool {
        self == other
            && StoredFilePath.sameText(database, other.database)
            && StoredFilePath.sameText(fieldValues, other.fieldValues)
            && StoredFilePath.sameText(namedFiles, other.namedFiles)
    }

    // Every other file the draft names: sockets, the tunnel's keys and binaries, and the TLS files.
    private var namedFiles: [String] {
        var files = [localSocketPath, sshForwardUnixSocketPath]
        files += [ssh.privateKeyPath, ssh.customAgentSocketPath, ssh.remoteFilePath] + ssh.jumpHosts.map(\.privateKeyPath)
        files += ssh.profileSnapshot?.namedFiles ?? []
        files += [ssl.caCertPath, ssl.clientCertPath, ssl.clientKeyPath]
        // A custom tunnel runs the first word of its command, so the command names a file too.
        files += [
            cloudflare.binaryPath, cloudSQLProxy.binaryPath, tunnelCommand.config.executablePath,
            tunnelCommand.config.command,
        ]
        return files
    }

    // Every edit ends here, so picking, typing or pasting another file turns the setting off in the same step.
    mutating func settleFileBoundGrant() {
        guard let grant = fileBoundGrant else { return }
        fieldValues = grant.settled(fieldValues, for: openedFile(of: grant))
    }
}
