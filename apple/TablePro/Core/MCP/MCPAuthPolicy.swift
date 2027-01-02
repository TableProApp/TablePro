import AppKit
import Foundation
import os
import TableProMCP

typealias MCPToolName = String

extension MCPToolName {
    static let requiresAdminScope: Set<String> = ["confirm_destructive_operation"]
    static let writeQueryTools: Set<String> = ["execute_query"]
    static let alwaysWriteTools: Set<String> = [StopServerSessionTool.name]
}

enum AuthDecision: Sendable {
    case allowed
    case requiresUserApproval(reason: String)
    case denied(reason: String)
    case deniedInsufficientScope(required: Set<MCPScope>, reason: String)
}

struct MCPConnectionAuthSnapshot: Sendable {
    let policy: AIConnectionPolicy
    let externalAccess: ExternalAccessLevel
    let name: String
    let databaseType: String
}

typealias MCPConnectionSnapshotResolver = @Sendable (UUID) async -> MCPConnectionAuthSnapshot?
typealias MCPConnectionIdsProvider = @Sendable () async -> Set<UUID>
// The connections of the active project, or nil in All Connections.
typealias MCPActiveProjectScopeProvider = @Sendable () async -> Set<UUID>?

extension MCPPrincipal {
    // The in-app chat works on its own window's connection, whatever project the Welcome window shows.
    var followsActiveProject: Bool {
        tokenId != Self.inAppAssistantTokenId && !metadata.isClaudeAgentCredential
    }
}

public actor MCPAuthPolicy {
    private static let logger = Logger(subsystem: "com.TablePro", category: "MCPAuthPolicy")

    private let connectionResolver: MCPConnectionSnapshotResolver
    private let connectionIdsProvider: MCPConnectionIdsProvider
    private let activeProjectScope: MCPActiveProjectScopeProvider
    private let approvalLedger: MCPApprovalLedger
    private let historyRecorder: QueryHistoryRecording
    private let approvalSetting: MCPConnectionApprovalReading
    private let presenter: any MCPApprovalPresenting
    private let executionGate: any ExecutionGate
    private let approvalDedup = OnceTask<ApprovalKey, Bool>()

    public init() {
        self.init(connectionResolver: MCPAuthPolicy.defaultConnectionResolver)
    }

    init(
        connectionResolver: @escaping MCPConnectionSnapshotResolver,
        connectionIdsProvider: @escaping MCPConnectionIdsProvider = MCPAuthPolicy.defaultConnectionIdsProvider,
        activeProjectScope: @escaping MCPActiveProjectScopeProvider = MCPAuthPolicy.defaultActiveProjectScope,
        approvalLedger: MCPApprovalLedger = MCPApprovalLedger(),
        historyRecorder: QueryHistoryRecording = QueryHistoryManager.shared,
        approvalSetting: MCPConnectionApprovalReading = MCPSettingsApprovalReader(),
        presenter: any MCPApprovalPresenting = MCPApprovalAlertPresenter(),
        executionGate: any ExecutionGate = ExecutionGateProvider.shared
    ) {
        self.connectionResolver = connectionResolver
        self.connectionIdsProvider = connectionIdsProvider
        self.activeProjectScope = activeProjectScope
        self.approvalLedger = approvalLedger
        self.historyRecorder = historyRecorder
        self.approvalSetting = approvalSetting
        self.presenter = presenter
        self.executionGate = executionGate
    }

    private struct ApprovalKey: Hashable, Sendable {
        let principalKey: String
        let connectionId: UUID
    }

    func authorize(
        principal: MCPPrincipal,
        tool: MCPToolName,
        connectionId: UUID?,
        sql: String? = nil,
        readOnly: Bool = false
    ) async throws -> AuthDecision {
        if let denial = Self.adminScopeDenial(principal: principal, tool: tool) {
            return denial
        }

        guard let connectionId else {
            return .allowed
        }

        guard let snapshot = await connectionResolver(connectionId) else {
            return .denied(reason: String(localized: "Connection not found"))
        }

        if snapshot.policy == .never {
            return .denied(reason: String(localized: "AI access is disabled for this connection"))
        }

        if snapshot.externalAccess == .blocked {
            return .denied(reason: String(localized: "External access is disabled for this connection"))
        }

        if !principal.connectionAccess.allows(connectionId) {
            return .denied(reason: String(localized: "Token does not have access to this connection"))
        }

        // A listing scope the user moves, not an access control: it only narrows what the checks above allow.
        if await isOutsideActiveProject(connectionId, for: principal) {
            return .denied(reason: Self.outsideActiveProjectRefusal)
        }

        // Before the approval prompt, so nobody is asked about a statement the request already ruled out.
        if readOnly, Self.intendsToWrite(
            tool: tool, sql: sql, databaseType: snapshot.databaseType, connectionId: connectionId
        ) {
            return .denied(reason: MCPStatementGate.readOnlyRefusal)
        }

        if let denial = Self.writeScopeDenial(
            principal: principal,
            tool: tool,
            sql: sql,
            databaseType: snapshot.databaseType,
            connectionId: connectionId
        ) {
            return denial
        }

        if let writeReason = denialForWriteIntent(
            tool: tool,
            sql: sql,
            externalAccess: snapshot.externalAccess,
            databaseType: snapshot.databaseType,
            connectionId: connectionId
        ) {
            return .denied(reason: writeReason)
        }

        guard snapshot.policy != .alwaysAllow else { return .allowed }

        let approval = await approvalSetting.connectionApproval()
        guard approval.asksBeforeReachingAConnection else { return .allowed }

        if approval.remembersAnswer {
            let alreadyApproved = await approvalLedger.isApproved(
                principal: principal,
                connectionId: connectionId
            )
            guard !alreadyApproved else { return .allowed }
        }

        return .requiresUserApproval(
            reason: String(
                format: String(localized: "An MCP client wants to access “%@” (%@). Allow?"),
                snapshot.name,
                snapshot.databaseType
            )
        )
    }

    // May this principal see the connection at all; a call that names one is asked about it on top of this.
    func readableConnectionIds(principal: MCPPrincipal) async -> Set<UUID> {
        let candidates = await connectionIdsProvider()
        return await readableConnectionIds(principal: principal, from: candidates)
    }

    func readableConnectionIds(principal: MCPPrincipal, from candidates: Set<UUID>) async -> Set<UUID> {
        var readable: Set<UUID> = []
        let inProject = principal.followsActiveProject ? await activeProjectScope() : nil
        for candidate in candidates {
            if let inProject, !inProject.contains(candidate) { continue }
            guard let snapshot = await connectionResolver(candidate) else { continue }
            guard snapshot.policy != .never else { continue }
            guard snapshot.externalAccess != .blocked else { continue }
            guard principal.connectionAccess.allows(candidate) else { continue }
            readable.insert(candidate)
        }
        return readable
    }

    // For a caller that cannot wait on a prompt: anything short of an outright allow is a no.
    func isAllowedWithoutPrompt(principal: MCPPrincipal, connectionId: UUID) async -> Bool {
        guard let decision = try? await authorize(principal: principal, tool: "", connectionId: connectionId),
              case .allowed = decision
        else { return false }
        return true
    }

    // A read spanning connections cannot ask about each one, so it keeps only those already allowed.
    func connectionIdsReadableWithoutPrompt(principal: MCPPrincipal) async -> Set<UUID> {
        var allowed: Set<UUID> = []
        for candidate in await readableConnectionIds(principal: principal) {
            guard await isAllowedWithoutPrompt(principal: principal, connectionId: candidate) else { continue }
            allowed.insert(candidate)
        }
        return allowed
    }

    func resolveAndAuthorize(
        principal: MCPPrincipal,
        tool: MCPToolName,
        connectionId: UUID?,
        sql: String? = nil,
        readOnly: Bool = false
    ) async throws {
        let decision = try await authorize(
            principal: principal,
            tool: tool,
            connectionId: connectionId,
            sql: sql,
            readOnly: readOnly
        )

        switch decision {
        case .allowed:
            return

        case .denied(let reason):
            throw DatabaseAccessError.forbidden(reason)

        case .deniedInsufficientScope(let required, let reason):
            throw MCPProtocolError.insufficientScope(required: required, reason: reason)

        case .requiresUserApproval(let reason):
            guard let connectionId else {
                throw DatabaseAccessError.forbidden(reason)
            }
            try await requireApproval(principal: principal, connectionId: connectionId)
        }
    }

    /// A refusal stands for a cool-off period. Without one a model that retries a refused call, or
    /// that had several calls planned against the same connection, raises a fresh focus-stealing
    /// alert for each attempt with nothing remembering that the user just said no.
    private func requireApproval(principal: MCPPrincipal, connectionId: UUID) async throws {
        if await approvalLedger.denialExpiry(principal: principal, connectionId: connectionId) != nil {
            throw DatabaseAccessError.forbidden(
                String(localized: "User denied MCP access to this connection")
            )
        }

        guard let snapshot = await connectionResolver(connectionId) else {
            throw DatabaseAccessError.forbidden(String(localized: "Connection not found"))
        }

        let approved = await collectApproval(
            principal: principal,
            connectionId: connectionId,
            snapshot: snapshot
        )

        await approvalLedger.record(
            principal: principal,
            connectionId: connectionId,
            approved: approved,
            remember: await approvalSetting.connectionApproval().remembersAnswer
        )
        guard approved else {
            throw DatabaseAccessError.forbidden(
                String(localized: "User denied MCP access to this connection")
            )
        }
    }

    /// Whether a client may reach a connection at all is the one question the client may not answer
    /// about itself, so this never routes through elicitation. A client declares `elicitation` in
    /// its own `_meta` on every request, so a caller that wanted the gate open would simply claim
    /// the capability and post its own acceptance, and under the remembering level that self-answer
    /// would become a durable grant. Statement consent can be elicited because Safe Mode still
    /// strips `confirmationPreCleared` from anything but an admin-scoped token; there is no second
    /// gate behind this one.
    private func collectApproval(
        principal: MCPPrincipal,
        connectionId: UUID,
        snapshot: MCPConnectionAuthSnapshot
    ) async -> Bool {
        let approval = await approvalSetting.connectionApproval()

        return await runApprovalDedup(
            principal: principal,
            connectionId: connectionId,
            request: MCPApprovalRequest(
                connectionName: snapshot.name,
                databaseType: snapshot.databaseType,
                clientLabel: principal.auditLabel,
                memory: approval.remembersAnswer ? .untilRevoked : .thisRequestOnly
            )
        )
    }

    func recordApproval(principal: MCPPrincipal, connectionId: UUID) async {
        await approvalLedger.record(principal: principal, connectionId: connectionId, approved: true)
    }

    // The bridge's approvals belong to the bridge, not to one of its rotating credentials.
    func clearApprovals(tokenId: UUID, wasBridgeCredential: Bool = false) async {
        guard !wasBridgeCredential else { return }
        await clearApprovals(subject: .token(tokenId))
    }

    func clearApprovals(subject: MCPGrantSubject) async {
        await approvalLedger.clear(subject: subject)
    }

    func forgetEveryGrant() async {
        await approvalLedger.forgetEveryGrant()
    }

    func revokeGrant(subject: String, connectionId: UUID) async {
        await approvalLedger.revoke(subject: subject, connectionId: connectionId)
    }

    func grants() async -> [MCPConnectionGrant] {
        await approvalLedger.grants()
    }

    // The MCP surface never pre-clears Safe Mode on the client's word alone: only an admin-scoped token may
    // substitute its own elicited answer for the dialog, which is what separates Full Access from Read & Write.
    func checkSafeModeDialog(principal: MCPPrincipal, operation: PendingOperation) async throws -> ApprovedOperation {
        var pending = operation
        pending.capabilities = Self.effectiveCapabilities(operation.capabilities, for: principal)
        pending.caller = .mcpClient(label: principal.auditLabel)
        return try await approve(pending)
    }

    // The in-app assistant, which AI Policy governs and which names itself as the caller.
    func checkSafeModeDialog(operation: PendingOperation) async throws -> ApprovedOperation {
        try await approve(operation)
    }

    private func approve(_ pending: PendingOperation) async throws -> ApprovedOperation {
        do {
            return try await ExternalStatementGate.approve(pending, gate: executionGate)
        } catch ExternalStatementGateError.denied(let reason) {
            throw DatabaseAccessError.forbidden(reason)
        }
    }

    /// `confirmationPreCleared` says a human already confirmed, and over MCP nobody did: the client
    /// answered its own prompt. Only an admin-scoped token may substitute that for TablePro's
    /// dialog, which is what separates Full Access from Read & Write in enforcement rather than only
    /// in the settings UI. Reaching the gate without a principal skips this, so
    /// `MCPStatementGateGuardTests` checks that the MCP path never does.
    static func effectiveCapabilities(
        _ capabilities: CallerCapabilities,
        for principal: MCPPrincipal
    ) -> CallerCapabilities {
        guard !principal.has(.admin) else { return capabilities }
        var effective = capabilities
        effective.remove(.confirmationPreCleared)
        effective.remove(.preCleared)
        return effective
    }

    /// The same words the client's own elicitation prompt uses, so a user who sees both reads one
    /// vocabulary. The connection is named by the dialog's own subtitle rather than twice here.
    static func operationDescription(for operationLabel: String?) -> String {
        guard let operationLabel, !operationLabel.isEmpty else {
            return String(localized: "MCP query execution")
        }
        return String(format: String(localized: "Allow %@?"), operationLabel)
    }

    // The MCP setting governs only MCP queries; command line queries are always recorded, as AppleScript ones are.
    func logQuery(
        sql: String,
        connectionId: UUID,
        databaseName: String,
        executionTime: TimeInterval,
        rowCount: Int,
        wasSuccessful: Bool,
        errorMessage: String?,
        source: QueryHistorySource = .mcp
    ) async {
        if source == .mcp {
            let shouldLog = await MainActor.run {
                AppSettingsManager.shared.mcp.logQueriesInHistory
            }
            guard shouldLog else { return }
        }

        let databaseType = await connectionResolver(connectionId)?.databaseType ?? ""

        await historyRecorder.record(
            QueryHistoryRecordRequest(
                query: sql,
                connectionId: connectionId,
                databaseName: databaseName,
                databaseType: DatabaseType(rawValue: databaseType),
                source: source,
                executionTime: executionTime,
                rowCount: rowCount,
                wasSuccessful: wasSuccessful,
                errorMessage: errorMessage
            )
        )
    }

    private static func adminScopeDenial(principal: MCPPrincipal, tool: MCPToolName) -> AuthDecision? {
        guard MCPToolName.requiresAdminScope.contains(tool) else { return nil }
        guard !principal.has(.admin) else { return nil }
        return .deniedInsufficientScope(
            required: [.admin],
            reason: "Tool '\(tool)' requires an issued token carrying the admin scope"
        )
    }

    private static func writeScopeDenial(
        principal: MCPPrincipal,
        tool: MCPToolName,
        sql: String?,
        databaseType: String,
        connectionId: UUID
    ) -> AuthDecision? {
        guard MCPToolName.writeQueryTools.contains(tool), let sql, !sql.isEmpty else { return nil }
        guard writes(sql, databaseType: databaseType, connectionId: connectionId) else {
            return nil
        }
        guard !principal.has(.toolsWrite) else { return nil }
        return .deniedInsufficientScope(
            required: [.toolsWrite],
            reason: "Writing requires an issued token carrying the tools:write scope"
        )
    }

    private func runApprovalDedup(
        principal: MCPPrincipal,
        connectionId: UUID,
        request: MCPApprovalRequest
    ) async -> Bool {
        let key = ApprovalKey(principalKey: principal.ledgerKey, connectionId: connectionId)
        let presenter = presenter
        let approved = try? await approvalDedup.execute(key: key) {
            await presenter.requestApproval(request)
        }
        return approved ?? false
    }

    private func denialForWriteIntent(
        tool: MCPToolName,
        sql: String?,
        externalAccess: ExternalAccessLevel,
        databaseType: String,
        connectionId: UUID
    ) -> String? {
        guard externalAccess != .readWrite,
              Self.intendsToWrite(tool: tool, sql: sql, databaseType: databaseType, connectionId: connectionId)
        else { return nil }
        return String(localized: "Connection is read only for external clients")
    }

    private static func intendsToWrite(
        tool: MCPToolName,
        sql: String?,
        databaseType: String,
        connectionId: UUID
    ) -> Bool {
        if MCPToolName.requiresAdminScope.contains(tool) || MCPToolName.alwaysWriteTools.contains(tool) {
            return true
        }
        guard MCPToolName.writeQueryTools.contains(tool), let sql else { return false }
        return writes(sql, databaseType: databaseType, connectionId: connectionId)
    }

    private static func writes(_ sql: String, databaseType: String, connectionId: UUID) -> Bool {
        let type = DatabaseType(rawValue: databaseType)
        return QueryClassifier.isWriteQuery(
            sql, databaseType: type, readings: SQLLexicalResolver.readings(for: type, connectionId: connectionId)
        )
    }

    static var outsideActiveProjectRefusal: String {
        String(localized: "This connection is in another project. Switch to that project or to All Connections in TablePro to reach it.")
    }

    private func isOutsideActiveProject(_ connectionId: UUID, for principal: MCPPrincipal) async -> Bool {
        guard principal.followsActiveProject, let inProject = await activeProjectScope() else { return false }
        return !inProject.contains(connectionId)
    }

    static let defaultActiveProjectScope: MCPActiveProjectScopeProvider = {
        await MainActor.run { ConnectionScope.shared.allowedConnectionIds }
    }

    static let defaultConnectionIdsProvider: MCPConnectionIdsProvider = {
        await MainActor.run {
            Set(ConnectionStorage.shared.loadConnections().map(\.id))
        }
    }

    private static let defaultConnectionResolver: MCPConnectionSnapshotResolver = { connectionId in
        await MainActor.run {
            MCPAuthPolicy.snapshot(
                for: connectionId,
                saved: ConnectionStorage.shared.loadConnections(),
                defaultPolicy: AppSettingsManager.shared.ai.defaultConnectionPolicy
            )
        }
    }

    /// Read from the saved record, never from a live session: a session keeps the AI policy and
    /// External Clients level it connected with, so setting an open connection to Never or Blocked
    /// would not reach it until a reconnect. A connection with no saved record is refused.
    static func snapshot(
        for connectionId: UUID,
        saved: [DatabaseConnection],
        defaultPolicy: AIConnectionPolicy
    ) -> MCPConnectionAuthSnapshot? {
        guard let connection = saved.first(where: { $0.id == connectionId }) else { return nil }
        return MCPConnectionAuthSnapshot(
            policy: connection.aiPolicy ?? defaultPolicy,
            externalAccess: connection.externalAccess,
            name: connection.name,
            databaseType: connection.type.rawValue
        )
    }
}
