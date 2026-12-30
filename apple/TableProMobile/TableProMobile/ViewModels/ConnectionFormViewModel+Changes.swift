import Foundation
import TableProConnectionLibrary
import TableProModels

nonisolated struct ConnectionFormSecrets: Equatable, Sendable {
    var password = ""
    var sshPassword = ""
    var sshKeyPassphrase = ""
    var privateKey: String?
    var jumpHostCredentials: [UUID: JumpHostCredential] = [:]
    var totpSecret = ""
    var iam = ConnectionIAMSecrets()
}

nonisolated struct ConnectionFormSecretWrites: Equatable, Sendable {
    var password: String?
    // The stored one belonged to the type the form left.
    var deletesPassword = false
    var sshPassword: String?
    var sshKeyPassphrase: String?
    var totpSecret: String?
    var iam = ConnectionIAMSecretWrites()
}

nonisolated struct ConnectionFormSnapshot: Equatable, Sendable {
    var edits: ConnectionFormEdits
    var secrets: ConnectionFormSecrets
    var stagedCertificates: [CertificateRole: String]
    var removedStoredCertificates: Set<CertificateRole>
    // A file picked again at the same path is an edit: it replaces the bookmark the connection opens through.
    var pendingFile: ConnectionFormViewModel.PendingDatabaseFile?

    // The other spelling of é in a path can be another file, which `==` alone would read as this one.
    static func == (lhs: ConnectionFormSnapshot, rhs: ConnectionFormSnapshot) -> Bool {
        lhs.edits == rhs.edits
            && StoredFilePath.sameText(lhs.edits.database, rhs.edits.database)
            && StoredFilePath.sameText(lhs.edits.sshTunnel?.privateKeyPath, rhs.edits.sshTunnel?.privateKeyPath)
            && lhs.secrets == rhs.secrets
            && lhs.stagedCertificates == rhs.stagedCertificates
            && lhs.removedStoredCertificates == rhs.removedStoredCertificates
            && lhs.pendingFile == rhs.pendingFile
    }
}

extension ConnectionFormViewModel {
    var snapshot: ConnectionFormSnapshot {
        ConnectionFormSnapshot(
            edits: edits,
            secrets: secretsAfterSave,
            stagedCertificates: pendingCertificates,
            removedStoredCertificates: removedCertificates.intersection(storedCertificateRoles),
            pendingFile: pendingFile
        )
    }

    var openingEdits: ConnectionFormEdits? {
        guard isEditing else { return nil }
        return baseline?.edits
    }

    var hasChanges: Bool {
        guard let baseline else { return false }
        return snapshot != baseline
    }

    var changesSecrets: Bool {
        guard let baseline else { return false }
        let current = snapshot
        return current.secrets != baseline.secrets
            || current.stagedCertificates != baseline.stagedCertificates
            || current.removedStoredCertificates != baseline.removedStoredCertificates
    }

    var reconnectsAfterSave: Bool {
        isEditing && changesSecrets
    }

    // A changed secret or a bookmark replaced at the same path reconnects the open screen, and a record that dials
    // differently drops its session. Read against the record as stored now, which another window can have moved.
    func redialsAfterSave(over current: DatabaseConnection) -> Bool {
        guard isEditing else { return false }
        return reconnectsAfterSave
            || replacesBookmark(over: current)
            || !applyingEdits(to: current).dialsTheSameWay(as: current)
    }

    var secretWrites: ConnectionFormSecretWrites {
        ConnectionFormSecretWrites(
            password: Self.changedSecret(password, loaded: storedSecrets.password),
            deletesPassword: leavesPasswordBehind && password.isEmpty && !storedSecrets.password.isEmpty,
            sshPassword: sshEnabled ? Self.changedSecret(sshPassword, loaded: storedSecrets.sshPassword) : nil,
            sshKeyPassphrase: sshEnabled
                ? Self.changedSecret(sshKeyPassphrase, loaded: storedSecrets.sshKeyPassphrase)
                : nil,
            totpSecret: sshEnabled ? Self.changedSecret(totpSecret, loaded: storedSecrets.totpSecret) : nil,
            iam: iamSecretWrites
        )
    }

    private var secretsAfterSave: ConnectionFormSecrets {
        ConnectionFormSecrets(
            password: password.isEmpty && !leavesPasswordBehind ? storedSecrets.password : password,
            sshPassword: sshEnabled && !sshPassword.isEmpty ? sshPassword : storedSecrets.sshPassword,
            sshKeyPassphrase: sshEnabled && !sshKeyPassphrase.isEmpty ? sshKeyPassphrase : storedSecrets.sshKeyPassphrase,
            privateKey: pastedPrivateKey,
            jumpHostCredentials: jumpHostCredentialsUnreadable ? storedSecrets.jumpHostCredentials : jumpHostCredentials,
            totpSecret: sshEnabled && !totpSecret.isEmpty ? totpSecret : storedSecrets.totpSecret,
            iam: iamSecretsAfterSave
        )
    }

    // A file's key is no server's password, and the other way round. Neither is an access token another server's.
    var leavesPasswordBehind: Bool {
        guard let existingConnection else { return false }
        return (existingConnection.type == .sqlite) != (type == .sqlite)
            || takesToken(as: existingConnection.type) != takesToken(as: type)
    }

    private static func changedSecret(_ value: String, loaded: String) -> String? {
        value.isEmpty || value == loaded ? nil : value
    }
}
