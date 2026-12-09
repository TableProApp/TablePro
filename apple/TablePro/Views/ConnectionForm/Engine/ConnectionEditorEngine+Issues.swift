//
//  ConnectionEditorEngine+Issues.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig

extension ConnectionEditorEngine {
    private struct PendingIssue {
        let row: EditorRow
        let message: String
        var severity: FieldIssue.Severity = .error
        var fallbackRow: EditorRow?
    }

    // Every issue names a row the layout shows enabled; one whose row is hidden or disabled moves to its fallback or is
    // dropped.
    static func issues(
        _ draft: ConnectionDraft,
        _ traits: ConnectionTypeTraits,
        _ context: EditorContext,
        layout: EditorLayout? = nil
    ) -> [FieldIssue] {
        let layout = layout ?? self.layout(draft, traits, context)
        // First, so a row says why it is empty before it says it needs a value.
        var pending = clearedSecretIssues(draft, context)
        pending += generalIssues(draft, traits, context, layout: layout)
        pending += transportIssues(draft, traits, context)
        pending += sslIssues(draft, traits)
        pending += optionIssues(draft, traits, layout: layout)

        var issues: [FieldIssue] = []
        for item in pending {
            let row = layout.isEnabled(item.row) ? item.row : item.fallbackRow
            guard let row, layout.isEnabled(row), let facet = layout.facet(containing: row) else { continue }
            let issue = FieldIssue(facet: facet, row: row, message: item.message, severity: item.severity)
            if !issues.contains(issue) {
                issues.append(issue)
            }
        }
        return issues
    }

    private static func clearedSecretIssues(_ draft: ConnectionDraft, _ context: EditorContext) -> [PendingIssue] {
        context.clearedSecrets
            .filter { secretValue($0, in: draft).isEmpty }
            .map(row(for:))
            .sorted { $0.accessibilityIdentifier < $1.accessibilityIdentifier }
            .map { row in
                PendingIssue(
                    row: row,
                    message: String(localized: "This connection changed outside this window. Enter it again."),
                    severity: .warning
                )
            }
    }

    // MARK: - General

    private static func generalIssues(
        _ draft: ConnectionDraft,
        _ traits: ConnectionTypeTraits,
        _ context: EditorContext,
        layout: EditorLayout
    ) -> [PendingIssue] {
        var pending: [PendingIssue] = []
        if draft.database.trimmingCharacters(in: .whitespaces).isEmpty {
            switch traits.connectionMode {
            case .fileBased:
                pending.append(PendingIssue(row: .builtIn(.databaseFile), message: String(localized: "Choose a database file.")))
            case .apiOnly where traits.showsBuiltInDatabaseField:
                pending.append(PendingIssue(row: .builtIn(.database), message: String(localized: "Enter a database name.")))
            default:
                break
            }
        }
        if let issue = portIssue(draft.portText) {
            pending.append(PendingIssue(row: .builtIn(.port), message: issue))
        }
        pending += pluginFieldIssues(draft, traits, context, layout: layout)
        pending += hostListIssues(draft, traits)
        if usesLocalSocket(draft, traits) {
            if let endpoint = localSocketEndpoint(draft, traits) {
                if let issue = endpoint.issue {
                    pending.append(PendingIssue(row: .builtIn(.localSocketPath), message: issue))
                }
            } else {
                pending.append(PendingIssue(
                    row: .builtIn(.localSocketPath),
                    message: String(format: String(localized: "%@ is required"), String(localized: "Socket"))
                ))
            }
        }
        if credentialProfileIsMissing(draft, context), !context.credentialProfilesLoadFailed {
            pending.append(PendingIssue(
                row: .builtIn(.credentialProfile),
                message: String(localized: "This profile isn't on this Mac."),
                severity: .warning
            ))
        }
        return pending
    }

    // A linked profile supplies its own secure fields at connect, so an empty copy here blocks nothing.
    private static func pluginFieldIssues(
        _ draft: ConnectionDraft,
        _ traits: ConnectionTypeTraits,
        _ context: EditorContext,
        layout: EditorLayout
    ) -> [PendingIssue] {
        let suppliedByProfile = Set(context.credentialProfile(draft.credentials.mode.profileId)?.secureFieldIds ?? [])
        var pending: [PendingIssue] = []
        for field in traits.fields where layout.contains(.plugin(fieldID: field.id)) {
            let row = EditorRow.plugin(fieldID: field.id)
            switch field.content {
            case .plain:
                let value = value(of: field, in: draft)
                if field.isRequired, !suppliedByProfile.contains(field.id),
                   value.trimmingCharacters(in: .whitespaces).isEmpty {
                    pending.append(PendingIssue(row: row, message: String(format: String(localized: "%@ is required"), field.label)))
                }
                if let rangeIssue = field.rangeIssue(in: draft.fieldValues[field.id] ?? "") {
                    pending.append(PendingIssue(row: row, message: rangeIssue))
                } else if field.id == traits.serverEndpointFields?.portFieldId,
                          let portIssue = portIssue(draft.fieldValues[field.id] ?? "") {
                    pending.append(PendingIssue(row: row, message: portIssue))
                }
            case .loadableExtensions:
                let extensions = (try? LoadableExtensionList.decode(draft.fieldValues[field.id])) ?? []
                do {
                    try LoadableExtensionPreflight.validate(extensions)
                } catch let error as LoadableExtensionError {
                    pending.append(PendingIssue(row: row, message: error.failureReason ?? error.localizedDescription))
                } catch {
                    pending.append(PendingIssue(row: row, message: error.localizedDescription))
                }
            case .attachedDatabases:
                do {
                    try AttachedDatabaseList.validate(AttachedDatabaseList.decode(draft.fieldValues[field.id]))
                } catch let error as AttachedDatabaseError {
                    pending.append(PendingIssue(row: row, message: error.failureReason ?? error.localizedDescription))
                } catch {
                    pending.append(PendingIssue(row: row, message: error.localizedDescription))
                }
            @unknown default:
                break
            }
        }
        return pending
    }

    // A pasted https:// node is stored as host:port, and SSL Mode picks the scheme, so Disabled sends it over plain HTTP.
    private static func hostListIssues(_ draft: ConnectionDraft, _ traits: ConnectionTypeTraits) -> [PendingIssue] {
        guard let hostList = traits.fields.endpointHostList else { return [] }
        let row = EditorRow.plugin(fieldID: hostList.id)
        let entries = (draft.fieldValues[hostList.id] ?? "")
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        var pending = entries
            .filter { HostListEndpoint.parse($0, defaultPort: traits.defaultPort) == nil }
            .map { PendingIssue(row: row, message: String(format: String(localized: "“%@” is not a host or host:port"), $0)) }
        if traits.supportsSSL, draft.ssl.mode == .disabled, let secure = entries.first(where: HostListEndpoint.usesHTTPS) {
            pending.append(PendingIssue(
                row: .builtIn(.sslMode),
                message: String(format: String(localized: "%@ needs an SSL Mode other than Disabled"), secure),
                fallbackRow: row
            ))
        }
        return pending
    }

    // MARK: - Transports

    private static func transportIssues(
        _ draft: ConnectionDraft,
        _ traits: ConnectionTypeTraits,
        _ context: EditorContext
    ) -> [PendingIssue] {
        switch draft.transport {
        case .ssh, .remoteFile:
            return sshIssues(draft, context)
        case .cloudflare:
            return cloudflareIssues(draft.cloudflare)
        case .cloudSQLProxy:
            return cloudSQLIssues(draft.cloudSQLProxy)
        case .socksProxy:
            var pending: [PendingIssue] = []
            if draft.socksProxy.host.trimmingCharacters(in: .whitespaces).isEmpty {
                pending.append(PendingIssue(row: .builtIn(.socksHost), message: String(localized: "Enter the proxy host.")))
            }
            if parsePort(draft.socksProxy.port) == nil {
                pending.append(PendingIssue(
                    row: .builtIn(.socksPort),
                    message: portRangeMessage
                ))
            }
            return pending
        case .tunnelCommand:
            // The method row is always shown, so an issue of a row this layout hides still blocks Save.
            let config = draft.tunnelCommand.trimmedConfiguration
            let issues = context.isTeamCopy
                ? TunnelCommandBuilder.teamValidationIssues(for: config)
                : TunnelCommandBuilder.validationIssues(for: config)
            return issues.map { issue in
                PendingIssue(
                    row: .builtIn(tunnelCommandRow(for: issue.field)),
                    message: issue.message,
                    fallbackRow: .builtIn(.tunnelCommandMethod)
                )
            }
        case .remoteDatabaseSession, nil:
            return []
        }
    }

    private static func tunnelCommandRow(for field: TunnelCommandField) -> BuiltInRow {
        switch field {
        case .command: return .tunnelCommand
        case .executablePath: return .tunnelCommandExecutable
        case .kubernetesResource: return .kubernetesResource
        case .kubernetesNamespace: return .kubernetesNamespace
        case .kubernetesContext: return .kubernetesContext
        case .awsTarget: return .awsTarget
        case .awsTagKey: return .awsTagKey
        case .awsTagValue: return .awsTagValue
        case .awsProfile: return .awsProfile
        case .awsRegion: return .awsRegion
        }
    }

    private static func sshIssues(_ draft: ConnectionDraft, _ context: EditorContext) -> [PendingIssue] {
        var pending: [PendingIssue] = []
        let resolution = sshResolution(draft, context)
        switch resolution {
        case .inline:
            if draft.ssh.host.trimmingCharacters(in: .whitespaces).isEmpty {
                pending.append(PendingIssue(
                    row: .builtIn(.sshHost),
                    message: String(localized: "Enter an SSH host."),
                    fallbackRow: .builtIn(.sshConfigHost)
                ))
            }
            if let issue = portIssue(draft.ssh.port) {
                pending.append(PendingIssue(row: .builtIn(.sshPort), message: issue))
            }
            for (index, jumpHost) in draft.ssh.jumpHosts.enumerated() {
                let number = Int64(index + 1)
                let message: String
                if jumpHost.host.isEmpty {
                    message = String(format: String(localized: "Enter the address of jump host %lld."), number)
                } else if !jumpHost.isValid {
                    message = String(format: String(localized: "Choose a key file for jump host %lld."), number)
                } else if let port = jumpHost.port, !portRange.contains(port) {
                    message = portRangeMessage
                } else {
                    continue
                }
                pending.append(PendingIssue(row: .builtIn(.jumpHost(jumpHost.id)), message: message))
            }
        case .unresolvedProfile:
            if !context.sshProfilesLoadFailed {
                pending.append(PendingIssue(
                    row: .builtIn(.sshProfileMissing),
                    message: String(localized: "The SSH profile this connection uses isn't on this Mac."),
                    severity: .warning
                ))
            }
        case .profile, .disabled:
            break
        }
        guard draft.transport == .remoteFile else { return pending }
        if draft.ssh.profileId != nil {
            let host: String
            switch resolution {
            case .profile(let profile): host = profile.host
            case .unresolvedProfile(_, let snapshot): host = snapshot.host
            case .inline, .disabled: host = draft.ssh.host
            }
            if host.trimmingCharacters(in: .whitespaces).isEmpty {
                pending.append(PendingIssue(row: .builtIn(.sshProfile), message: String(localized: "Enter an SSH host.")))
            }
        }
        if draft.ssh.remoteFilePath.trimmingCharacters(in: .whitespaces).isEmpty {
            pending.append(PendingIssue(
                row: .builtIn(.remoteFilePath),
                message: String(localized: "Enter the file's path on the server.")
            ))
        }
        return pending
    }

    private static func cloudflareIssues(_ cloudflare: CloudflareDraft) -> [PendingIssue] {
        var pending: [PendingIssue] = []
        if cloudflare.accessHostname.trimmingCharacters(in: .whitespaces).isEmpty {
            pending.append(PendingIssue(row: .builtIn(.cloudflareHostname), message: String(localized: "Enter the Access hostname.")))
        }
        if !cloudflare.automaticPort, parsePort(cloudflare.localPort) == nil {
            pending.append(PendingIssue(
                row: .builtIn(.cloudflareLocalPort),
                message: portRangeMessage
            ))
        }
        if cloudflare.authMethod == .serviceToken,
           cloudflare.serviceTokenId.trimmingCharacters(in: .whitespaces).isEmpty
            || cloudflare.serviceTokenSecret.trimmingCharacters(in: .whitespaces).isEmpty {
            pending.append(PendingIssue(
                row: .builtIn(.cloudflareTokenId),
                message: String(localized: "Enter the client ID and secret.")
            ))
        }
        return pending
    }

    private static func cloudSQLIssues(_ proxy: CloudSQLProxyDraft) -> [PendingIssue] {
        var pending: [PendingIssue] = []
        if !proxy.configuration.isValid {
            pending.append(PendingIssue(
                row: .builtIn(.cloudSQLInstance),
                message: String(localized: "Enter it as project:region:instance.")
            ))
        }
        if !proxy.automaticPort, parsePort(proxy.localPort) == nil {
            pending.append(PendingIssue(
                row: .builtIn(.cloudSQLLocalPort),
                message: portRangeMessage
            ))
        }
        if proxy.authMode == .serviceAccountKey, !proxy.hasServiceAccountKey {
            pending.append(PendingIssue(
                row: .builtIn(.cloudSQLServiceAccountKey),
                message: String(localized: "Add a service account key.")
            ))
        }
        return pending
    }

    // MARK: - SSL

    private static func sslIssues(_ draft: ConnectionDraft, _ traits: ConnectionTypeTraits) -> [PendingIssue] {
        guard showsSSL(draft, traits) else { return [] }
        var pending: [PendingIssue] = []
        let mode = draft.ssl.mode
        if !offeredSSLModes(draft, traits).contains(mode) {
            let message = traits.ssl.supportedModes.contains(mode)
                ? String(format: String(localized: "%@ doesn't work through a tunnel."), mode.displayLabel)
                : String(format: String(localized: "This driver doesn't support %@."), mode.displayLabel)
            pending.append(PendingIssue(row: .builtIn(.sslMode), message: message))
        }
        guard traits.ssl.supportsPerConnectionCertificatePaths else { return pending }
        if traits.ssl.requiresCACertificate(for: mode), draft.ssl.caCertPath.trimmingCharacters(in: .whitespaces).isEmpty {
            pending.append(PendingIssue(
                row: .builtIn(.sslCACertificate),
                message: String(localized: "Choose a CA certificate.")
            ))
        }
        let hasClientCert = !draft.ssl.clientCertPath.trimmingCharacters(in: .whitespaces).isEmpty
        let hasClientKey = !draft.ssl.clientKeyPath.trimmingCharacters(in: .whitespaces).isEmpty
        if hasClientCert, !hasClientKey {
            pending.append(PendingIssue(
                row: .builtIn(.sslClientKey),
                message: String(localized: "Choose the client key.")
            ))
        }
        return pending
    }

    // MARK: - Options

    private static func secondsRangeMessage(_ range: ClosedRange<Int>) -> String {
        String(format: String(localized: "Enter %1$@ to %2$@ seconds."), range.lowerBound.formatted(), range.upperBound.formatted())
    }

    private static func optionIssues(_ draft: ConnectionDraft, _ traits: ConnectionTypeTraits, layout: EditorLayout) -> [PendingIssue] {
        var pending: [PendingIssue] = []
        let options = draft.options
        if let seconds = options.connectTimeoutSeconds, !DatabaseConnection.connectTimeoutSecondsRange.contains(seconds) {
            pending.append(PendingIssue(
                row: .builtIn(.connectTimeout),
                message: secondsRangeMessage(DatabaseConnection.connectTimeoutSecondsRange)
            ))
        }
        if let seconds = options.queryTimeoutSeconds, !DatabaseConnection.queryTimeoutSecondsRange.contains(seconds) {
            pending.append(PendingIssue(
                row: .builtIn(.queryTimeout),
                message: secondsRangeMessage(DatabaseConnection.queryTimeoutSecondsRange)
            ))
        }
        if let kilobytes = options.binaryInlineLimitKilobytes,
           !DatabaseConnection.binaryInlineLimitKilobytesRange.contains(kilobytes) {
            pending.append(PendingIssue(
                row: .builtIn(.binaryInlineLimit),
                message: String(
                    format: String(localized: "Enter %1$@ to %2$@ KB."),
                    DatabaseConnection.binaryInlineLimitKilobytesRange.lowerBound.formatted(),
                    DatabaseConnection.binaryInlineLimitKilobytesRange.upperBound.formatted()
                )
            ))
        }
        if let seconds = options.scriptTimeoutSeconds, !ConnectionScriptRunner.timeoutSecondsRange.contains(seconds) {
            pending.append(PendingIssue(
                row: .builtIn(.scriptTimeout),
                message: secondsRangeMessage(ConnectionScriptRunner.timeoutSecondsRange)
            ))
        }
        return pending
    }
}
