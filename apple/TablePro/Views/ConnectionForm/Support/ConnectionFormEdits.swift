//
//  ConnectionFormEdits.swift
//  TablePro
//

import Foundation
import TableProAutocomplete
import TableProConnectionLibrary
import TableProSSHConfig

struct ConnectionFormEdits: Equatable {
    var name: String
    var host: String
    var port: Int
    var database: String
    var username: String
    var type: DatabaseType
    var sshConfig: SSHConfiguration
    var sslConfig: SSLConfiguration
    var color: ConnectionColor
    var iconName: String?
    var tagIds: [UUID]
    var groupId: UUID?
    var sshProfileId: UUID?
    var sshTunnelMode: SSHTunnelMode
    var credentialMode: CredentialMode
    var cloudflareTunnelMode: CloudflareTunnelMode
    var cloudSQLProxyMode: CloudSQLProxyMode
    var socksProxyMode: SOCKSProxyMode
    var tunnelCommandMode: TunnelCommandMode
    var safeModeLevel: SafeModeLevel
    var aiPolicy: AIConnectionPolicy?
    var aiRules: String?
    var externalAccess: ExternalAccessLevel
    var connectTimeoutSeconds: Int?
    var queryTimeoutSeconds: Int?
    var binaryInlineLimitKilobytes: Int?
    var completionIdentifierCase: SQLIdentifierCase = .default
    var commitMode: ConnectionCommitMode = .automatic
    var redisDatabase: Int?
    var startupCommands: String?
    var localOnly: Bool
    var additionalFields: [String: String]
    var ownedAdditionalFieldIDs: Set<String>
    var maskingRules: [MaskingRule] = []
    var revokedAIAlwaysAllowedTools: Set<String> = []

    static let appManagedAdditionalFieldIDs: Set<String> = Set(FileBoundGrant.all.map(\.pathFieldId)).union([
        "preConnectScript",
        DatabaseConnection.postDisconnectScriptKey,
        DatabaseConnection.scriptTimeoutSecondsKey,
        "promptForPassword",
        DatabaseConnection.connectTimeoutSecondsKey,
        DatabaseConnection.queryTimeoutSecondsKey,
        DatabaseConnection.binaryInlineLimitKilobytesKey,
        DatabaseConnection.completionIdentifierCaseKey,
        DatabaseConnection.commitModeKey,
        DatabaseConnection.maskingRulesKey,
        DatabaseConnection.sshForwardUnixSocketPathKey,
        MySQLLocalSocket.fieldKey,
        ConnectionEnvironment.fieldKey
    ])

    func applied(to base: DatabaseConnection) -> DatabaseConnection {
        var result = base
        result.name = name
        result.host = host
        result.port = port
        result.database = database
        result.username = username
        result.type = type
        result.sshConfig = sshConfig
        result.sslConfig = sslConfig
        result.color = color
        result.iconName = iconName
        result.tagIds = tagIds
        result.groupId = groupId
        result.sshProfileId = sshProfileId
        result.sshTunnelMode = sshTunnelMode
        result.credentialMode = credentialMode
        result.cloudflareTunnelMode = cloudflareTunnelMode
        result.cloudSQLProxyMode = cloudSQLProxyMode
        result.socksProxyMode = socksProxyMode
        result.tunnelCommandMode = tunnelCommandMode
        result.preferredSafeModeLevel = safeModeLevel
        result.aiPolicy = aiPolicy
        result.aiRules = aiRules
        result.externalAccess = externalAccess
        result.redisDatabase = redisDatabase
        result.startupCommands = startupCommands
        result.localOnly = localOnly
        result.additionalFields = mergedAdditionalFields(onto: base.additionalFields)
        result.connectTimeoutSeconds = connectTimeoutSeconds
        result.queryTimeoutSeconds = queryTimeoutSeconds
        result.binaryInlineLimitKilobytes = binaryInlineLimitKilobytes
        result.completionIdentifierCase = completionIdentifierCase
        result.commitMode = commitMode
        result.maskingRules = maskingRules
        // Subtract, never assign: a grant recorded while the form was open stays.
        result.aiAlwaysAllowedTools.subtract(revokedAIAlwaysAllowedTools)
        return result
    }

    // Writes only what changed since `baseline`; typed properties sit over additionalFields keys, so both sides apply first.
    func applied(to fresh: DatabaseConnection, since baseline: ConnectionFormEdits?) -> DatabaseConnection {
        guard let baseline else { return applied(to: fresh) }
        let mine = applied(to: fresh)
        let theirs = baseline.applied(to: fresh)
        var result = fresh

        // By bytes for the files a setting names: `==` reads two spellings of é, which can be two files, as one.
        func merge<Value: Equatable>(
            _ keyPath: WritableKeyPath<DatabaseConnection, Value>,
            files: (DatabaseConnection) -> [String] = { _ in [] }
        ) {
            if mine[keyPath: keyPath] != theirs[keyPath: keyPath]
                || !StoredFilePath.sameText(files(mine), files(theirs)) {
                result[keyPath: keyPath] = mine[keyPath: keyPath]
            }
        }
        merge(\.name)
        merge(\.host)
        merge(\.port)
        if !StoredFilePath.sameText(mine.database, theirs.database) {
            result.database = mine.database
        }
        merge(\.username)
        merge(\.type)
        merge(\.sslConfig, files: \.sslConfig.namedFiles)
        merge(\.color)
        merge(\.iconName)
        merge(\.tagIds)
        merge(\.groupId)
        merge(\.credentialMode)
        merge(\.preferredSafeModeLevel)
        merge(\.aiPolicy)
        merge(\.aiRules)
        merge(\.externalAccess)
        merge(\.redisDatabase)
        merge(\.startupCommands)
        merge(\.localOnly)

        // One transport at a time: a switch made here replaces the stored transports whole, and a switch another
        // writer made stays whole. Another writer's switch is read from the transport the load shows, since a record
        // an older build stored with two shows only the first.
        if mine.switchedOnTransports != theirs.switchedOnTransports {
            result.takeTransports(from: mine)
        } else if fresh.switchedOnTransports.first == theirs.switchedOnTransports.first {
            merge(\.cloudflareTunnelMode, files: \.cloudflareTunnelMode.namedFiles)
            merge(\.cloudSQLProxyMode, files: \.cloudSQLProxyMode.namedFiles)
            merge(\.socksProxyMode)
            merge(\.tunnelCommandMode, files: \.tunnelCommandMode.namedFiles)
            // One tunnel description: a half-merged trio would name a profile with another tunnel's settings.
            if mine.sshConfig != theirs.sshConfig
                || mine.sshProfileId != theirs.sshProfileId
                || mine.sshTunnelMode != theirs.sshTunnelMode
                || !StoredFilePath.sameText(mine.sshFiles, theirs.sshFiles) {
                result.sshConfig = mine.sshConfig
                result.sshProfileId = mine.sshProfileId
                result.sshTunnelMode = mine.sshTunnelMode
            }
        }
        // So Save and Test use the transport the editor shows, never two at once, which would connect directly.
        result.keepOnlyFirstTransport()

        // By bytes: two spellings of é can be two files, and a path field holding the other one would be dropped.
        for key in Set(mine.additionalFields.keys).union(theirs.additionalFields.keys)
            where !Self.grantFieldIds.contains(key)
            && !StoredFilePath.sameText(mine.additionalFields[key], theirs.additionalFields[key]) {
            result.additionalFields[key] = mine.additionalFields[key]
        }
        for grant in FileBoundGrant.all {
            mergeFileBoundGrant(grant, into: &result, mine: mine, theirs: theirs)
        }

        result.aiAlwaysAllowedTools.subtract(revokedAIAlwaysAllowedTools)
        return result
    }

    private static let grantFieldIds = Set(FileBoundGrant.all.flatMap { [$0.fieldId, $0.pathFieldId] })

    // Whether the save would drop a file or switch edit: the record opens another file by now, or none, as after a move
    // to Remote on another device. The core refuses that save as `storage.connection_file_moved`.
    func movesFileAway(from fresh: DatabaseConnection, since baseline: ConnectionFormEdits?) -> Bool {
        guard let baseline else { return false }
        let mine = applied(to: fresh)
        let theirs = baseline.applied(to: fresh)
        let merged = applied(to: fresh, since: baseline)
        return FileBoundGrant.all.contains { grant in
            merged.type.rawValue == grant.typeId
                && Self.isFileBoundGrantEdited(grant, mine: mine, theirs: theirs)
                && !StoredFilePath.sameText(merged.openedFile(of: grant), mine.openedFile(of: grant))
        }
    }

    private static func isFileBoundGrantEdited(
        _ grant: FileBoundGrant,
        mine: DatabaseConnection,
        theirs: DatabaseConnection
    ) -> Bool {
        mine.type != theirs.type
            || !StoredFilePath.sameText(mine.openedFile(of: grant), theirs.openedFile(of: grant))
            || [grant.fieldId, grant.pathFieldId].contains {
                !StoredFilePath.sameText(mine.additionalFields[$0], theirs.additionalFields[$0])
            }
    }

    // One setting in two fields, merged as a pair. The form's pair is for the file the form opens, so it is taken only
    // where the merged record opens that file too; a file another device chose meanwhile keeps that device's pair, and
    // the save refuses first (`movesFileAway`).
    private func mergeFileBoundGrant(
        _ grant: FileBoundGrant,
        into result: inout DatabaseConnection,
        mine: DatabaseConnection,
        theirs: DatabaseConnection
    ) {
        let keys = [grant.fieldId, grant.pathFieldId]
        let isSwitchEdited = keys.contains { !StoredFilePath.sameText(mine.additionalFields[$0], theirs.additionalFields[$0]) }
        func takeMine() {
            for key in keys {
                result.additionalFields[key] = mine.additionalFields[key]
            }
        }
        guard result.type.rawValue == grant.typeId else {
            if isSwitchEdited { takeMine() }
            return
        }
        guard Self.isFileBoundGrantEdited(grant, mine: mine, theirs: theirs),
              StoredFilePath.sameText(result.openedFile(of: grant), mine.openedFile(of: grant))
        else { return }
        takeMine()
        result.settleFileBoundGrant()
    }

    private func mergedAdditionalFields(onto existing: [String: String]) -> [String: String] {
        var merged = existing
        for id in ownedAdditionalFieldIDs {
            merged.removeValue(forKey: id)
        }
        for (id, value) in additionalFields {
            merged[id] = value
        }
        return merged
    }
}

extension DatabaseConnection {
    // The SSH trio counts once, whether it forwards a port or opens a remote file. In the order the editor's load picks
    // from, since an older build could store more than one.
    var switchedOnTransports: [ConnectionTunnelKind] {
        var kinds: [ConnectionTunnelKind] = []
        if sshTunnelMode != .disabled { kinds.append(.ssh) }
        if isCloudflareEnabled { kinds.append(.cloudflare) }
        if isCloudSQLProxyEnabled { kinds.append(.cloudSQLProxy) }
        if isSOCKSProxyEnabled { kinds.append(.socksProxy) }
        if isTunnelCommandEnabled { kinds.append(.tunnelCommand) }
        return kinds
    }
}

extension DatabaseConnection {
    // SSH sorts first, so it is never one of those turned off.
    mutating func keepOnlyFirstTransport() {
        for kind in switchedOnTransports.dropFirst() {
            switch kind {
            case .cloudflare: cloudflareTunnelMode = .disabled
            case .cloudSQLProxy: cloudSQLProxyMode = .disabled
            case .socksProxy: socksProxyMode = .disabled
            case .tunnelCommand: tunnelCommandMode = .disabled
            case .ssh, .remoteFile, .remoteDatabaseSession: break
            }
        }
    }
}

private extension DatabaseConnection {
    mutating func takeTransports(from other: DatabaseConnection) {
        sshConfig = other.sshConfig
        sshProfileId = other.sshProfileId
        sshTunnelMode = other.sshTunnelMode
        cloudflareTunnelMode = other.cloudflareTunnelMode
        cloudSQLProxyMode = other.cloudSQLProxyMode
        socksProxyMode = other.socksProxyMode
        tunnelCommandMode = other.tunnelCommandMode
        additionalFields[Self.sshForwardUnixSocketPathKey] = other.additionalFields[Self.sshForwardUnixSocketPathKey]
    }
}
