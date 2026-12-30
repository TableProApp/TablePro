//
//  ConnectionEditorStore.swift
//  TablePro
//

import AppKit
import Combine
import os
import SwiftUI
import TableProPluginKit
import TableProSSHConfig

// The only state container of the connection editor. Views read and write the draft through it, never through each other.
@MainActor
final class ConnectionEditorStore: ObservableObject {
    nonisolated static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionEditorStore")

    enum Request {
        case edit(connectionId: UUID)
        case new(type: DatabaseType?, parsedURL: ParsedConnectionURL?)
        // Nil when the copy was not staged, which reads as a record that is gone.
        case editTeamCopy(TeamCopyTarget?)
    }

    enum BinaryDetection: Equatable {
        case notChecked
        case checking
        case found(String)
        case notFound
    }

    // The profile the editor's sheet shows in place of the form. A profile being saved from the form is made once per
    // page: the page saves, retries and leases Test Source's user under its id.
    enum ProfilePage: Equatable {
        case newSSH
        case editSSH(SSHProfile)
        case saveSSH(SSHProfile)
        case newCredential
        case editCredential(CredentialProfile)
        case saveCredential(CredentialProfile)

        var isSSH: Bool {
            switch self {
            case .newSSH, .editSSH, .saveSSH: return true
            case .newCredential, .editCredential, .saveCredential: return false
            }
        }

        var title: String {
            switch self {
            case .newSSH, .saveSSH: return String(localized: "New SSH Profile")
            case .editSSH: return String(localized: "Edit SSH Profile")
            case .newCredential, .saveCredential: return String(localized: "New Credential Profile")
            case .editCredential: return String(localized: "Edit Credential Profile")
            }
        }
    }

    // The id a new connection is saved under, fixed for the window so a retried Save never mints another.
    let connectionId: UUID
    let isNew: Bool
    let services: AppServices
    let recentConnections: RecentConnectionsStore
    let listPreferences: ConnectionListPreferences
    let cloudSQLProxyDownload: CloudSQLProxyDownload
    let tools: any ToolEnvironmentProviding
    let managedPolicy: any ManagedPolicyReading
    let scope: ConnectionScope
    let approvalStores: [ConnectionApprovalStore]
    let teamLibrary: TeamLibrary
    // Set for a Team Library connection, whose Save publishes to its team.
    let teamCopy: TeamCopyTarget?

    // Written only through update(_:), the edit methods and the binding helpers, which keep everything below in step.
    @Published var draft: ConnectionDraft
    @Published var traits: ConnectionTypeTraits
    @Published var context: EditorContext
    @Published var layout: EditorLayout
    @Published var issues: [FieldIssue] = []
    @Published var hasUnsavedChanges = false
    @Published var selectedFacet: ConnectionFacet = .general
    @Published var focusRequest: FocusRequest?
    // The hop whose fields show. Kept here, so a focus request brings up its fields before the pane scrolls to them.
    @Published var selectedJumpHosts: Set<UUID> = []
    @Published private(set) var revealedRows: Set<EditorRow> = []
    @Published private(set) var revealsAllIssues = false

    @Published var isRecordMissing = false
    @Published var isLibraryUnreadable = false

    @Published var testState: ConnectionTestState = .idle
    // An install or a browser sign-in a failed Test offered, run in place under the footer.
    let recoveryActivity = ConnectionPaneActivity()
    var pendingSignIn: PendingSignIn?
    @Published var pluginDiagnostic: PluginDiagnosticItem?

    @Published var isChoosingType = false
    @Published var pendingRetype: RetypeProposal?
    @Published var profilePage: ProfilePage?
    @Published var saveError: ConnectionEditorSaveError?
    // A quit waits on it, so a Save it asked for finishes before the app goes.
    @Published var teamPublish: Task<TeamLibraryPublishOutcome, Never>?
    @Published var deleteError: ConnectionEditorDeleteError?
    @Published var exportRequest: ConnectionExportRequest?
    @Published var duplicateFailed = false

    @Published var cloudflaredDetection: BinaryDetection = .notChecked
    @Published var cloudSQLProxyDetection: BinaryDetection = .notChecked
    @Published var cloudSQLProxyDownloadPhase: CloudSQLProxyDownload.Phase = .idle
    @Published var cloudflareSignInError: String?
    @Published var isCloudflareSignInRunning = false
    @Published var pgpassStatus: PgpassStatus = .notChecked
    @Published var pastedURLNotice: PastedURLNotice?

    // Fixed at load: the merge's base. A connectionUpdated event never moves it; only the sign-in a deleted credential
    // profile hands over reaches loadedRecord, as it reaches the draft.
    var baseline: ConnectionDraft
    var baselineEdits: ConnectionFormEdits?
    var loadedRecord: DatabaseConnection?
    var originalTraits: ConnectionTypeTraits?
    var dirtyBaseline: ConnectionEditorEngine.TestFingerprint?

    // Keys a load could not read are never deleted; values it read are not written back unchanged.
    var unreadableSecretKeys: Set<String> = []
    var loadedSecrets: [String: String] = [:]
    // The secrets a connect checks against where it dials, as a read put them in the draft, with where the library
    // pointed the connection then.
    var secretReadings: [SecretWritePlan.Item: SecretReading] = [:]
    var setAsidePassword: SetAsidePassword?

    var testRun: TestRun?
    var lastTestedFingerprint: ConnectionEditorEngine.TestFingerprint?
    var pendingTestReceipts: [UUID: TestSecretReceipt] = [:]
    // Applied once the person confirms the retype it needs, over the form as it stands then.
    var pendingPastedURL: ParsedConnectionURL?
    var pastedURLSnapshot: EditState?
    var isApplyingPaste = false
    var pgpassLookup: PgpassLookup?
    var cloudflareLogin: CloudflareAccessLogin?
    var wasDownloadingCloudSQLProxy = false
    var isClosing = false
    var hasPlacedInitialFocus = false
    var cancellables: Set<AnyCancellable> = []

    weak var window: NSWindow?
    weak var undoManager: UndoManager?
    // How the editor ended, for whatever hosts it to close it.
    var finishAction: ((ConnectionEditorOutcome) -> Void)?
    var connectAction: (DatabaseConnection) -> Void = { ConnectionEditorStore.connectToDatabase($0) }
    var openEditorAction: (UUID) -> Void = { WindowOpener.shared.openConnectionForm(editing: $0) }
    // Set by the sheet that hosts the editor, which closes for New Group and returns with the group chosen.
    var newGroupAction: (() -> Void)?
    // Set by the same sheet, which closes for Rename Tag and returns with the tag renamed.
    var renameTagAction: ((ConnectionTag) -> Void)?
    var presentTeamPublishOutcome: (TeamLibraryPublishOutcome) async -> Void = { outcome in
        await TeamLibraryPublishing.present(outcome) {
            WelcomeRouter.shared.route(.resolveTeamLibraryConflicts)
        }
    }

    var storage: ConnectionStorage { services.connectionStorage }

    init(
        request: Request,
        services: AppServices = .live,
        recentConnections: RecentConnectionsStore = .shared,
        listPreferences: ConnectionListPreferences = .shared,
        cloudSQLProxyDownload: CloudSQLProxyDownload = .shared,
        tools: any ToolEnvironmentProviding = ShellEnvironmentService.shared,
        managedPolicy: any ManagedPolicyReading = ManagedPolicyReader.shared,
        approvalStores: [ConnectionApprovalStore] = ConnectionApprovalStore.all,
        scope: ConnectionScope = .shared,
        teamLibrary: TeamLibrary = .shared
    ) {
        self.services = services
        self.scope = scope
        self.teamLibrary = teamLibrary
        self.recentConnections = recentConnections
        self.listPreferences = listPreferences
        self.cloudSQLProxyDownload = cloudSQLProxyDownload
        self.tools = tools
        self.managedPolicy = managedPolicy
        self.approvalStores = approvalStores

        let initialType: DatabaseType
        switch request {
        case .edit(let id):
            connectionId = id
            isNew = false
            teamCopy = nil
            initialType = services.connectionStorage.loadConnection(id: id)?.type ?? .mysql
        case .new(let type, let parsedURL):
            connectionId = UUID()
            isNew = true
            teamCopy = nil
            initialType = parsedURL?.type ?? type ?? .mysql
        case .editTeamCopy(let target):
            connectionId = target?.original.connection.id ?? UUID()
            isNew = false
            teamCopy = target
            initialType = target?.original.connection.type ?? .mysql
        }
        let traits = ConnectionTypeTraits.live(for: initialType, pluginManager: services.pluginManager)
        let draft = ConnectionDraft.new(type: initialType, traits: traits)
        self.traits = traits
        self.draft = draft
        self.baseline = draft
        self.context = EditorContext()
        self.layout = EditorLayout(facets: [])
        revealsAllIssues = !isNew

        load(request)
        subscribe()
    }

    // MARK: - Writes

    // Every edit goes through here, so layout, issues, dirty state and the test result follow in one place.
    func update(_ mutate: (inout ConnectionDraft) -> Void) {
        var next = draft
        mutate(&next)
        commit(next)
    }

    func commit(_ next: ConnectionDraft) {
        let normalized = ConnectionEditorEngine.normalized(next, traits, context)
        if !normalized.isSameDraft(as: draft) {
            forgetSecretReadings(changedFrom: draft, to: normalized)
            draft = normalized
            if pastedURLSnapshot != nil, !isApplyingPaste {
                dismissPastedURLNotice()
            }
        }
        refreshDerivedState()
    }

    // Each assignment is published only when it changed: every publish re-renders each view that observes the store.
    func refreshDerivedState() {
        let nextLayout = ConnectionEditorEngine.layout(draft, traits, context)
        if nextLayout != layout {
            layout = nextLayout
        }
        let nextIssues = ConnectionEditorEngine.issues(draft, traits, context, layout: nextLayout)
        if nextIssues != issues {
            issues = nextIssues
        }
        if let dirtyBaseline {
            let dirty = dirtyFingerprint() != dirtyBaseline
            if dirty != hasUnsavedChanges {
                hasUnsavedChanges = dirty
            }
        }
        if !layout.facetIDs.contains(selectedFacet) {
            selectedFacet = .general
        }
        invalidateStaleTestResult()
        startBinaryDetectionIfNeeded()
        refreshPgpassStatus()
    }

    // A field the store cleared counts as it loaded while it stays empty.
    func dirtyFingerprint() -> ConnectionEditorEngine.TestFingerprint {
        var compared = draft
        for item in context.clearedSecrets where ConnectionEditorEngine.secretValue(item, in: draft).isEmpty {
            let loaded = ConnectionEditorEngine.secretValue(item, in: baseline)
            ConnectionEditorEngine.setSecretValue(item, to: loaded, in: &compared)
        }
        let edits = ConnectionEditorEngine.edits(draft, traits, originalTraits: originalTraits, context)
        let secrets = ConnectionEditorEngine.testFingerprint(compared, traits, originalTraits: originalTraits, context).secrets
        return ConnectionEditorEngine.TestFingerprint(edits: edits, secrets: secrets)
    }

    // MARK: - Issues

    func issues(for facet: ConnectionFacet) -> [FieldIssue] {
        issues.filter { $0.facet == facet }
    }

    func issues(for row: EditorRow) -> [FieldIssue] {
        issues.filter { $0.row == row }
    }

    func issue(for row: EditorRow) -> FieldIssue? {
        issues.first { $0.row == row }
    }

    var firstBlockingIssue: FieldIssue? {
        issues.first(where: \.blocksSave)
    }

    // One rule for the row, the sidebar mark and the commit bar: a pristine new form is never painted red.
    func isRevealed(_ issue: FieldIssue) -> Bool {
        revealsAllIssues || revealedRows.contains(issue.row)
    }

    func revealedIssue(for row: EditorRow) -> FieldIssue? {
        guard let issue = issue(for: row), isRevealed(issue) else { return nil }
        return issue
    }

    func facetHasRevealedErrors(_ facet: ConnectionFacet) -> Bool {
        issues.contains { $0.facet == facet && $0.blocksSave && isRevealed($0) }
    }

    // What a pane's tab marks: the errors shown in its rows.
    func revealedErrors(in pane: ConnectionEditorPane) -> [FieldIssue] {
        issues.filter { $0.facet.pane == pane && $0.blocksSave && isRevealed($0) }
    }

    func noteEdited(_ row: EditorRow) {
        guard !revealsAllIssues, !revealedRows.contains(row) else { return }
        revealedRows.insert(row)
    }

    func revealAllIssues() {
        guard !revealsAllIssues else { return }
        revealsAllIssues = true
    }

    // Asking why Save is off is asking to see the issue.
    func reveal(_ issue: FieldIssue) {
        noteEdited(issue.row)
        focus(on: issue)
    }

    // A control's changes count as edits of its row; a write from code, or a field handing back what it showed, does not.
    func tracking<Value: Equatable>(_ binding: Binding<Value>, row: EditorRow) -> Binding<Value> {
        Binding(
            get: { binding.wrappedValue },
            set: { newValue, transaction in
                if newValue != binding.wrappedValue {
                    self.noteEdited(row)
                }
                binding.transaction(transaction).wrappedValue = newValue
            }
        )
    }

    var isPublishingTeamCopy: Bool { teamPublish != nil }

    var canSave: Bool { !isRecordMissing && !isPublishingTeamCopy && firstBlockingIssue == nil }

    // Save and Connect stay on while a field blocks them: pressing one goes to the field.
    var canCommit: Bool { !isRecordMissing && !isPublishingTeamCopy }

    var canTest: Bool { !isTesting && !isRecordMissing && !issues.contains(where: \.blocksTest) }

    func focus(on issue: FieldIssue) {
        focus(facet: issue.facet, row: issue.row)
    }

    func focus(facet: ConnectionFacet, row: EditorRow) {
        selectedFacet = facet
        if case .builtIn(.jumpHost(let id)) = row {
            selectedJumpHosts = [id]
        }
        focusRequest = FocusRequest(facet: facet, row: row, token: UUID())
    }

    var selectedPane: ConnectionEditorPane { selectedFacet.pane }

    // The shown tab keeps its facet; another opens at its first.
    func select(_ pane: ConnectionEditorPane) {
        guard selectedFacet.pane != pane, let first = layout.facets(in: pane).first else { return }
        selectedFacet = first.facet
    }

    // Opens the facet's pane at the facet, leaving the keyboard where it is.
    func show(_ facet: ConnectionFacet) {
        guard let row = layout.facet(facet)?.sections.first?.rows.first else { return }
        selectedFacet = facet
        focusRequest = FocusRequest(facet: facet, row: row, token: UUID(), movesFocus: false)
    }

    func focusFirstIssue() {
        guard let issue = firstBlockingIssue ?? issues.first else { return }
        focus(on: issue)
    }

    // Spent once a row takes it, so a row that appears later never pulls the cursor back.
    func didApplyFocus(_ request: FocusRequest) {
        if focusRequest == request {
            focusRequest = nil
        }
    }

    // Once per window: a new connection starts where its address goes, a saved one at its name.
    func placeInitialFocusIfNeeded() {
        guard !hasPlacedInitialFocus else { return }
        hasPlacedInitialFocus = true
        guard focusRequest == nil, selectedFacet == .general else { return }
        let target = isNew
            ? [EditorRow.builtIn(.host), .builtIn(.databaseFile)].first { layout.isEnabled($0) } ?? .builtIn(.name)
            : .builtIn(.name)
        focus(facet: .general, row: target)
    }

    // MARK: - Window

    var windowTitle: String {
        let name = draft.name.trimmingCharacters(in: .whitespaces)
        if !name.isEmpty { return draft.name }
        if !isNew, !baseline.name.isEmpty { return baseline.name }
        return String(localized: "New Connection")
    }

    // A team's copy names who last changed it, so the person sees whose version they edit.
    var windowSubtitle: String {
        teamCopyLastChange ?? traits.displayName
    }

    var teamCopyLastChange: String? {
        guard let original = teamCopy?.original else { return nil }
        return WelcomeRowPresentation.lastChangeLine(by: original.lastWriter, at: original.lastChangedAt)
    }

    // "PostgreSQL on db.example.com", from the record the form would save, so a file, socket or host list reads as
    // the connection list shows it. The engine alone while nothing names where it goes.
    var headerSubtitle: String {
        let edits = ConnectionEditorEngine.edits(draft, traits, originalTraits: originalTraits, context)
        let record = loadedRecord.map { edits.applied(to: $0, since: baselineEdits) }
            ?? edits.applied(to: DatabaseConnection(id: connectionId, name: ""))
        let endpoint = record.endpointDescription.trimmingCharacters(in: .whitespaces)
        guard !endpoint.isEmpty, endpoint != record.type.rawValue else { return traits.displayName }
        return String(format: String(localized: "%1$@ on %2$@"), traits.displayName, endpoint)
    }

    var namePrompt: String {
        ConnectionEditorEngine.fallbackName(draft, traits, context)
    }

    var effectiveName: String {
        ConnectionEditorEngine.effectiveName(draft, traits, context)
    }

    func cancel() {
        finishAction?(.cancelled)
    }

    // Closing the window reaps a running test's staged secrets, which only its own completion deletes otherwise.
    func teardown() {
        isClosing = true
        cancelTest()
        for receipt in Array(pendingTestReceipts.values) {
            cleanupTestSecrets(receipt)
        }
        cloudflareLogin = nil
        cancellables.removeAll()
    }
}

enum ConnectionEditorOutcome: Equatable {
    case saved(connecting: Bool)
    case deleted
    case cancelled
}

struct ConnectionExportRequest: Identifiable {
    let id = UUID()
    let connections: [DatabaseConnection]
}
