import Combine
import Foundation
import os
import TableProPluginKit
import TableProUtilities

@MainActor
final class UsersRolesViewModel: ObservableObject {
    enum DetailSegment: String, CaseIterable, Identifiable {
        case privileges
        case attributes

        var id: String { rawValue }

        var title: String {
            switch self {
            case .privileges: String(localized: "Privileges")
            case .attributes: String(localized: "Attributes")
            }
        }
    }

    enum ScopeMode: String, CaseIterable, Identifiable {
        case all
        case granted

        var id: String { rawValue }

        var title: String {
            switch self {
            case .all: String(localized: "All Objects")
            case .granted: String(localized: "Granted")
            }
        }
    }

    enum ListState: Equatable {
        case loading
        case failed(String)
        case noMatches
        case empty
        case loaded
    }

    enum ActiveSheet: Identifiable {
        case create
        case createRole
        case changePassword(PluginPrincipalRef)
        case drop(PrincipalDropPrompt)
        case roleMembership(PluginPrincipalRef)
        case copyPrivileges(PluginPrincipalRef)
        case review
        case issuedSecrets([IssuedPrincipalSecret], failure: String?)

        var id: String {
            switch self {
            case .create: "create"
            case .createRole: "createRole"
            case let .changePassword(ref): "password:\(ref.displayName)"
            case let .drop(prompt): "drop:\(prompt.id)"
            case let .roleMembership(ref): "membership:\(ref.displayName)"
            case let .copyPrivileges(ref): "copy:\(ref.displayName)"
            case .review: "review"
            case .issuedSecrets: "issuedSecrets"
            }
        }
    }

    struct Capabilities {
        var hostScoping = false
        var roleMembership = false
        var ownedObjectReassignment = false
        var scopeSearch = false
        var restrictsBrowsing = false
        var connectionLimit = true
        var password = true
        // False for a plugin too old to hand over the secret the server makes in place of a password.
        var issuedSecretIsShown = true
        var roleLogin = true
    }

    nonisolated static let logger = Logger(subsystem: "com.TablePro", category: "UsersRolesViewModel")
    static let scopeSearchLimit = 200
    // Another admin working the same accounts can keep the list moving; past this the review says so instead.
    static let reviewRebaseLimit = 3

    let connectionId: UUID
    let databaseType: DatabaseType

    let changeManager = PrincipalChangeManager()
    let privilegeTree = PrivilegeTreeModel()

    @Published private(set) var capabilities = Capabilities()
    @Published private(set) var databases: [String] = []
    @Published private(set) var connectedPrincipal: PluginPrincipalRef?
    @Published private(set) var loadError: String?
    // By account: Copy Privileges reads another account's grants while the checklist shows the selected one's.
    @Published private var grantsErrors: [PluginPrincipalRef: String] = [:]

    @Published var isLoading = false
    @Published private(set) var lastLoadedAt: Date?
    @Published var isResolvingDrop = false
    @Published var isPreparingReview = false
    @Published var review = PrincipalStatementGenerator.Review.empty
    @Published var reviewNotice: String?
    // The staged work the review was made from: Save runs only that.
    var reviewedRevision: Int?
    @Published var applyFailure: String?

    @Published var selection: PluginPrincipalRef?
    @Published var selectedRefs: Set<PluginPrincipalRef> = []
    @Published var selectedScopes: Set<PluginPrivilegeScope> = []
    @Published var detailSegment: DetailSegment = .privileges
    @Published var scopeMode: ScopeMode = .all
    @Published var principalFilter = ""
    @Published var scopeFilter = ""
    @Published var privilegeFilter = ""
    @Published var activeSheet: ActiveSheet?
    @Published var actionError: String?

    @Published private(set) var loader: PrincipalListLoader?

    let expansionStore: PrivilegeExpansionStore
    let databaseManager: DatabaseManager

    @Published var scopeSearchTask: Task<Void, Never>?

    private var changeManagerForwarding: AnyCancellable?
    private var privilegeTreeForwarding: AnyCancellable?

    // A non-forced load resets the change manager, so once a snapshot is in only a forced load may replace it.
    private var hasLoadedSnapshot = false

    // Views observe this object, not the change manager or the tree, so their changes are forwarded through it.
    init(connectionId: UUID, databaseType: DatabaseType, databaseManager: DatabaseManager = .shared) {
        self.connectionId = connectionId
        self.databaseManager = databaseManager
        self.databaseType = databaseType
        expansionStore = PrivilegeExpansionStore(connectionId: connectionId)
        changeManagerForwarding = changeManager.objectWillChange
            .sink { [weak self] in self?.objectWillChange.send() }
        privilegeTreeForwarding = privilegeTree.objectWillChange
            .sink { [weak self] in self?.objectWillChange.send() }
    }

    // MARK: - Derived

    var principalRows: [PrincipalRow] {
        guard !principalFilter.isEmpty else { return allPrincipalRows }
        return SidebarNameFilter.ranked(allPrincipalRows, query: principalFilter, name: \.displayName)
    }

    // Whatever the list's filter hides, for a sheet with a filter of its own.
    var allPrincipalRows: [PrincipalRow] {
        let existing = changeManager.principals.map {
            PrincipalRow(info: $0, stage: changeManager.stage(of: $0.ref))
        }
        let created = changeManager.pendingCreates.map {
            PrincipalRow(
                info: PluginPrincipalInfo(
                    ref: $0.ref,
                    isRole: !$0.canLogin,
                    canLogin: $0.canLogin,
                    attributes: $0.attributes,
                    memberOf: $0.memberOf,
                    connectionLimit: $0.connectionLimit
                ),
                stage: .created
            )
        }
        return existing + created
    }

    var listState: ListState {
        guard hasLoadedSnapshot else { return loadError.map(ListState.failed) ?? .loading }
        guard principalRows.isEmpty else { return .loaded }
        return principalFilter.isEmpty ? .empty : .noMatches
    }

    // The list on screen is still the last one read, so its failure is a notice over it.
    var refreshError: String? {
        hasLoadedSnapshot ? loadError : nil
    }

    func grantsError(for ref: PluginPrincipalRef) -> String? {
        changeManager.hasLoadedGrants(for: ref) ? nil : grantsErrors[ref]
    }

    var selectedPrincipal: PluginPrincipalInfo? {
        guard let selection else { return nil }
        return principalRows.first { $0.ref == selection }?.info
    }

    // Where roles never log in, a staged create's Can log in decides user or role, so it is set in the create sheet only.
    func allowsLoginToggle(for principal: PluginPrincipalInfo) -> Bool {
        guard capabilities.roleMembership else { return false }
        guard !capabilities.roleLogin else { return true }
        return !principal.isRole && changeManager.stage(of: principal.ref) != .created
    }

    var hasChanges: Bool { changeManager.hasChanges }
    var changeCount: Int { changeManager.changeCount }

    var principalCountText: String {
        let users = changeManager.principals.count { !$0.isRole }
        let roles = changeManager.principals.count { $0.isRole }
        switch (users, roles) {
        case (1, 1): return String(localized: "1 user, 1 role")
        case (1, _): return String.localizedStringWithFormat(String(localized: "1 user, %lld roles"), roles)
        case (_, 1): return String.localizedStringWithFormat(String(localized: "%lld users, 1 role"), users)
        default: return String.localizedStringWithFormat(String(localized: "%1$lld users, %2$lld roles"), users, roles)
        }
    }

    var singleSelectedScope: PluginPrivilegeScope? {
        selectedScopes.count == 1 ? selectedScopes.first : nil
    }

    var isMixedScopeSelection: Bool {
        guard selectedScopes.count > 1 else { return false }
        return Set(selectedScopes.map(\.level)).count > 1
    }

    var privilegeSections: [PrivilegeSection] {
        guard let scope = selectedScopes.first, !isMixedScopeSelection else { return [] }

        return changeManager.sections(for: scope).compactMap { section in
            guard !privilegeFilter.isEmpty else { return section }
            let matches = section.rows.filter {
                $0.title.localizedCaseInsensitiveContains(privilegeFilter)
            }
            guard !matches.isEmpty else { return nil }
            return PrivilegeSection(
                category: section.category,
                descriptors: matches.compactMap(\.descriptor)
            )
        }
    }

    // MARK: - Loading

    func load(forceReload: Bool = false) async {
        guard forceReload || !hasLoadedSnapshot else { return }
        guard let driver = databaseManager.principalDriver(for: connectionId) else {
            loadError = String(
                localized: "This connection does not support user and role management."
            )
            return
        }

        capabilities = Capabilities(
            hostScoping: driver.supportsPrincipalHostScoping,
            roleMembership: driver.supportsRoleMembership,
            ownedObjectReassignment: driver.supportsOwnedObjectReassignment,
            scopeSearch: driver.supportsGrantableScopeSearch,
            restrictsBrowsing: driver.restrictsGrantBrowsingToCurrentDatabase,
            connectionLimit: PluginManager.shared.supportsPrincipalConnectionLimit(for: databaseType),
            password: PluginManager.shared.supportsPrincipalPassword(for: databaseType),
            issuedSecretIsShown: driver.returnsIssuedSecrets
                || PluginManager.shared.supportsPrincipalPassword(for: databaseType),
            roleLogin: PluginManager.shared.supportsRoleLogin(for: databaseType)
        )
        changeManager.cascades = { driver.privilegeCascades(from: $0, to: $1) }

        isLoading = true
        loadError = nil
        defer { isLoading = false }

        do {
            let snapshot = try await PrincipalListLoader.load(connectionId: connectionId, databaseManager: databaseManager)
            // The list on screen keeps its own reads until this one is in.
            let next = PrincipalListLoader(
                connectionId: connectionId, scope: snapshot.scope, driver: snapshot.driver, databaseManager: databaseManager
            )
            let databases = try await next.databases()
            let connectedPrincipal = try await next.currentPrincipal()
            // Another load put its snapshot in while this one waited, and work may be staged on it.
            guard forceReload || !hasLoadedSnapshot else { return }

            await commit(snapshot, loader: next, databases: databases, connectedPrincipal: connectedPrincipal)
        } catch {
            loadError = error.localizedDescription
            Self.logger.error("Failed to load principals: \(error.localizedDescription)")
        }
    }

    // Staged work, picked objects and a search name objects and accounts of the place the list was read, so a list read
    // in another place starts over.
    func commit(
        _ snapshot: PrincipalListLoader.Snapshot,
        loader next: PrincipalListLoader,
        databases: [String],
        connectedPrincipal: PluginPrincipalRef?
    ) async {
        let previous = loader?.scope
        let moved = previous.map { $0 != snapshot.scope } ?? false
        let discarded = moved && hasChanges

        self.databases = databases
        self.connectedPrincipal = connectedPrincipal
        if hasLoadedSnapshot, !moved {
            changeManager.reload(principals: snapshot.principals, catalog: snapshot.catalog, scope: snapshot.scope)
        } else {
            changeManager.load(principals: snapshot.principals, catalog: snapshot.catalog, scope: snapshot.scope)
        }
        if moved {
            // A sheet opened on the old list names an account of the old place, which may share a name with one here.
            if !showsIssuedSecrets { activeSheet = nil }
            review = .empty
            selectedScopes = []
            scopeFilter = ""
            scopeSearchTask?.cancel()
        }
        grantsErrors = [:]
        // Review Changes reads the list again too, and a refresh that failed before it no longer matters.
        loadError = nil
        loader = next
        hasLoadedSnapshot = true
        lastLoadedAt = Date()

        privilegeTree.configure(
            databases: databases,
            catalog: snapshot.catalog,
            restrictsBrowsing: capabilities.restrictsBrowsing,
            currentDatabase: snapshot.scope.database
                ?? databaseManager.activeSessions[connectionId]?.resolvedBrowseDatabase,
            loader: next
        )

        if let selection, !principalRows.contains(where: { $0.ref == selection }) {
            self.selection = nil
            selectedRefs = []
        }
        if discarded, let previous {
            actionError = PrincipalDatabaseMovedError(listed: previous.database, found: snapshot.scope.database)
                .discardedWorkDescription
        }
        if let selection {
            await loadGrants(for: selection)
        }
        restoreScopePresentation()
        revealRequestedPrincipal()
    }

    func loadGrants(for ref: PluginPrincipalRef) async {
        guard let loader else { return }
        grantsErrors[ref] = nil

        do {
            if !changeManager.hasLoadedGrants(for: ref) {
                changeManager.loadGrants(try await loader.grants(for: ref), for: ref)
            }
            await loadRoleGrants(for: ref)

            if ref == selection, scopeMode == .granted, scopeFilter.isEmpty {
                applyScopeMode()
            }
        } catch {
            // Picking another account cancels this read, and picking this one again starts a new one.
            guard !Task.isCancelled else { return }
            grantsErrors[ref] = error.localizedDescription
            Self.logger.error("Failed to load grants: \(error.localizedDescription)")
        }
    }

    // Show in Users & Roles, once the list is in: the role selected, and the object it came from listed and selected
    // in the outline, so its checklist is the one on screen.
    func revealRequestedPrincipal() {
        guard hasLoadedSnapshot, let request = UsersRolesRevealRequests.shared.take(connectionId: connectionId),
              changeManager.principals.contains(where: { $0.ref == request.principal }) else { return }
        principalFilter = ""
        selectedRefs = [request.principal]
        selection = request.principal
        detailSegment = .privileges
        guard let scope = request.scope else { return }
        selectedScopes = [scope]
        if capabilities.scopeSearch, case let .table(_, _, table) = scope {
            scopeFilter = table
            searchScopes()
        }
    }

    // A reload rebuilds the tree in hierarchy mode, so the mode picker and search field would not match the screen.
    private func restoreScopePresentation() {
        guard scopeFilter.isEmpty else {
            searchScopes()
            return
        }
        guard scopeMode != .all else { return }
        applyScopeMode()
    }

    private func loadRoleGrants(for ref: PluginPrincipalRef) async {
        guard capabilities.roleMembership, let loader else { return }

        let missing = changeManager.roleClosure(for: ref)
            .map { PluginPrincipalRef(name: $0) }
            .filter { !changeManager.hasLoadedGrants(for: $0) }
        guard !missing.isEmpty else { return }

        let loaded = await withTaskGroup(
            of: (PluginPrincipalRef, [PluginGrantInfo])?.self
        ) { group in
            for role in missing {
                group.addTask {
                    guard let grants = try? await loader.grants(for: role) else { return nil }
                    return (role, grants)
                }
            }
            var results: [(PluginPrincipalRef, [PluginGrantInfo])] = []
            for await result in group {
                if let result { results.append(result) }
            }
            return results
        }

        for (role, grants) in loaded {
            changeManager.loadGrants(grants, for: role)
        }
    }

    func report(_ error: Error, context: String) {
        actionError = error.localizedDescription
        Self.logger.error("Failed to \(context, privacy: .public): \(error.localizedDescription)")
    }
}
