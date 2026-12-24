import CoreSpotlight
import SwiftUI
import TableProDatabase
import TableProModels

struct SceneRootView: View {
    @Environment(AppState.self) private var appState
    @Environment(AppLockState.self) private var lockState
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @EnvironmentObject private var sceneDelegate: TableProSceneDelegate
    @State private var coordinatorStore: ConnectionCoordinatorStore
    @State private var presenter: ScenePresenter
    @State private var menuState = SceneMenuState()

    // The restore binding's getter runs before any .task, so the launch hold comes through init, not the environment.
    init(connectionManager: ConnectionManager, isLockedAtLaunch: Bool) {
        _coordinatorStore = State(
            initialValue: ConnectionCoordinatorStore(connectionManager: connectionManager)
        )
        _presenter = State(initialValue: ScenePresenter(isLockedAtLaunch: isLockedAtLaunch))
    }

    // Behind the lock or a scene sheet, such as a connection form with edits, the menu bar acts on nothing, as a Mac
    // menu does under a sheet.
    private var menuIsLive: Bool {
        !lockState.isLocked && presenter.sheet == nil
    }

    // A row with unsaved edits holds the window, so Find waits too.
    private var findAction: FindMenuAction? {
        guard menuIsLive, !presenter.isHeldByEditor else { return nil }
        return menuState.find(
            columnInUse: presenter.compactColumn,
            visibility: presenter.columnVisibility,
            isCollapsed: horizontalSizeClass == .compact
        )
    }

    var body: some View {
        ConnectionListView()
            .environment(coordinatorStore)
            .environment(presenter)
            .environment(menuState)
            .focusedSceneValue(\.queryEditorActions, menuIsLive ? menuState.queryEditor : nil)
            .focusedSceneValue(\.connectionNavigatorActions, menuIsLive ? menuState.navigators : nil)
            .focusedSceneValue(\.tableMenuActions, menuIsLive ? menuState.table : nil)
            .focusedSceneValue(\.libraryMenuActions, menuIsLive ? menuState.library : nil)
            .focusedSceneValue(\.findMenuAction, findAction)
            .onChange(of: ConnectionRecords(records: appState.connections)) { previous, current in
                coordinatorStore.reconcile(from: previous.records, to: current.records)
            }
            .onChange(of: appState.redialRequests) { previous, current in
                coordinatorStore.redial(from: previous, to: current)
            }
            .onChange(of: horizontalSizeClass, initial: true) { _, widthClass in
                presenter.isCollapsed = widthClass == .compact
            }
            .onChange(of: presenter.isHeldByEditor, initial: true) { _, isHeld in
                coordinatorStore.holdRebuilds(isHeld)
            }
            .onChange(of: appState.sampleResetRevision) { _, _ in
                for sample in appState.connections where sample.isSample {
                    coordinatorStore.invalidate(sample.id, droppingSession: false)
                }
            }
            .onOpenURL { url in
                guard let intent = SceneIntent.parse(url: url) else { return }
                presenter.receive(intent)
            }
            .onContinueUserActivity(CSSearchableItemActionType, perform: receive)
            .onContinueUserActivity(SceneIntent.viewConnectionActivity, perform: receive)
            .onContinueUserActivity(SceneIntent.viewTableActivity, perform: receive)
            .onAppear {
                sceneDelegate.onDisconnect = { [presenter, appState, coordinatorStore] in
                    presenter.releaseLaunchClaim(appState: appState)
                    coordinatorStore.retireAll()
                }
                updateLockCover()
            }
            .onChange(of: sceneTitle, initial: true) { _, title in sceneDelegate.setTitle(title) }
            .onChange(of: lockState.isLocked) { _, _ in
                updateLockCover()
            }
            .onChange(of: scenePhase) { _, _ in
                updateLockCover()
            }
    }

    private func receive(_ activity: NSUserActivity) {
        guard let intent = SceneIntent.parse(activityType: activity.activityType, userInfo: activity.userInfo) else {
            return
        }
        presenter.receive(intent)
    }

    private func updateLockCover() {
        guard !TestRuntime.isActive else { return }
        sceneDelegate.showCover(lockCoverMode, lockState: lockState)
    }

    // The app switcher shows it, so it goes where the content goes when the lock covers the window.
    private var sceneTitle: String {
        lockCoverMode == nil ? presenter.windowTitle ?? "" : ""
    }

    private var lockCoverMode: LockCoverMode? {
        if lockState.isLocked {
            return .locked
        }
        guard scenePhase != .active, lockState.isLockEnabled, lockState.biometry != .unavailable else {
            return nil
        }
        return .obscured
    }
}
