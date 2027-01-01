import SwiftUI
import TableProImport
import TableProUIModels
import UniformTypeIdentifiers

internal struct WelcomePresentations: ViewModifier {
    @ObservedObject var vm: WelcomeViewModel
    let onSheetDismiss: () -> Void

    func body(content: Content) -> some View {
        content
            .modifier(WelcomeDeletionAlerts(vm: vm))
            .sheet(item: $vm.activeSheet, onDismiss: {
                vm.importSheetDidDismiss()
                onSheetDismiss()
                WindowOpener.shared.openStagedConnectionForm()
            }) { sheet in
                activeSheetContent(sheet)
            }
            .onChange(of: vm.pendingExport?.id) { _ in
                guard let request = vm.pendingExport else { return }
                vm.pendingExport = nil
                Task { await ConnectionExportFlow.run(request.connections, in: NSApp.keyWindow) }
            }
            .sheet(item: $vm.pluginDiagnostic) { item in
                PluginDiagnosticSheet(item: item) {
                    vm.pluginDiagnostic = nil
                }
            }
            .modifier(WelcomeLibraryAlerts(vm: vm))
            .messageAlert(Binding(
                get: { vm.showConnectionError ? WelcomeAlerts.connectionFailure(vm) : nil },
                set: { if $0 == nil { vm.dismissConnectionError() } }
            ))
            .fileImporter(
                isPresented: $vm.showImportFilePanel,
                allowedContentTypes: [.tableproConnectionShare],
                allowsMultipleSelection: false
            ) { result in
                if case .success(let urls) = result, let url = urls.first {
                    vm.activeSheet = .importFile(url)
                }
            }
            .messageAlert($vm.importOutcome) { outcome in
                let result = ImportOutcomeMessage(outcome)
                return .acknowledgement(result.title, message: result.message)
            }
    }

    @ViewBuilder
    private func activeSheetContent(_ sheet: WelcomeActiveSheet) -> some View {
        switch sheet {
        case .newGroup(let request):
            GroupEditorSheet(mode: .create(parentId: request.parentId), groups: vm.scopedGroups) { draft in
                try vm.createGroup(
                    name: draft.name,
                    color: draft.color,
                    iconName: draft.iconName,
                    parentId: draft.parentId,
                    moving: request.movingConnectionIds
                )
            }
        case .editGroup(let group):
            GroupEditorSheet(mode: .edit(group), groups: vm.groupChoices(editing: group)) { draft in
                try vm.saveGroup(id: group.id, from: ConnectionGroupFields(group), to: draft)
            }
        case .importFile(let url):
            ConnectionImportSheet(fileURL: url, onCancel: { vm.activeSheet = nil }) { vm.finishImport($0, from: .fileOrLink) }
        case .importFromApp:
            ImportFromAppSheet(onCancel: { vm.activeSheet = nil }, onDone: { vm.finishImport($0, from: $1) })
        case .importFromAWS:
            ImportFromAWSSheet(onCancel: { vm.activeSheet = nil }) { vm.finishImport($0, from: .ownMachineOrAccount) }
        case .projectFolderScan(let url):
            ProjectFolderScanSheet(
                rootURL: url,
                onSelect: { parsed in
                    vm.activeSheet = nil
                    WindowOpener.shared.stageConnectionFormDraft(parsedURL: parsed)
                },
                onChooseAnotherFolder: {
                    vm.activeSheet = nil
                    vm.openProjectFolder()
                }
            )
        case .deeplinkImport(let bundle):
            DeeplinkImportSheet(bundle: bundle, onCancel: { vm.activeSheet = nil }) { vm.finishImport($0, from: .fileOrLink) }
        case .teamLibraryConflicts:
            TeamLibraryFieldConflictSheet(model: TeamLibrary.shared.conflicts)
        case .itemHistory(let target):
            ItemHistorySheet(target: target)
        case .newProject:
            ProjectNameSheet { name in
                try vm.createProject(name: name)
            }
        case .manageProjects:
            ManageProjectsSheet(storage: vm.projectStorage, appEvents: vm.services.appEvents)
        }
    }
}

private struct WelcomeDeletionAlerts: ViewModifier {
    @ObservedObject var vm: WelcomeViewModel

    func body(content: Content) -> some View {
        content
            .messageAlert(isPresented: $vm.showDeleteConfirmation) {
                WelcomeAlerts.deleteConnections(vm)
            }
            .messageAlert(isPresented: $vm.showExcludeFromSyncConfirmation) {
                WelcomeAlerts.excludeFromSync(vm)
            }
    }
}

private struct WelcomeLibraryAlerts: ViewModifier {
    @ObservedObject var vm: WelcomeViewModel

    func body(content: Content) -> some View {
        content
            .messageAlert(Binding(
                get: { vm.showDeleteGroupConfirmation ? vm.groupToDelete.map { WelcomeAlerts.deleteGroup($0, vm) } : nil },
                set: { if $0 == nil { vm.showDeleteGroupConfirmation = false } }
            ))
            .errorAlert($vm.libraryErrorMessage) { message in
                ErrorPresentation(title: String(localized: "Couldn't Save the Change"), message: message)
            }
    }
}
