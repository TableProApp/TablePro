import Combine
import SwiftUI
import TableProPluginKit

struct UsersRolesTabView: View {
    @ObservedObject var viewModel: UsersRolesViewModel
    let coordinator: MainContentCoordinator?
    let tabID: UUID

    @State private var actions = UsersRolesActionHandler()

    var body: some View {
        ToolScaffold(
            refresh: ToolRefresh(
                isRefreshing: viewModel.isLoading,
                lastUpdated: viewModel.lastLoadedAt,
                identifier: "usersroles-refresh"
            ) {
                Task { await viewModel.load(forceReload: true) }
            }
        ) {
            UsersRolesPaneControls(viewModel: viewModel)
        } content: {
            VStack(spacing: 0) {
                if let error = viewModel.refreshError {
                    NoticeBar(
                        severity: .error,
                        message: String(localized: "Couldn't Refresh Users and Roles"),
                        detail: error,
                        actions: [
                            PaneAction(String(localized: "Try Again"), identifier: "usersroles-refresh-retry") {
                                Task { await viewModel.load(forceReload: true) }
                            },
                        ]
                    )
                    .accessibilityIdentifier("usersroles-refresh-error")
                    Divider()
                }
                AutosavingSplitView(
                    autosaveName: "com.TablePro.usersRoles.mainSplit",
                    primaryMinimum: UsersRolesLayoutMetrics.principalListMinimumWidth,
                    primaryMaximum: UsersRolesLayoutMetrics.principalListMaximumWidth,
                    secondaryMinimum: UsersRolesLayoutMetrics.principalDetailMinimumWidth,
                    collapsesPrimaryWhenTight: true
                ) {
                    PrincipalListPane(viewModel: viewModel, onDrop: confirmDrop)
                } secondary: {
                    PrincipalDetailPane(viewModel: viewModel)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                if viewModel.hasChanges {
                    Divider()
                    PendingChangesBar(
                        summary: viewModel.changeManager.changeSummary,
                        isCommitting: viewModel.isPreparingReview,
                        onDiscard: { viewModel.discardChanges() },
                        onCommit: { requestApply() }
                    )
                }
            }
        }
        .task {
            await viewModel.load()
            // A tab already loaded skips the load, and a request made while it was off screen waits for this.
            viewModel.revealRequestedPrincipal()
        }
        .onReceive(AppCommands.shared.refreshPrincipals) { connectionId in
            guard connectionId == viewModel.connectionId else { return }
            Task { await viewModel.load(forceReload: true) }
        }
        .onReceive(UsersRolesRevealRequests.shared.posted) { connectionId in
            guard connectionId == viewModel.connectionId else { return }
            viewModel.revealRequestedPrincipal()
        }
        .sheet(item: $viewModel.activeSheet) { sheet in
            sheetContent(sheet)
        }
        .alert(
            String(localized: "Couldn't Complete the Action"),
            isPresented: actionErrorBinding,
            presenting: viewModel.actionError
        ) { _ in
            Button(String(localized: "OK"), role: .cancel) { viewModel.actionError = nil }
        } message: { message in
            Text(verbatim: RevealedText(message).plainText)
        }
        .onAppear { install() }
        .onDisappear { teardown() }
        .onChange(of: viewModel.changeCount) { _ in
            publishChangeState()
        }
    }

    @ViewBuilder
    private func sheetContent(_ sheet: UsersRolesViewModel.ActiveSheet) -> some View {
        switch sheet {
        case .create:
            CreatePrincipalSheet(viewModel: viewModel)

        case .createRole:
            CreatePrincipalSheet(viewModel: viewModel, startsAsRole: true)

        case let .changePassword(ref):
            ChangePasswordSheet(viewModel: viewModel, principal: ref)

        case let .drop(prompt):
            DropPrincipalSheet(viewModel: viewModel, prompt: prompt)

        case let .roleMembership(ref):
            RoleMembershipSheet(viewModel: viewModel, principal: ref)

        case let .copyPrivileges(ref):
            CopyPrivilegesSheet(viewModel: viewModel, target: ref)

        case .review:
            SQLReviewSheet(
                isPresented: reviewBinding,
                statements: viewModel.previewSQL,
                databaseType: viewModel.databaseType,
                subtitle: viewModel.openInEditorPasswordNotice,
                warning: viewModel.reviewWarning,
                failure: viewModel.applyFailure,
                primaryAction: SQLReviewSheet.PrimaryAction(
                    title: String(localized: "Save Changes"),
                    isDestructive: viewModel.hasDestructiveStatements
                ) {
                    await viewModel.executePendingChanges()
                },
                onOpenInEditor: {
                    coordinator?.loadQueryIntoEditor(viewModel.editorScript.text)
                    viewModel.activeSheet = nil
                }
            )

        case let .issuedSecrets(secrets, failure):
            IssuedSecretsSheet(secrets: secrets, failure: failure) { viewModel.activeSheet = nil }
        }
    }

    private var reviewBinding: Binding<Bool> {
        Binding(
            get: { viewModel.isReviewOpen },
            set: { if !$0, viewModel.isReviewOpen { viewModel.activeSheet = nil } }
        )
    }

    private var actionErrorBinding: Binding<Bool> {
        Binding(
            get: { viewModel.actionError != nil },
            set: { if !$0 { viewModel.actionError = nil } }
        )
    }

    private func requestApply() {
        Task { await viewModel.requestApply() }
    }

    private func install() {
        actions.hasChanges = { viewModel.hasChanges }
        actions.canDropSelection = { !viewModel.selectedRefs.isEmpty && viewModel.canStartDrop }
        actions.canUndo = { viewModel.canUndo }
        actions.canRedo = { viewModel.canRedo }
        actions.undoMenuTitle = { viewModel.undoMenuTitle }
        actions.redoMenuTitle = { viewModel.redoMenuTitle }
        actions.undo = { viewModel.undo() }
        actions.redo = { viewModel.redo() }
        actions.addPrincipal = {
            guard !viewModel.showsIssuedSecrets else { return }
            viewModel.activeSheet = .create
        }
        actions.dropSelected = { confirmDrop(viewModel.selectedRefs) }
        actions.discard = { viewModel.discardChanges() }
        actions.reviewAndApply = { requestApply() }
        actions.previewSQL = { requestApply() }
        actions.refresh = {
            Task { await viewModel.load(forceReload: true) }
        }
        coordinator?.usersRolesActions = actions
        publishChangeState()
    }

    // Clears only the toolbar flag: the cached view model keeps staged principals, so the tab record must not read clean.
    private func publishChangeState() {
        guard let coordinator else { return }
        coordinator.toolbarState.hasPrincipalChanges = viewModel.hasChanges
        if viewModel.hasChanges {
            coordinator.tabsWithStagedPrincipals.insert(tabID)
        } else {
            coordinator.tabsWithStagedPrincipals.remove(tabID)
        }
    }

    // A principal that exists only as a staged create is unstaged without asking: nothing on the server changes.
    private func confirmDrop(_ refs: Set<PluginPrincipalRef>) {
        let existing = viewModel.principalRows.filter { refs.contains($0.ref) && $0.stage != .created }
        guard !existing.isEmpty else {
            Task { await viewModel.requestDrop(refs) }
            return
        }
        let title: String
        if existing.count == 1, let row = existing.first {
            title = String(
                format: row.info.isRole ? String(localized: "Drop Role “%@”?") : String(localized: "Drop User “%@”?"),
                row.ref.displayName
            )
        } else {
            title = String(format: String(localized: "Drop %lld Users and Roles?"), Int64(existing.count))
        }
        let viewModel = viewModel
        Task { @MainActor in
            let confirmed = await AlertHelper.confirm(
                title: title,
                message: String(localized: "The drop happens when you save changes."),
                confirmButton: String(localized: "Drop"),
                window: coordinator?.contentWindow
            )
            guard confirmed else { return }
            await viewModel.requestDrop(refs)
        }
    }

    private func teardown() {
        guard coordinator?.usersRolesActions === actions else { return }
        coordinator?.usersRolesActions = nil
        coordinator?.toolbarState.hasPrincipalChanges = false
    }
}
