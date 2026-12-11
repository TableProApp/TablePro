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

    enum ActiveSheet: Identifiable {
        case create
        case createRole
        case changePassword(PluginPrincipalRef)
        case drop(PrincipalDropPrompt)
        case roleMembership(PluginPrincipalRef)
        case copyPrivileges(PluginPrincipalRef)
        case review

        var id: String {
            switch self {
            case .create: "create"
            case .createRole: "createRole"
            case let .changePassword(ref): "password:\(ref.displayName)"
            case let .drop(prompt): "drop:\(prompt.id)"
            case let .roleMembership(ref): "membership:\(ref.displayName)"
            case let .copyPrivileges(ref): "copy:\(ref.displayName)"
            case .review: "review"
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
        var roleLogin = true
    }

    nonisolated static let logger = Logger(subsystem: "com.TablePro", category: "UsersRolesViewModel")
    static let scopeSearchLimit = 200

    let connectionId: UUID
    let databaseType: DatabaseType

    let changeManager = PrincipalChangeManager()
    let privilegeTree = PrivilegeTreeModel()

    @Published private(set) var capabilities = Capabilities()
    @Published private(set) var databases: [String] = []
    @Published private(set) var connectedPrincipal: PluginPrincipalRef?
    @Published private(set) var loadError: String?
    @Published private(set) var grantsError: String?

    @Published var isLoading = false
    @Published private(set) var lastLoadedAt: Date?
    @Published var isResolvingDrop = false
    @Published var previewStatements: [SchemaStatement] = []
    @Published var editorScript = PrincipalStatementGenerator.EditorScript.empty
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

    @Published var scopeSearchTask: Task<Void, Never>?

    private var changeManagerForwarding: AnyCancellable?
    private var privilegeTreeForwarding: AnyCancellable?

    /// The tab's view loads again on every tab or connection switch, and a non-forced load resets
    /// the change manager, so once a snapshot is in only a forced load may replace it.
    private var hasLoadedSnapshot = false

    /// Every view on this tab observes the view model, not `changeManager`, and reads the staged
    /// grants, the change count and each principal's stage through it. A change the manager
    /// published reached none of them: a ticked privilege stayed unticked, and Review & Apply and
    /// "Modified" stayed stale until the view model happened to publish something of its own.
    ///
    /// The scope outline reads the tree's structure version through the view model the same way,
    /// so a search result or a switch to Granted reached it only when something else published.
    /// The tree publishes only when its roots are replaced, so a lazy expand does not reload the
    /// whole outline through this.
    init(connectionId: UUID, databaseType: DatabaseType) {
        self.connectionId = connectionId
        self.databaseType = databaseType
        expansionStore = PrivilegeExpansionStore(connectionId: connectionId)
        changeManagerForwarding = changeManager.objectWillChange
            .sink { [weak self] in self?.objectWillChange.send() }
        privilegeTreeForwarding = privilegeTree.objectWillChange
            .sink { [weak self] in self?.objectWillChange.send() }
    }

    // MARK: - Derived

    var principalRows: [PrincipalRow] {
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
        let rows = existing + created
        guard !principalFilter.isEmpty else { return rows }

        return SidebarNameFilter.ranked(rows, query: principalFilter, name: \.displayName)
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
        return String(format: String(localized: "%1$lld users, %2$lld roles"), users, roles)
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
        guard let driver = DatabaseManager.shared.principalDriver(for: connectionId) else {
            loadError = String(
                localized: "This connection does not support user and role management."
            )
            return
        }
        if loader == nil || forceReload {
            loader = PrincipalListLoader(driver: driver)
        }
        guard let loader else { return }

        capabilities = Capabilities(
            hostScoping: driver.supportsPrincipalHostScoping,
            roleMembership: driver.supportsRoleMembership,
            ownedObjectReassignment: driver.supportsOwnedObjectReassignment,
            scopeSearch: driver.supportsGrantableScopeSearch,
            restrictsBrowsing: driver.restrictsGrantBrowsingToCurrentDatabase,
            connectionLimit: PluginManager.shared.supportsPrincipalConnectionLimit(for: databaseType),
            roleLogin: PluginManager.shared.supportsRoleLogin(for: databaseType)
        )
        changeManager.cascades = { driver.privilegeCascades(from: $0, to: $1) }

        isLoading = true
        loadError = nil
        defer { isLoading = false }

        do {
            let snapshot = try await loader.load(forceReload: forceReload)
            let databases = try await loader.databases()
            let connectedPrincipal = try await loader.currentPrincipal()
            /// Another load put its snapshot in while this one waited, and work may be staged on it.
            guard forceReload || !hasLoadedSnapshot else { return }

            self.databases = databases
            self.connectedPrincipal = connectedPrincipal

            if forceReload {
                changeManager.reload(principals: snapshot.principals, catalog: snapshot.catalog)
            } else {
                changeManager.load(principals: snapshot.principals, catalog: snapshot.catalog)
            }
            hasLoadedSnapshot = true
            lastLoadedAt = Date()

            privilegeTree.configure(
                databases: databases,
                catalog: snapshot.catalog,
                restrictsBrowsing: capabilities.restrictsBrowsing,
                currentDatabase: DatabaseManager.shared.activeSessions[connectionId]?.resolvedBrowseDatabase,
                loader: loader
            )

            if let selection, !principalRows.contains(where: { $0.ref == selection }) {
                self.selection = nil
                selectedRefs = []
            }
            if let selection {
                await loadGrants(for: selection)
            }
            restoreScopePresentation()
            revealRequestedPrincipal()
        } catch {
            loadError = error.localizedDescription
            Self.logger.error("Failed to load principals: \(error.localizedDescription)")
        }
    }

    func loadGrants(for ref: PluginPrincipalRef) async {
        guard let loader else { return }
        grantsError = nil

        do {
            if !changeManager.hasLoadedGrants(for: ref) {
                changeManager.loadGrants(try await loader.grants(for: ref), for: ref)
            }
            await loadRoleGrants(for: ref)

            if ref == selection, scopeMode == .granted, scopeFilter.isEmpty {
                applyScopeMode()
            }
        } catch {
            grantsError = error.localizedDescription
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

    /// A reload rebuilds the tree in hierarchy mode. Put back whatever the user was actually
    /// looking at, so the mode picker and the search field do not lie about what is on screen.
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
