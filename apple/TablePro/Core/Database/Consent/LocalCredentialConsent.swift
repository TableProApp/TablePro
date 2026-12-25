//
//  LocalCredentialConsent.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig

internal struct LocalCredentialQuestion: Equatable, Sendable {
    let connectionName: String
    let uses: [String]
    let destination: String
    let origin: ConnectionOrigin
    // The destination is a database file this Mac opens, which the prompt names as a file rather than a server.
    var opensFile = false
    // Something beyond files: a credential, an SSH key or agent, a profile.
    var signsIn = true
}

// The question with what an approval of it records: the uses it names, and the SSH chain they were read from.
internal struct PendingLocalCredential: Equatable, Sendable {
    let question: LocalCredentialQuestion
    let uses: Set<SharedRowLocalUse>
    let chain: ResolvedSSHChain?
}

internal enum LocalCredentialConsentError: Error, Equatable, Sendable {
    case declined
    case unanswered
    case needsPerson
}

extension LocalCredentialConsentError: LocalizedError {
    internal var errorDescription: String? {
        switch self {
        case .declined:
            String(localized: "Signing in with credentials from this Mac was not approved.")
        case .unanswered:
            String(localized: "Nobody answered the sign-in prompt in time.")
        case .needsPerson:
            String(localized: "TablePro does not sign in to a new server with credentials from this Mac on its own.")
        }
    }

    internal var recoverySuggestion: String? {
        switch self {
        case .declined:
            nil
        case .unanswered:
            String(localized: "Try again and answer the prompt in TablePro.")
        case .needsPerson:
            String(localized: "Connect again to review the sign-in and approve it.")
        }
    }
}

// A gesture asks through `confirm` before its attempt, and the stored approval lets that connect sign in.
@MainActor
internal final class LocalCredentialConsent {
    internal typealias Ask = @MainActor (LocalCredentialQuestion) async -> ConsentAnswer
    internal typealias SSHDocument = @Sendable () async -> SSHConfigDocument

    internal static let shared = LocalCredentialConsent()

    private let approvals: ConnectionApprovalStore
    private let ask: Ask
    private let sshDocument: SSHDocument
    // The uses each shared row's last check resolved, so a synchronous answer names the same SSH chain.
    private var resolvedUses: [UUID: [SharedRowLocalUse]] = [:]

    internal init(
        approvals: ConnectionApprovalStore = .localCredentials,
        ask: @escaping Ask = LocalCredentialPrompt.ask,
        sshDocument: @escaping SSHDocument = { await SSHConfigCache.shared.current() }
    ) {
        self.approvals = approvals
        self.ask = ask
        self.sshDocument = sshDocument
    }

    // Synchronous, so it names a shared row's SSH chain only as its last check resolved it; before any check, a stored
    // approval of SSH use at this destination stands in, and the connect's own check decides.
    internal func requiresApproval(_ connection: DatabaseConnection) -> Bool {
        guard connection.isSharedRow else { return !isApproved(connection, uses: []) }
        if let uses = resolvedUses[connection.id] {
            return !isApproved(connection, uses: uses)
        }
        let known = connection.sharedRowLocalUses(sshUses: [])
        guard connection.opensSharedSSHTunnel else { return !isApproved(connection, uses: known) }
        return !isApproved(connection, uses: known) || !approvals.hasApproved(connection, itemPrefix: "ssh.")
    }

    // The question a connect still has to ask, for the sheet that asks everything at once.
    internal func pending(_ connection: DatabaseConnection) async -> PendingLocalCredential? {
        let resolved = await sharedRowUses(of: connection)
        guard !isApproved(connection, uses: resolved.uses) else { return nil }
        return PendingLocalCredential(
            question: Self.question(for: connection, uses: resolved.uses),
            uses: Set(resolved.uses),
            chain: resolved.chain
        )
    }

    internal func approve(_ pending: PendingLocalCredential, for connection: DatabaseConnection) {
        approvals.approve(connection, extra: Self.items(Array(pending.uses)))
    }

    internal func confirm(_ connection: DatabaseConnection) async -> Bool {
        do {
            _ = try await approve(connection, trigger: .request)
            return true
        } catch {
            return false
        }
    }

    // A shared row's SSH tunnel dials the chain this returns, the one its approval named, and nothing it reads later.
    @discardableResult
    internal func check(_ connection: DatabaseConnection, trigger: ConnectTrigger) async throws -> ResolvedSSHChain? {
        try await approve(connection, trigger: trigger)
    }

    // Asked again when the uses changed while the question was open, such as a profile edit, so what is approved is
    // what the person read.
    private func approve(_ connection: DatabaseConnection, trigger: ConnectTrigger) async throws -> ResolvedSSHChain? {
        var resolved = await sharedRowUses(of: connection)
        while !isApproved(connection, uses: resolved.uses) {
            guard trigger == .request else { throw LocalCredentialConsentError.needsPerson }
            switch await ask(Self.question(for: connection, uses: resolved.uses)) {
            case .approved:
                let current = await sharedRowUses(of: connection)
                // The chain too: a profile that moved to another server can leave the uses as they were.
                if Set(current.uses) == Set(resolved.uses), current.chain == resolved.chain {
                    approvals.approve(connection, extra: Self.items(resolved.uses))
                }
                resolved = current
            case .declined:
                throw LocalCredentialConsentError.declined
            case .unanswered:
                throw LocalCredentialConsentError.unanswered
            }
        }
        return resolved.chain
    }

    private func sharedRowUses(
        of connection: DatabaseConnection
    ) async -> (uses: [SharedRowLocalUse], chain: ResolvedSSHChain?) {
        guard connection.isSharedRow else { return ([], nil) }
        let config = SSHProfileStorage.shared.refreshingLinkedProfile(connection).resolvedSSHConfig
        var chain: ResolvedSSHChain?
        if connection.opensSharedSSHTunnel {
            let document = await sshDocument()
            chain = await ResolvedSSHChain.resolving(config, document: document)
        }
        let uses = connection.sharedRowLocalUses(
            sshUses: chain.map(DatabaseConnection.sshUses) ?? [],
            sshServer: chain.map(DatabaseConnection.sshServer)
        )
        resolvedUses[connection.id] = uses
        return (uses, chain)
    }

    private func isApproved(_ connection: DatabaseConnection, uses: [SharedRowLocalUse]) -> Bool {
        approvals.isApproved(connection, extra: Self.items(uses))
    }

    private static func items(_ uses: [SharedRowLocalUse]) -> Set<String> {
        Set(uses.map(\.approvalItem))
    }

    internal static func question(for connection: DatabaseConnection, uses: [SharedRowLocalUse] = []) -> LocalCredentialQuestion {
        let fields = PluginMetadataRegistry.shared.snapshot(for: connection.type)?
            .connection.additionalConnectionFields ?? []
        let routed = SSHProfileStorage.shared.refreshingLinkedProfile(connection)
        let credentials = ConnectionFieldCatalog.localCredentialUses(in: connection.additionalFields)
        let file = routed.localDatabaseFiles.first
        // The file the sentence names is not listed again below it.
        let listed = uses.filter { $0 != file.map { .file(path: $0) } }
        return LocalCredentialQuestion(
            connectionName: connection.name,
            uses: credentials.map { describe($0, fields: fields) } + listed.map(describe),
            destination: routed.destinationSummary,
            origin: connection.origin,
            opensFile: file != nil,
            // A socket or an attachment is a file use too, but only a database file here makes the question about one.
            signsIn: file == nil || !credentials.isEmpty || listed.contains { if case .file = $0 { false } else { true } }
        )
    }

    // In the form's words where the plugin declares the field, so the person reads what they would have picked.
    internal static func describe(_ use: LocalCredentialUse, fields: [ConnectionField]) -> String {
        guard let field = fields.first(where: { $0.id == use.fieldId }) else {
            let name = ConnectionSecretOptions.mongoOption(in: use.fieldId) == nil
                ? use.fieldId
                : String(use.fieldId.dropFirst(ConnectionSecretOptions.mongoOptionPrefix.count))
            return labeled(name, use.value)
        }
        switch field.fieldType {
        case .dropdown(let options):
            return labeled(field.label, options.first { $0.value == use.value }?.label ?? use.value)
        case .toggle where use.value == "true":
            return field.label
        default:
            return labeled(field.label, use.value)
        }
    }

    // Each SSH use names the server it signs in to, so a hop the person never typed is in the question.
    internal static func describe(_ use: SharedRowLocalUse) -> String {
        switch use {
        case .agent(let socket, let server):
            labeled(SSHAuthMethod.sshAgent.displayName, socket.isEmpty ? shown(server) : "\(socket), \(shown(server))")
        case .key(let path, let server):
            labeled(SSHAuthMethod.privateKey.displayName, path.isEmpty ? shown(server) : "\(path), \(shown(server))")
        case .profile(let id, let server):
            labeled(
                String(localized: "SSH Profile"),
                "\(SSHProfileStorage.shared.profile(for: id)?.name ?? id.uuidString), \(shown(server))"
            )
        case .file(let path):
            labeled(String(localized: "Database File"), path)
        case .awsProfile(let name, let target, let region):
            labeled(
                String(localized: "AWS Profile"),
                "\(name.isEmpty ? String(localized: "the default credential chain") : name), \(described(target, region: region))"
            )
        case .kubeContext(let name, let resource, let namespace):
            labeled(
                String(localized: "Kubernetes Context"),
                "\(name.isEmpty ? String(localized: "the current context") : name), \(described(resource, namespace: namespace))"
            )
        }
    }

    private static func described(_ target: SharedRowLocalUse.AWSTarget, region: String) -> String {
        let node = switch target {
        case .instance(let id): String(format: String(localized: "instance %@"), id)
        case .tag(let key, let value): String(format: String(localized: "the instance tagged %1$@=%2$@"), key, value)
        }
        return region.isEmpty ? node : String(format: String(localized: "%1$@ in %2$@"), node, region)
    }

    private static func described(_ resource: String, namespace: String) -> String {
        namespace.isEmpty ? resource : String(format: String(localized: "%1$@ in namespace %2$@"), resource, namespace)
    }

    private static func shown(_ server: String) -> String {
        ConnectionDestinationText.shown(server)
    }

    private static func labeled(_ label: String, _ value: String) -> String {
        String(format: String(localized: "%@: %@"), label, value)
    }
}

// What a row from another origin (a team's copy, a linked folder's file) would use of this Mac when it connects, as
// this Mac's SSH client (`LibSSH2TunnelFactory`) and `~/.ssh/config` dial it: the agent, a key file (an empty path is
// the keys ssh finds itself), a linked SSH profile, each SSH use with the server it signs in to, the AWS profile or
// kube context a tunnel preset runs with, and a database file or socket here. Another account picked the server, so
// each use is approved per destination, as a driver's local sign-in is. The core lists the same for its own SSH
// transports (`Core.sharedRowLocalUses`); this list stays the Mac's because its SSH client tries other methods and
// reads `~/.ssh/config` itself.
internal enum SharedRowLocalUse: Hashable, Sendable {
    // As stored: a tag never becomes the instance a connect resolved it to.
    internal enum AWSTarget: Hashable, Sendable {
        case instance(String)
        case tag(key: String, value: String)

        var approvalItem: String {
            switch self {
            case .instance(let id): "instance:" + id
            case .tag(let key, let value): "tag:" + key + "=" + value
            }
        }
    }

    // An empty socket is the one `SSH_AUTH_SOCK` names.
    case agent(socket: String, server: String)
    case key(path: String, server: String)
    // The server the profile's password, passphrase or code signs in to, so a moved HostName asks again.
    case profile(UUID, server: String)
    case file(path: String)
    // An empty name is the CLI's default credential chain, still this Mac's credentials.
    case awsProfile(name: String, target: AWSTarget, region: String)
    // An empty name is kubeconfig's current context, still this Mac's credentials.
    case kubeContext(name: String, resource: String, namespace: String)

    var approvalItem: String {
        switch self {
        case .agent(let socket, let server): "ssh.agent=" + socket + "@" + server
        case .key(let path, let server): "ssh.key=" + path + "@" + server
        case .profile(let id, let server): "ssh.profile=" + id.uuidString + "@" + server
        case .file(let path): "file=" + path
        case .awsProfile(let name, let target, let region): "aws.profile=" + name + "@" + target.approvalItem + "/" + region
        case .kubeContext(let name, let resource, let namespace): "kube.context=" + name + "@" + resource + "/" + namespace
        }
    }
}

extension DatabaseConnection {
    var isSharedRow: Bool {
        origin == .teamLibrary || origin == .linkedFolder
    }

    @MainActor
    var opensSharedSSHTunnel: Bool {
        isSharedRow && SSHProfileStorage.shared.refreshingLinkedProfile(self).resolvedSSHConfig.enabled
    }

    // `sshUses` and `sshServer` are the tunnel's, from `sshUses(_:)` and `sshServer(_:)`; without them the server is
    // the one the row names.
    @MainActor
    func sharedRowLocalUses(sshUses: [SharedRowLocalUse], sshServer: String? = nil) -> [SharedRowLocalUse] {
        guard isSharedRow else { return [] }
        let routed = SSHProfileStorage.shared.refreshingLinkedProfile(self)
        let config = routed.resolvedSSHConfig
        var uses = config.enabled ? sshUses : []
        if config.enabled, case .profile(let id, _) = routed.sshTunnelMode {
            uses.append(.profile(id, server: sshServer ?? Self.server(config.host, config.port ?? 22)))
        }
        uses += tunnelCommandUses
        uses += routed.localFileUses(tunnel: config)
        var seen: Set<SharedRowLocalUse> = []
        return uses.filter { seen.insert($0).inserted }
    }

    private static func server(_ host: String, _ port: Int) -> String {
        "\(host):\(port)"
    }

    // Trimmed as the CLI gets them, so a blank profile or context reads as the default one.
    private var tunnelCommandUses: [SharedRowLocalUse] {
        guard let config = resolvedTunnelCommandConfig else { return [] }
        let trimmed = { (value: String) in value.trimmingCharacters(in: .whitespacesAndNewlines) }
        switch config.method {
        case .awsSSM:
            let target: SharedRowLocalUse.AWSTarget = switch config.awsTargetKind {
            case .instance: .instance(trimmed(config.awsTarget))
            case .tag: .tag(key: trimmed(config.awsTagKey), value: trimmed(config.awsTagValue))
            }
            return [.awsProfile(name: trimmed(config.awsProfile), target: target, region: trimmed(config.awsRegion))]
        case .kubectl:
            return [.kubeContext(
                name: trimmed(config.kubernetesContext),
                resource: trimmed(config.kubernetesResource),
                namespace: trimmed(config.kubernetesNamespace)
            )]
        case .custom:
            return []
        }
    }

    // The SSH server the tunnel ends at, as `~/.ssh/config` resolved it.
    nonisolated static func sshServer(_ resolved: ResolvedSSHChain) -> String {
        guard case .success(let chain) = resolved.resolution else {
            return server(resolved.config.host, resolved.config.port ?? 22)
        }
        return server(chain.primary.host, chain.primary.port)
    }

    // The keys `LibSSH2TunnelFactory.effectiveKeyPaths` offers: the named ones, else ssh's defaults unless the config
    // allows only named identities.
    private static func keyPaths(_ target: ResolvedSSHTarget) -> [String] {
        if !target.identityFiles.isEmpty { return target.identityFiles }
        return target.identitiesOnly ? [] : [""]
    }

    // As `LibSSH2TunnelFactory.buildAuthenticator` and `buildJumpAuthenticator` sign in, to the servers `~/.ssh/config`
    // resolved. A chain that does not resolve fails at the connect, so it is asked about as the row names it.
    nonisolated static func sshUses(_ resolved: ResolvedSSHChain) -> [SharedRowLocalUse] {
        let config = resolved.config
        guard case .success(let chain) = resolved.resolution else { return namedSSHUses(config) }
        let primary = server(chain.primary.host, chain.primary.port)
        var uses: [SharedRowLocalUse] = []
        switch config.authMethod {
        case .privateKey:
            uses += keyPaths(chain.primary).map { .key(path: $0, server: primary) }
        case .sshAgent:
            uses.append(.agent(socket: chain.primary.agentSocketPath, server: primary))
        case .password, .keyboardInteractive, .none:
            break
        }
        for jump in chain.jumps {
            let hop = jump.formHop ?? SSHJumpHost()
            let target = jump.target
            let hopServer = server(target.host, target.port)
            switch hop.authMethod {
            case .privateKey:
                uses += keyPaths(target).map { .key(path: $0, server: hopServer) }
            case .sshAgent where target.agentDisabled:
                let paths = hop.privateKeyPath.isEmpty ? keyPaths(target) : [hop.privateKeyPath]
                uses += paths.map { .key(path: $0, server: hopServer) }
            case .sshAgent:
                uses.append(.agent(socket: target.agentSocketPath, server: hopServer))
                if !hop.privateKeyPath.isEmpty {
                    uses.append(.key(path: hop.privateKeyPath, server: hopServer))
                }
            }
        }
        return uses
    }

    nonisolated private static func namedSSHUses(_ config: SSHConfiguration) -> [SharedRowLocalUse] {
        let primary = server(config.host, config.port ?? 22)
        var uses: [SharedRowLocalUse] = []
        switch config.authMethod {
        case .privateKey: uses.append(.key(path: config.privateKeyPath, server: primary))
        case .sshAgent: uses.append(.agent(socket: config.agentSocketPath, server: primary))
        case .password, .keyboardInteractive, .none: break
        }
        for hop in config.jumpHosts {
            let hopServer = server(hop.host, hop.port ?? 22)
            switch hop.authMethod {
            case .privateKey: uses.append(.key(path: hop.privateKeyPath, server: hopServer))
            case .sshAgent: uses.append(.agent(socket: config.agentSocketPath, server: hopServer))
            }
        }
        return uses
    }

    // A database file or socket this Mac would open. MotherDuck's `md:`, a server URL, memory and a file the SSH server
    // holds are not here; a path from the root or the home folder always is.
    @MainActor
    private func localFileUses(tunnel: SSHConfiguration) -> [SharedRowLocalUse] {
        var paths = localDatabaseFiles
        let attached = (try? AttachedDatabaseList.decode(additionalFields[AttachedDatabaseList.fieldId])) ?? []
        paths += attached.compactMap { Self.localPath($0.path) }
        // A host given as a path is the server's socket, or the folder that holds it; a tunnel never dials one here.
        if !tunnel.enabled, host.hasPrefix("/") {
            paths.append(host)
        }
        if let socket = Self.localPath(localSocketPath) {
            paths.append(socket)
        }
        return paths.map { .file(path: $0) }
    }
}
