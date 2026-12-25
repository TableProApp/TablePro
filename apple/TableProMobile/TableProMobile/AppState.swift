import Foundation
import Observation
import os
import TableProConnectionLibrary
import TableProDatabase
import TableProLogRedaction
import TableProModels
import TableProSyncTransport

@MainActor @Observable
final class AppState {
    private static let logger = Logger(subsystem: "com.TablePro", category: "AppState")

    private var connectionsState: Loadable<[DatabaseConnection]> = .loading
    private var groupsState: Loadable<[ConnectionGroup]> = .loading
    private var tagsState: Loadable<[ConnectionTag]> = .loading
    // Outside `loadStatus`: a projects file that fails to load reads as no projects, never as a locked library.
    private var projectsState: Loadable<[ConnectionProject]> = .loading

    var connections: [DatabaseConnection] { connectionsState.value ?? [] }
    var groups: [ConnectionGroup] { groupsState.value ?? [] }
    var tags: [ConnectionTag] { tagsState.value ?? ConnectionTag.presets }
    var projects: [ConnectionProject] { projectsState.value ?? [] }

    var loadStatus: LoadStatus {
        if connectionsState.isFailed || groupsState.isFailed || tagsState.isFailed {
            return .failed
        }
        if connectionsState.isLoaded && groupsState.isLoaded && tagsState.isLoaded {
            return .ready
        }
        return .loading
    }

    private(set) var sampleResetRevision = 0
    // Bumped when a connection's SSH tunnel stops on its own, so its screen redials.
    private(set) var tunnelDeaths: [UUID: Int] = [:]
    // Bumped by a save that leaves the record dialing the same way but changes what it dials with, a secret or the
    // bookmark of its file, so every window holding the connection reconnects.
    private(set) var redialRequests: [UUID: Int] = [:]
    private var sessionRevisions: [UUID: Int] = [:]
    private var editorHolders: [UUID: Set<ObjectIdentifier>] = [:]
    // A redial asked while a row edit holds the connection, and whether it drops the dial, run once the edit lets go.
    private var heldRedials: [UUID: Bool] = [:]
    let onboarding: OnboardingPreferences
    let connectionManager: ConnectionManager
    let sessionTransactions: SessionTransactionMonitor
    let sessionRedialer: SessionRedialer
    let backgroundRelease: BackgroundReleaseCoordinator
    let queryActivities = QueryActivityController()
    let catalogChanges = CatalogChangeBoard()
    let sessionModels = ConnectionSessionModels()
    let syncCoordinator: IOSSyncCoordinator
    let account: AccountModel

    @ObservationIgnored private var automaticPresentationOwner: UUID?
    @ObservationIgnored private var pastedSSHKeysAwaitingKeychain: [UUID: String] = [:]
    // A failed save leaves the change in memory only, so sync must not take an equal download as already saved.
    @ObservationIgnored private var unsavedLibraryParts: Set<LibraryPart> = []
    let libraryPreferences: ConnectionLibraryPreferences
    let sshProvider: IOSSSHProvider
    let secureStore: any SecureStore
    let localDatabaseFiles: LocalDatabaseFileLocator
    let queryHistory: QueryHistoryStorage
    // Outside `loadStatus`, so a saved queries file that fails to load never locks the connections.
    let savedQueries: SavedQueryLibrary

    private let sampleInstaller: SampleDatabaseInstaller
    private let libraryPublisher: ConnectionLibraryPublisher
    private let library: CoreLibraryStore

    init(
        libraryDirectory: URL = LibraryStorage.defaultDirectory,
        defaults: UserDefaults = .standard,
        secureStore: any SecureStore = KeychainSecureStore(),
        syncCoordinator injectedSyncCoordinator: IOSSyncCoordinator? = nil,
        sampleInstaller: SampleDatabaseInstaller = .live,
        localDatabaseFiles: LocalDatabaseFileLocator = .live,
        bookmarkStore: FileBookmarkStore = FileBookmarkStore(),
        libraryPublisher: ConnectionLibraryPublisher? = nil,
        driverFactory injectedDriverFactory: (any DriverFactory)? = nil,
        account injectedAccount: AccountModel? = nil
    ) {
        self.sampleInstaller = sampleInstaller
        self.libraryPublisher = libraryPublisher ?? .live(defaults: defaults)
        self.localDatabaseFiles = localDatabaseFiles
        localDatabaseFiles.container.recordCurrentContainer()
        onboarding = OnboardingPreferences(defaults: defaults)
        libraryPreferences = ConnectionLibraryPreferences(defaults: defaults)
        syncCoordinator = injectedSyncCoordinator ?? IOSSyncCoordinator()
        account = injectedAccount ?? .live(configuration: onboarding.managed)
        library = CoreLibraryStore(directory: libraryDirectory, defaults: defaults, secureStore: secureStore)
        queryHistory = QueryHistoryStorage(directory: libraryDirectory)
        savedQueries = SavedQueryLibrary(directory: libraryDirectory, syncCoordinator: syncCoordinator)
        let driverFactory: any DriverFactory = injectedDriverFactory
            ?? IOSDriverFactory(bookmarkStore: bookmarkStore, localFiles: localDatabaseFiles, secureStore: secureStore)
        self.secureStore = secureStore
        let sshProvider = IOSSSHProvider(secureStore: secureStore, container: localDatabaseFiles.container)
        self.sshProvider = sshProvider
        let connectionManager = ConnectionManager(
            driverFactory: driverFactory,
            secureStore: secureStore,
            sshProvider: sshProvider
        )
        self.connectionManager = connectionManager
        self.sessionTransactions = SessionTransactionMonitor { [connectionManager] id in
            connectionManager.session(for: id)?.driver
        }
        self.sessionRedialer = SessionRedialer(connectionManager: connectionManager)
        self.backgroundRelease = BackgroundReleaseCoordinator(connectionManager: connectionManager)
        sshProvider.observeTunnelDeaths { [weak self] connectionId in
            Task { @MainActor in
                self?.tunnelDeaths[connectionId, default: 0] += 1
            }
        }
        connectionManager.observeSessionEnds { [weak self] id, driver in
            Task { @MainActor in
                self?.sessionEnded(id, driver: driver)
            }
        }
        loadPersistedData()
        savedQueries.syncsOwner = { [weak self] id in
            self?.syncsConnection(id) ?? true
        }

        guard !TestRuntime.isActive else { return }

        account.openIfNeeded()
        observeManagedConfiguration()

        if loadStatus == .ready {
            removeWhatDeletedConnectionsLeft()
            Task {
                publishLibrary()
            }
        }

        connectSync()
    }

    // The Keychain and certificate folder listings block, so they run off the main actor at utility
    // priority, against the library as it stands once the Keychain listing returns, not at launch.
    private func removeWhatDeletedConnectionsLeft() {
        Task.detached(priority: .utility) { [self] in
            await KeychainSecureStore.cleanOrphanedCredentials { self.loadedConnectionIds }
            guard let kept = await loadedConnectionIds else { return }
            CertificateMaterializer().releaseAll(except: kept)
        }
    }

    // A record this build cannot read still owns its secrets and files.
    private var loadedConnectionIds: Set<UUID>? {
        loadStatus == .ready ? Set(connections.map(\.id)).union(library.unreadable.connections) : nil
    }

    // Separate from init, which skips it under tests, so a test can run the wiring the app runs.
    func connectSync() {
        syncCoordinator.onConnectionsChanged = { [weak self] merged in
            self?.applySyncedConnections(merged) ?? false
        }

        syncCoordinator.onGroupsChanged = { [weak self] merged in
            guard let self else { return false }
            guard merged != self.groups || self.unsavedLibraryParts.contains(.groups) else { return true }
            guard self.persist(groups: merged, onlyIfSaved: true) else { return false }
            self.publishLibrary()
            return true
        }

        syncCoordinator.getProjects = { [weak self] in
            self?.projectsState.value
        }

        syncCoordinator.onProjectsChanged = { [weak self] merged in
            guard let self, self.areProjectsWritable else { return false }
            guard merged != self.projects || self.unsavedLibraryParts.contains(.projects) else { return true }
            guard self.persist(projects: merged, onlyIfSaved: true) else { return false }
            self.publishLibrary()
            return true
        }

        syncCoordinator.onTagsChanged = { [weak self] merged in
            guard let self else { return false }
            guard merged != self.tags || self.unsavedLibraryParts.contains(.tags) else { return true }
            return self.persist(tags: merged, onlyIfSaved: true)
        }

        syncCoordinator.getCurrentState = { [weak self] in
            guard let self, self.loadStatus == .ready else { return nil }
            return (self.connections, self.groups, self.tags)
        }

        syncCoordinator.unreadableCopies = { [weak self] in
            self?.unreadableCopies ?? UnreadableCopies()
        }

        syncCoordinator.onUnreadableCopiesSettled = { [weak self] deleted, listed in
            self?.removeWithNextSave(deleted, keeping: listed)
        }

        syncCoordinator.getSavedQueries = { [weak self] in
            self?.savedQueries.syncContents
        }

        syncCoordinator.onSavedQueriesChanged = { [weak self] merged in
            self?.savedQueries.applySynced(merged) ?? false
        }
    }

    // MARK: - Sessions

    // Every window of a connection shares one session, so each follows when another window ends, replaces or moves it.
    func sessionRevision(for connectionId: UUID) -> Int {
        sessionRevisions[connectionId, default: 0]
    }

    // The session ends here, once, before any window rebuilds: a window holding its rebuild would otherwise end the
    // session another window opened since. An import holding the session finishes first, and so does a row edit, whose
    // save needs the session it was made on. A record that dials another way also drops the dial in flight, which was
    // for the old record.
    func redialConnection(_ connectionId: UUID, droppingDial: Bool = false) {
        guard editorHolders[connectionId] == nil else {
            heldRedials[connectionId] = heldRedials[connectionId, default: false] || droppingDial
            return
        }
        sessionTransactions.afterImport(connectionId) { [weak self] in
            Task { @MainActor [weak self] in
                guard let self else { return }
                if droppingDial {
                    sessionModels.existing(connectionId)?.reset()
                }
                await connectionManager.disconnect(connectionId)
                redialRequests[connectionId, default: 0] += 1
            }
        }
    }

    // Every window follows a record that dials another way, whoever changed it: a save here, another window or a pull.
    private func redialConnections(changedFrom old: [DatabaseConnection], to new: [DatabaseConnection]) {
        for case .redialed(let record) in ConnectionRecordChange.changes(from: old, to: new) {
            redialConnection(record.id, droppingDial: true)
        }
    }

    func bumpSessionRevision(_ connectionId: UUID) {
        sessionRevisions[connectionId, default: 0] += 1
    }

    // A window with unsaved row edits names its table without a database, so no other window may move the shared session.
    func setEditorHold(_ isHolding: Bool, by holder: AnyObject, on connectionId: UUID) {
        let id = ObjectIdentifier(holder)
        if isHolding {
            editorHolders[connectionId, default: []].insert(id)
        } else {
            editorHolders[connectionId]?.remove(id)
            if editorHolders[connectionId]?.isEmpty == true { editorHolders[connectionId] = nil }
            releaseHeldRedial(connectionId)
        }
    }

    func isHeldByEditor(_ connectionId: UUID) -> Bool {
        editorHolders[connectionId] != nil
    }

    // A connection deleted while its edit held the redial has no session left to end.
    private func releaseHeldRedial(_ connectionId: UUID) {
        guard editorHolders[connectionId] == nil, let droppingDial = heldRedials.removeValue(forKey: connectionId),
              connections.contains(where: { $0.id == connectionId }) else { return }
        redialConnection(connectionId, droppingDial: droppingDial)
    }

    func holdsEditor(_ connectionId: UUID, besides holder: AnyObject) -> Bool {
        !(editorHolders[connectionId] ?? []).subtracting([ObjectIdentifier(holder)]).isEmpty
    }

    private func sessionEnded(_ connectionId: UUID, driver: any DatabaseDriver) {
        sessionTransactions.sessionEnded(connectionId, driver: driver)
        sessionModels.existing(connectionId)?.sessionEnded(driver)
        bumpSessionRevision(connectionId)
    }

    // MARK: - Load / Retry

    var isLibraryWritable: Bool {
        loadStatus == .ready
    }

    func retryLoadIfFailed() {
        savedQueries.retryLoadIfFailed()
        guard loadStatus == .failed else { return }
        Self.logger.info("Retrying persistence load after previous failure")
        loadPersistedData()
        guard loadStatus == .ready else { return }
        publishLibrary()
    }

    // A background wake can come while the device is locked and the library unreadable, so nothing runs until it loads.
    func syncFromBackground(_ trigger: SyncTrigger) async -> Bool {
        guard onboarding.isCloudSyncEnabled else { return false }
        retryLoadIfFailed()
        guard loadStatus == .ready else {
            Self.logger.warning("Background sync skipped: persistence load not ready (likely device locked)")
            return false
        }
        await syncCoordinator.sync(trigger)
        return true
    }

    // A record this build cannot read keeps its id: adding another with it, as an import can, would write over it.
    private func logUnreadableIdRefusal() {
        Self.logger.error("Refused a library write that reuses the id of a record this build cannot read")
    }

    private func refuseWriteIfNotReady() -> Bool {
        guard isLibraryWritable else {
            Self.logger.error("Refusing a library write while the stored library is not loaded")
            return true
        }
        return false
    }

    // The widget, Spotlight and the Shortcuts parameters show the active project, like the list.
    private func publishLibrary() {
        guard loadStatus == .ready else { return }
        libraryPublisher.publish(scopedConnections, favoritesOrder: libraryPreferences.favoritesOrder)
    }

    @discardableResult
    func applySyncedConnections(_ pulled: [DatabaseConnection]) -> Bool {
        guard !refuseWriteIfNotReady() else { return false }
        let merged = pulled.map { MongoURISecretMigration.keepingSecretsInKeychain($0, in: secureStore) }
        guard !merged.isSameRecords(as: connections) || unsavedLibraryParts.contains(.connections) else { return true }
        let removedIds = Set(connections.map(\.id)).subtracting(merged.map(\.id))
        guard persist(connections: merged, onlyIfSaved: true) else { return false }
        localState.purge(removedIds)
        sessionModels.purge(removedIds)
        savedQueries.removeRecords(ofConnections: removedIds, tombstoning: false)
        publishLibrary()
        return true
    }

    // An owner this build cannot read syncs only when its standing says so; one just deleted still did.
    private func syncsConnection(_ id: UUID) -> Bool {
        if let connection = connections.first(where: { $0.id == id }) {
            return connection.participatesInSync
        }
        guard library.unreadable.connections.contains(id) else { return true }
        return syncCoordinator.metadata.standing(ofConnection: id) == .syncs
    }

    private func loadPersistedData() {
        do {
            let loaded = try library.load()
            connectionsState = .loaded(loaded.connections)
            groupsState = .loaded(loaded.groups)
            tagsState = .loaded(loaded.tags)
            projectsState = .loaded(loaded.projects)
            recordConnectionStanding()
            movePastedSSHKeysToKeychain()
            moveMongoURISecretsToKeychain(from: loaded.connections)
        } catch {
            connectionsState = .failed(error)
            groupsState = .failed(error)
            tagsState = .failed(error)
            projectsState = .failed(error)
            Self.logger.error("Library load failed: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
    }

    private func moveMongoURISecretsToKeychain(from loaded: [DatabaseConnection]) {
        let cleaned = loaded.map { MongoURISecretMigration.keepingSecretsInKeychain($0, in: secureStore) }
        guard cleaned != loaded else { return }
        connectionsState = .loaded(cleaned)
        do {
            try library.write(
                libraryImage(connections: cleaned),
                keepingPastedSSHKeys: pastedSSHKeysAwaitingKeychain,
                removingSecrets: true
            )
        } catch {
            Self.logger.error("Rewriting connections without MongoDB secrets failed: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
    }

    private func movePastedSSHKeysToKeychain() {
        let pending = library.pastedSSHKeys
        guard !pending.isEmpty else { return }
        let unstored = ConnectionSecrets(secureStore: secureStore).storeMissingPrivateKeys(pending)
        pastedSSHKeysAwaitingKeychain = unstored
        let movedCount = pending.count - unstored.count
        guard movedCount > 0 else {
            Self.logger.error("No pasted SSH key reached the Keychain; the connections file keeps them until the next launch")
            return
        }
        Self.logger.info("Moved \(movedCount) pasted SSH keys out of the connections file, \(unstored.count) left for the next launch")
        do {
            try library.write(libraryImage(), keepingPastedSSHKeys: unstored, removingSecrets: true)
        } catch {
            Self.logger.error("Rewriting connections without SSH keys failed: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
    }

    // The library is one store, so a write of one part carries the others as this device holds them.
    private func libraryImage(
        connections: [DatabaseConnection]? = nil,
        groups: [ConnectionGroup]? = nil,
        tags: [ConnectionTag]? = nil,
        projects: [ConnectionProject]? = nil
    ) -> CoreLibraryStore.Library {
        CoreLibraryStore.Library(
            connections: connections ?? self.connections,
            groups: groups ?? self.groups,
            tags: tags ?? self.tags,
            projects: projects ?? self.projects
        )
    }

    // MARK: - Persistence Bridges

    // A pulled change shown but not saved would make the next equal merge report it saved and move the token past it.
    // A local change whose save failed is in memory only, so an equal pull saves it again rather than skip it.
    // `orHeldByTheCore` shows a write the core took while the earlier build's files fell behind, as the library holds it.
    @discardableResult
    private func persist(
        connections: [DatabaseConnection],
        onlyIfSaved: Bool = false,
        orHeldByTheCore: Bool = false
    ) -> Bool {
        let heldKeys = PastedSSHKeyMigration.keysStillHeld(
            pastedSSHKeysAwaitingKeychain,
            by: connections,
            orUnreadable: library.unreadable.connections
        )
        let result = writeLibrary(libraryImage(connections: connections), keepingPastedSSHKeys: heldKeys, part: "connections")
        let saved = result == .saved
        let held = saved || (orHeldByTheCore && result == .filesBehind)
        guard held || !onlyIfSaved else { return false }
        markLibraryPart(.connections, saved: saved)
        let previous = self.connections
        connectionsState = .loaded(connections)
        redialConnections(changedFrom: previous, to: connections)
        pastedSSHKeysAwaitingKeychain = heldKeys
        if saved {
            recordConnectionStanding()
        }
        pruneLibraryPreferences()
        return held
    }

    @discardableResult
    private func persist(groups: [ConnectionGroup], onlyIfSaved: Bool = false) -> Bool {
        let result = writeLibrary(libraryImage(groups: groups), keepingPastedSSHKeys: pastedSSHKeysAwaitingKeychain, part: "groups")
        let saved = result == .saved
        guard saved || !onlyIfSaved else { return false }
        markLibraryPart(.groups, saved: saved)
        groupsState = .loaded(groups)
        pruneLibraryPreferences()
        return saved
    }

    @discardableResult
    private func persist(tags: [ConnectionTag], onlyIfSaved: Bool = false) -> Bool {
        let result = writeLibrary(libraryImage(tags: tags), keepingPastedSSHKeys: pastedSSHKeysAwaitingKeychain, part: "tags")
        let saved = result == .saved
        guard saved || !onlyIfSaved else { return false }
        markLibraryPart(.tags, saved: saved)
        tagsState = .loaded(tags)
        return saved
    }

    @discardableResult
    private func persist(projects: [ConnectionProject], onlyIfSaved: Bool = false) -> Bool {
        let result = writeLibrary(
            libraryImage(projects: projects),
            keepingPastedSSHKeys: pastedSSHKeysAwaitingKeychain,
            part: "projects"
        )
        let saved = result == .saved
        guard saved || !onlyIfSaved else { return false }
        markLibraryPart(.projects, saved: saved)
        projectsState = .loaded(projects)
        return saved
    }

    private enum LibraryWriteResult {
        case saved
        // The core holds it and the earlier build's files are behind, so the next write tries them again.
        case filesBehind
        case failed
    }

    // Every write carries each removal a pull left waiting, since one write saves every part. Only a copy still kept
    // unread is removed: one a newer build reads now is a live record.
    private func writeLibrary(
        _ image: CoreLibraryStore.Library,
        keepingPastedSSHKeys heldKeys: [UUID: String],
        part: String
    ) -> LibraryWriteResult {
        let pending = pendingUnreadableRemovals
        let unreadable = library.unreadable
        let removed = UnreadableCopies(
            connections: pending.connections.intersection(unreadable.connections),
            groups: pending.groups.intersection(unreadable.groups),
            tags: pending.tags.intersection(unreadable.tags)
        )
        do {
            try library.write(image, keepingPastedSSHKeys: heldKeys, removingUnreadable: removed)
        } catch let behind as CoreLibraryStore.FilesBehind {
            let error = behind.underlying
            Self.logger.error("Saved \(part, privacy: .public), and the earlier build's files are behind: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
            return .filesBehind
        } catch {
            Self.logger.error("Failed to save \(part, privacy: .public): \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)")
            return .failed
        }
        settleUnreadableRemovals(pending)
        // An earlier write that failed after its copy went still owes that connection's local state its purge.
        let live = Set(image.connections.map(\.id)).union(library.unreadable.connections)
        purgeRemovedUnreadable(pending.connections.subtracting(live))
        return .saved
    }

    var unreadableCopies: UnreadableCopies {
        library.unreadable
    }

    // Unread copies another device deleted, removed by the next save of their file so their ids stay protected until
    // then. Kept with the sync metadata, which an account switch clears.
    private var pendingUnreadableRemovals: UnreadableCopies {
        UnreadableCopies(recordNames: syncCoordinator.metadata.removalsPendingForUnreadableCopies)
    }

    private func settleUnreadableRemovals(_ removed: UnreadableCopies) {
        guard !removed.isEmpty else { return }
        syncCoordinator.metadata.removalsPendingForUnreadableCopies.subtract(removed.recordNames)
    }

    // Marked unsaved, so the merge that follows writes each file even when its list is unchanged. A record the server
    // lists again was saved after the deletion still waiting from an earlier pull.
    private func removeWithNextSave(_ deleted: UnreadableCopies, keeping listed: UnreadableCopies) {
        let metadata = syncCoordinator.metadata
        metadata.removalsPendingForUnreadableCopies = metadata.removalsPendingForUnreadableCopies
            .subtracting(listed.recordNames)
            .union(deleted.recordNames)
        if !deleted.connections.isEmpty { unsavedLibraryParts.insert(.connections) }
        if !deleted.groups.isEmpty { unsavedLibraryParts.insert(.groups) }
        if !deleted.tags.isEmpty { unsavedLibraryParts.insert(.tags) }
        if !deleted.projects.isEmpty { unsavedLibraryParts.insert(.projects) }
    }

    // What belonged to a connection another device deleted goes with it, as for one this device could read.
    private func purgeRemovedUnreadable(_ ids: Set<UUID>) {
        guard !ids.isEmpty else { return }
        localState.purge(ids)
        sessionModels.purge(ids)
        savedQueries.removeRecords(ofConnections: ids, tombstoning: false)
    }

    // Kept by id outside the record, so one this build can no longer read keeps the standing it had.
    private func recordConnectionStanding() {
        syncCoordinator.metadata.recordConnectionStanding(
            syncing: Set(connections.filter(\.participatesInSync).map(\.id)),
            keptOff: Set(connections.filter { !$0.participatesInSync }.map(\.id)),
            unreadable: library.unreadable.connections
        )
    }

    // One write saves every part, so a part an earlier write left unsaved is saved too.
    private func markLibraryPart(_ part: LibraryPart, saved: Bool) {
        if saved {
            unsavedLibraryParts.removeAll()
        } else {
            unsavedLibraryParts.insert(part)
        }
    }

    private func pruneLibraryPreferences() {
        guard loadStatus == .ready else { return }
        let unreadable = library.unreadable
        let unreadableConnectionIds = unreadable.connections
        libraryPreferences.prune(
            connectionIds: Set(connections.map(\.id)).union(unreadableConnectionIds),
            favoriteIds: Set(connections.filter(\.isFavorite).map(\.id)).union(unreadableConnectionIds),
            groupIds: Set(groups.map(\.id)).union(unreadable.groups)
        )
    }

    private var validGroupIds: Set<UUID> {
        Set(groups.map(\.id))
    }

    // MARK: - Projects

    // False while the projects file could not be read: the list shows All Connections and no project is written.
    var areProjectsWritable: Bool {
        isLibraryWritable && projectsState.isLoaded
    }

    var orderedProjects: [ConnectionProject] {
        ConnectionLibraryEditing.orderedProjects(projects)
    }

    var projectScope: LibraryProjectScope {
        LibraryProjectScope(groups: groups, projects: projects)
    }

    // Nil is All Connections, which an id no project holds reads as too.
    var activeProjectId: UUID? {
        projectScope.resolved(libraryPreferences.activeProjectId)
    }

    var activeProject: ConnectionProject? {
        activeProjectId.flatMap { id in projects.first { $0.id == id } }
    }

    // What the list, search and every chooser show. Storage, sync, cleanup and lookups by id read the full lists.
    var scopedLibrary: LibraryScopedLibrary<DatabaseConnection, ConnectionGroup> {
        projectScope.scoped(connections: connections, groups: groups, active: libraryPreferences.activeProjectId)
    }

    // For a group picker. A record opened from outside the active project still finds the group it is in.
    func groupChoices(including groupId: UUID?) -> [ConnectionGroup] {
        let scoped = scopedGroups
        guard let groupId, !scoped.contains(where: { $0.id == groupId }) else { return scoped }
        return groups
    }

    var scopedConnections: [DatabaseConnection] { scopedLibrary.connections }
    var scopedGroups: [ConnectionGroup] { scopedLibrary.groups }
    var scopedConnectionIds: Set<UUID> { scopedLibrary.connectionIds }

    func setActiveProject(_ projectId: UUID?) {
        guard projectId != libraryPreferences.activeProjectId else { return }
        libraryPreferences.setActiveProject(projectId)
        publishLibrary()
    }

    @discardableResult
    func addProject(named name: String) -> ProjectWriteOutcome {
        guard areProjectsWritable else { return .refused }
        let result = ConnectionLibraryEditing.addingProject(named: name, to: projects)
        guard case .applied(let id) = result.outcome else { return result.outcome }
        persist(projects: result.projects)
        syncCoordinator.markDirtyProject(id)
        syncCoordinator.scheduleSyncAfterChange()
        return result.outcome
    }

    // An import brings its own id, colour and icon.
    @discardableResult
    func addImportedProject(_ project: ConnectionProject) -> Bool {
        guard areProjectsWritable else { return false }
        guard !projects.contains(where: { $0.id == project.id }) else {
            logUnreadableIdRefusal()
            return false
        }
        persist(projects: projects + [project])
        syncCoordinator.markDirtyProject(project.id)
        syncCoordinator.scheduleSyncAfterChange()
        return true
    }

    @discardableResult
    func renameProject(_ id: UUID, to name: String) -> ProjectWriteOutcome {
        guard areProjectsWritable else { return .refused }
        let result = ConnectionLibraryEditing.renamingProject(id, to: name, in: projects)
        guard case .applied = result.outcome else { return result.outcome }
        persist(projects: result.projects)
        syncCoordinator.markDirtyProject(id)
        syncCoordinator.scheduleSyncAfterChange()
        return result.outcome
    }

    func reorderProjects(_ orderedIds: [UUID]) {
        guard areProjectsWritable else { return }
        let result = ConnectionLibraryEditing.reorderingProjects(orderedIds, in: projects)
        guard !result.changed.isEmpty else { return }
        persist(projects: result.projects)
        for id in result.changed {
            syncCoordinator.markDirtyProject(id)
        }
        syncCoordinator.scheduleSyncAfterChange()
    }

    func deleteProject(_ id: UUID) {
        guard areProjectsWritable else { return }
        guard let change = ConnectionLibraryEditing.deletingProject(
            id,
            projects: projects,
            groups: groups,
            connections: connections
        ) else { return }
        persist(projects: change.projects)
        persistAssignment(
            groups: change.groups,
            connections: change.connections,
            changedGroupIds: change.changedGroupIds,
            changedConnectionIds: change.changedConnectionIds
        )
        if libraryPreferences.activeProjectId == id {
            libraryPreferences.setActiveProject(nil)
        }
        publishLibrary()
        syncCoordinator.markDeletedProject(id)
        syncCoordinator.scheduleSyncAfterChange()
    }

    // A connection inside a group is left where it is: it moves with its top-level group.
    func moveToProject(_ projectId: UUID?, connections connectionIds: Set<UUID>, groups groupIds: Set<UUID>) {
        guard !refuseWriteIfNotReady() else { return }
        let change = ConnectionLibraryEditing.assigningProject(
            projectId,
            toConnections: connectionIds.subtracting(library.unreadable.connections),
            groups: groupIds,
            in: connections,
            groups: groups
        )
        guard !change.changedGroupIds.isEmpty || !change.changedConnectionIds.isEmpty else { return }
        persistAssignment(
            groups: change.groups,
            connections: change.connections,
            changedGroupIds: change.changedGroupIds,
            changedConnectionIds: change.changedConnectionIds
        )
        publishLibrary()
        syncCoordinator.scheduleSyncAfterChange()
    }

    private func persistAssignment(
        groups updatedGroups: [ConnectionGroup],
        connections updatedConnections: [DatabaseConnection],
        changedGroupIds: [UUID],
        changedConnectionIds: [UUID]
    ) {
        if !changedGroupIds.isEmpty {
            persist(groups: updatedGroups)
            for id in changedGroupIds {
                syncCoordinator.markDirtyGroup(id)
            }
        }
        if !changedConnectionIds.isEmpty {
            persist(connections: updatedConnections)
            for id in changedConnectionIds where syncsConnection(id) {
                syncCoordinator.markDirty(id)
            }
        }
    }

    // MARK: - Connections

    func isConnectionRemoved(_ id: UUID) -> Bool {
        loadStatus == .ready && !connections.contains { $0.id == id }
    }

    func offersHandoff(for connection: DatabaseConnection) -> Bool {
        !connection.isSample && !isConnectionRemoved(connection.id)
    }

    @discardableResult
    func addConnection(_ connection: DatabaseConnection) -> Bool {
        addingConnection(connection) == .applied
    }

    // What the person makes lands in the project they are looking at. An import and the sample name their own.
    @discardableResult
    func addConnectionToActiveProject(_ connection: DatabaseConnection) -> LibraryWriteOutcome {
        var placed = connection
        placed.projectId = activeProjectId
        return addingConnection(placed)
    }

    private func addingConnection(_ connection: DatabaseConnection) -> LibraryWriteOutcome {
        apply(ConnectionLibraryEditing.adding(connection, to: connections, groups: groups))
    }

    // `movesFileAway` reads the record as stored now, which another window or device can have moved to another file.
    @discardableResult
    func mutateConnection(
        _ id: UUID,
        refusingIf movesFileAway: (DatabaseConnection) -> Bool = { _ in false },
        _ mutate: (inout DatabaseConnection) -> Void
    ) -> LibraryWriteOutcome {
        guard !refuseWriteIfNotReady() else { return .refused }
        if let current = connections.first(where: { $0.id == id }), movesFileAway(current) {
            return .fileMoved
        }
        guard let change = ConnectionLibraryEditing.mutatingConnection(
            id,
            in: connections,
            groups: groups,
            mutate
        ) else { return .missing }
        return apply(change)
    }

    func reorderConnections(_ orderedIds: [UUID]) {
        apply(ConnectionLibraryEditing.reordering(orderedIds, in: connections))
    }

    func moveConnections(_ ids: [UUID], toGroup groupId: UUID?, before: UUID? = nil) {
        apply(ConnectionLibraryEditing.moving(
            ids,
            toGroup: groupId,
            before: before,
            in: connections,
            groups: groups
        ))
    }

    func renameConnection(_ id: UUID, to name: String) {
        apply(ConnectionLibraryEditing.renaming(id, to: name, in: connections))
    }

    func setFavorite(_ ids: Set<UUID>, isFavorite: Bool) {
        let previousOrder = libraryPreferences.favoritesOrder
        guard apply(ConnectionLibraryEditing.settingFavorite(ids, to: isFavorite, in: connections)) == .applied else {
            return
        }
        guard isFavorite else {
            libraryPreferences.setFavoritesOrder(LibraryOrdering.favoritesOrder(previousOrder, removing: ids))
            return
        }
        let known = Set(previousOrder)
        let added = connections.map(\.id).filter { ids.contains($0) && !known.contains($0) }
        libraryPreferences.setFavoritesOrder(previousOrder + added)
        publishLibrary()
    }

    // The list shows one project and the saved order holds every project's, so the new order is merged in.
    func reorderFavorites(_ orderedIds: [UUID]) {
        libraryPreferences.setFavoritesOrder(LibraryOrdering.favoritesOrder(
            libraryPreferences.favoritesOrder,
            scoped: orderedIds,
            reorderedTo: orderedIds
        ))
        publishLibrary()
    }

    // The record as stored now, which another window or device can have changed since the list showed it, so the
    // copy and the secrets it takes are of one connection. They are copied once the copy is saved, so a copy that was
    // not saved leaves none behind.
    @discardableResult
    func duplicateConnection(_ id: UUID) -> LibraryWriteOutcome {
        guard !refuseWriteIfNotReady() else { return .refused }
        guard let stored = connections.first(where: { $0.id == id }) else { return .missing }
        let result = ConnectionLibraryEditing.duplicating(
            stored,
            named: String(format: String(localized: "%@ Copy"), stored.name),
            in: connections,
            validGroupIds: validGroupIds
        )
        let outcome = apply(result.change)
        if outcome == .applied {
            ConnectionSecrets(secureStore: secureStore).copy(from: stored.id, to: result.copy.id)
        }
        return outcome
    }

    func removeConnections(_ ids: Set<UUID>) {
        guard !refuseWriteIfNotReady() else { return }
        let removed = connections.filter { ids.contains($0.id) }
        guard !removed.isEmpty else { return }
        persist(connections: connections.filter { !ids.contains($0.id) })
        localState.purge(Set(removed.map(\.id)))
        sessionModels.purge(Set(removed.map(\.id)))
        let syncedIds = Set(removed.filter(\.participatesInSync).map(\.id))
        savedQueries.removeRecords(ofConnections: syncedIds, tombstoning: true)
        savedQueries.removeRecords(ofConnections: Set(removed.map(\.id)).subtracting(syncedIds), tombstoning: false)
        publishLibrary()
        for connection in removed where connection.participatesInSync {
            syncCoordinator.markDeleted(connection.id)
        }
        syncCoordinator.scheduleSyncAfterChange()
    }

    // A record that was not written is not shown either, so nothing written after it, a secret, a bookmark or a
    // redial, can land for a record the disk does not hold.
    @discardableResult
    private func apply(_ change: ConnectionLibraryChange) -> LibraryWriteOutcome {
        guard !refuseWriteIfNotReady() else { return .refused }
        guard !change.changedConnectionIds.isEmpty else { return .unchanged }
        guard library.unreadable.connections.isDisjoint(with: change.changedConnectionIds) else {
            logUnreadableIdRefusal()
            return .refused
        }
        guard persist(connections: change.connections, onlyIfSaved: true, orHeldByTheCore: true) else { return .notWritten }
        publishLibrary()
        let syncedIds = Set(change.connections.filter(\.participatesInSync).map(\.id))
        for id in change.changedConnectionIds where syncedIds.contains(id) {
            syncCoordinator.markDirty(id)
        }
        syncCoordinator.scheduleSyncAfterChange()
        return .applied
    }

    private var localState: ConnectionLocalState {
        ConnectionLocalState(
            secrets: ConnectionSecrets(secureStore: secureStore),
            queryHistory: queryHistory,
            defaults: .standard
        )
    }

    // MARK: - Groups

    @discardableResult
    func addGroup(_ group: ConnectionGroup) -> LibraryWriteOutcome {
        guard !refuseWriteIfNotReady() else { return .refused }
        guard !library.unreadable.groups.contains(group.id) else {
            logUnreadableIdRefusal()
            return .refused
        }
        guard let updated = ConnectionLibraryEditing.addingGroup(group, to: groups) else { return .invalidPlacement }
        persist(groups: updated)
        syncCoordinator.markDirtyGroup(group.id)
        syncCoordinator.scheduleSyncAfterChange()
        return .applied
    }

    @discardableResult
    func addGroupToActiveProject(_ group: ConnectionGroup) -> LibraryWriteOutcome {
        var placed = group
        placed.projectId = activeProjectId
        return addGroup(placed)
    }

    @discardableResult
    func mutateGroup(_ id: UUID, _ mutate: (inout ConnectionGroup) -> Void) -> LibraryWriteOutcome {
        guard !refuseWriteIfNotReady() else { return .refused }
        guard groups.contains(where: { $0.id == id }) else { return .missing }
        guard let result = ConnectionLibraryEditing.mutatingGroup(id, in: groups, mutate) else {
            return .invalidPlacement
        }
        guard result.changed else { return .unchanged }
        persist(groups: result.groups)
        publishLibrary()
        syncCoordinator.markDirtyGroup(id)
        syncCoordinator.scheduleSyncAfterChange()
        return .applied
    }

    func reorderGroups(_ orderedIds: [UUID]) {
        guard !refuseWriteIfNotReady() else { return }
        let result = ConnectionLibraryEditing.reorderingGroups(orderedIds, in: groups)
        guard !result.changed.isEmpty else { return }
        persist(groups: result.groups)
        for id in result.changed {
            syncCoordinator.markDirtyGroup(id)
        }
        syncCoordinator.scheduleSyncAfterChange()
    }

    func deleteGroup(_ groupId: UUID) {
        guard !refuseWriteIfNotReady() else { return }
        let change = ConnectionLibraryEditing.deletingGroup(groupId, groups: groups, connections: connections)
        guard !change.removedGroupIds.isEmpty else { return }
        persist(groups: change.groups)
        persist(connections: change.connections)
        publishLibrary()

        for id in change.changedConnectionIds where syncsConnection(id) {
            syncCoordinator.markDirty(id)
        }
        for id in change.changedGroupIds {
            syncCoordinator.markDirtyGroup(id)
        }
        for id in change.removedGroupIds {
            syncCoordinator.markDeletedGroup(id)
        }
        syncCoordinator.scheduleSyncAfterChange()
    }

    // MARK: - Tags

    @discardableResult
    func addTag(_ tag: ConnectionTag) -> LibraryWriteOutcome {
        guard !refuseWriteIfNotReady() else { return .refused }
        guard !library.unreadable.tags.contains(tag.id) else {
            logUnreadableIdRefusal()
            return .refused
        }
        var updated = tags
        updated.append(tag)
        persist(tags: updated)
        syncCoordinator.markDirtyTag(tag.id)
        syncCoordinator.scheduleSyncAfterChange()
        return .applied
    }

    @discardableResult
    func mutateTag(_ id: UUID, _ mutate: (inout ConnectionTag) -> Void) -> LibraryWriteOutcome {
        guard !refuseWriteIfNotReady() else { return .refused }
        guard let result = ConnectionLibraryEditing.mutatingTag(id, in: tags, mutate) else { return .missing }
        guard result.changed else { return .unchanged }
        persist(tags: result.tags)
        syncCoordinator.markDirtyTag(id)
        syncCoordinator.scheduleSyncAfterChange()
        return .applied
    }

    @discardableResult
    func deleteTag(_ tagId: UUID) -> Bool {
        guard !refuseWriteIfNotReady() else { return false }
        guard let change = ConnectionLibraryEditing.deletingTag(tagId, tags: tags, connections: connections) else {
            return false
        }
        persist(connections: change.connections)
        persist(tags: change.tags)
        publishLibrary()

        for id in change.changedConnectionIds where syncsConnection(id) {
            syncCoordinator.markDirty(id)
        }
        syncCoordinator.markDeletedTag(change.removedTagId)
        syncCoordinator.scheduleSyncAfterChange()
        return true
    }

    // MARK: - First Run

    var currentAppVersion: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
    }

    func claimLaunchPresentation(for sceneId: UUID) -> LaunchPresentation {
        guard !TestRuntime.isActive else { return .none }
        guard automaticPresentationOwner == nil || automaticPresentationOwner == sceneId else { return .none }
        let presentation = planLaunch(version: currentAppVersion)
        guard presentation != .none else { return .none }
        automaticPresentationOwner = sceneId
        return presentation
    }

    // Records the launch as it plans it: the version, and the origin as seen when connections leave it out.
    func planLaunch(version: String) -> LaunchPresentation {
        let plan = FirstRunPlan(
            hasSeenOrigin: onboarding.hasSeenOrigin,
            hasConnections: loadedConnectionIds.map { !$0.isEmpty },
            syncChoice: onboarding.syncChoice,
            usageDataChoice: onboarding.usageDataChoice,
            iCloudSyncAllowed: !onboarding.managed.locksICloudSync,
            usageDataAllowed: onboarding.managed.allowsUsageData,
            lastSeenVersion: onboarding.lastSeenVersion,
            currentVersion: version,
            hasHighlightsForCurrentVersion: FeatureHighlights.release(version) != nil
        )
        if plan.leavesOutOriginForConnections {
            onboarding.markOriginSeen()
        }
        onboarding.recordLaunch(version: version)
        return plan.presentation
    }

    func releaseLaunchPresentation(for sceneId: UUID) {
        guard automaticPresentationOwner == sceneId else { return }
        automaticPresentationOwner = nil
    }

    func finishFirstRun(pages: [FirstRunPage]) {
        if pages.contains(.origin) {
            onboarding.markOriginSeen()
        }
        if pages.contains(.iCloud), onboarding.syncChoice == nil {
            setCloudSyncEnabled(false)
        }
        if pages.contains(.usageData), onboarding.usageDataChoice == nil {
            setUsageDataEnabled(false)
        }
    }

    func setCloudSyncEnabled(_ enabled: Bool) {
        onboarding.setSyncChoice(enabled)
        syncCoordinator.setEnabled(enabled)
    }

    func setUsageDataEnabled(_ enabled: Bool) {
        onboarding.setUsageDataChoice(enabled)
    }

    // ADR 0055: iCloud sync stops at once when the organization takes it away, with no last pass, starts when it
    // forces it, and comes back to the person's own choice when it lets go.
    func refreshManagedConfiguration() {
        let wasEnabled = onboarding.isCloudSyncEnabled
        onboarding.refreshManagedConfiguration()
        account.apply(onboarding.managed)
        let enabled = onboarding.isCloudSyncEnabled
        guard enabled != wasEnabled else { return }
        syncCoordinator.setEnabled(enabled)
    }

    // An MDM's new values post a defaults change, as any write to the domain does (Apple's managed app configuration).
    private func observeManagedConfiguration() {
        Task { [weak self] in
            for await _ in NotificationCenter.default.notifications(named: UserDefaults.didChangeNotification) {
                self?.refreshManagedConfiguration()
            }
        }
    }

    // MARK: - Sample Database

    func openSampleDatabase() throws -> UUID {
        try sampleInstaller.installIfNeeded()
        if let existing = connections.first(where: \.isSample) {
            return existing.id
        }
        let sample = DatabaseConnection(
            name: SampleDatabaseInstaller.connectionName,
            type: .sqlite,
            host: "",
            port: 0,
            database: SampleDatabaseInstaller.fileName,
            color: .green,
            isSample: true
        )
        guard addConnection(sample) else { throw SampleDatabaseError.libraryUnavailable }
        return sample.id
    }

    func resetSampleDatabase() async throws {
        let sampleIds = connections.filter(\.isSample).map(\.id)
        for id in sampleIds {
            await connectionManager.disconnect(id)
        }
        try sampleInstaller.reset()
        sampleResetRevision += 1
    }

    // MARK: - Helpers

    func group(for id: UUID?) -> ConnectionGroup? {
        guard let id else { return nil }
        return groups.first { $0.id == id }
    }

    func tag(for id: UUID?) -> ConnectionTag? {
        guard let id else { return nil }
        return tags.first { $0.id == id }
    }
}

// MARK: - Persistence

nonisolated enum LibraryStorage {
    static var defaultDirectory: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
        return base.appendingPathComponent("TableProMobile", isDirectory: true)
    }
}

private enum LibraryPart {
    case connections
    case groups
    case tags
    case projects
}
