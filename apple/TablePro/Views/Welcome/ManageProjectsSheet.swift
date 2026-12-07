//
//  ManageProjectsSheet.swift
//  TablePro
//

import AppKit
import SwiftUI

internal struct ManageProjectsSheet: View {
    @Environment(\.dismiss) private var dismiss
    @StateObject private var model: ManageProjectsViewModel
    @State private var renaming: ProjectRenameSession?
    @FocusState private var isRenameFieldFocused: Bool

    private static let minimumListHeight: CGFloat = 160
    private static let idealListHeight: CGFloat = 240

    internal init(storage: ProjectStorage, appEvents: AppEvents) {
        _model = StateObject(wrappedValue: ManageProjectsViewModel(storage: storage, appEvents: appEvents))
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Projects"),
            lead: String(localized: "A project shows only its own connections in the list, in search and in history.")
        ) {
            VStack(alignment: .leading) {
                list
                if let errorMessage = model.errorMessage {
                    NoticeLabel(errorMessage, severity: .error)
                        .font(.callout)
                }
            }
        } actions: {
            // While a name is being typed, Return commits it rather than closing the sheet.
            Button(String(localized: "Done"), action: close)
                .keyboardShortcut(for: DialogFooterKeys(primaryTakesReturn: renaming == nil).primary)
                .primaryActionStyle()
                .accessibilityIdentifier("manage-projects-done")
        }
        .fittedSheet(minWidth: 380, idealWidth: 440)
        .onExitCommand(perform: cancel)
        .onChange(of: model.projects) { projects in
            if let renaming, !projects.contains(where: { $0.id == renaming.projectId }) {
                endRename()
            }
        }
        .alert(
            String(format: String(localized: "Delete “%@”?"), model.projectPendingDeletion?.name ?? ""),
            isPresented: Binding(
                get: { model.projectPendingDeletion != nil },
                set: { if !$0 { model.projectPendingDeletion = nil } }
            )
        ) {
            Button(String(localized: "Delete"), role: .destructive) {
                model.confirmDelete()
            }
            Button(String(localized: "Cancel"), role: .cancel) {
                model.projectPendingDeletion = nil
            }
        } message: {
            Text("Its connections are kept and move to All Connections.")
        }
    }

    private var list: some View {
        BorderedList {
            projectList
        } emptyState: {
            emptyState
        } bar: {
            bar
        }
        .frame(minHeight: Self.minimumListHeight, idealHeight: Self.idealListHeight)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(String(localized: "Projects"))
        .accessibilityIdentifier("manage-projects-list")
    }

    private var projectList: some View {
        List(selection: $model.selection) {
            ForEach(model.projects) { project in
                row(project)
                    .tag(project.id)
            }
            .onMove { source, destination in
                model.move(fromOffsets: source, toOffset: destination)
            }
        }
        .contextMenu(forSelectionType: UUID.self) { ids in
            menu(for: ids)
        } primaryAction: { ids in
            if let id = ids.first {
                beginRename(id)
            }
        }
        .onDeleteCommand(perform: requestDeleteSelection)
    }

    @ViewBuilder
    private func row(_ project: ConnectionProject) -> some View {
        if renaming?.projectId == project.id {
            TextField(String(localized: "Project name"), text: renameText)
                .labelsHidden()
                .focused($isRenameFieldFocused)
                .onSubmit { commitRename() }
                .onAppear { isRenameFieldFocused = true }
                .onChange(of: isRenameFieldFocused) { isFocused in
                    if !isFocused { commitRename() }
                }
                .accessibilityIdentifier("manage-projects-rename-field")
        } else {
            Text(project.name)
                .lineLimit(1)
                .accessibilityActions {
                    Button(String(localized: "Rename")) { beginRename(project.id) }
                    Button(String(localized: "Delete Project…")) { requestDelete(project.id) }
                }
        }
    }

    private var renameText: Binding<String> {
        Binding(
            get: { renaming?.text ?? "" },
            set: { renaming?.text = $0 }
        )
    }

    @ViewBuilder
    private var emptyState: some View {
        if model.projects.isEmpty {
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Projects"),
                message: String(localized: "Click + to add a project."),
                systemImage: "square.stack.3d.up"
            )))
        }
    }

    private var bar: some View {
        SettingsListBar(
            addLabel: String(localized: "New Project"),
            removeLabel: String(localized: "Delete Project…"),
            canRemove: model.selectedProject != nil,
            addIdentifier: "manage-projects-add",
            removeIdentifier: "manage-projects-remove",
            onAdd: addProject,
            onRemove: requestDeleteSelection,
            actionsLabel: String(localized: "Project Actions"),
            actionsIdentifier: "manage-projects-actions",
            actions: {
                Button(String(localized: "Rename")) {
                    if let id = model.selection {
                        beginRename(id)
                    }
                }
                .disabled(model.selectedProject == nil)
                Divider()
                Button(String(localized: "Delete Project…"), role: .destructive, action: requestDeleteSelection)
                    .disabled(model.selectedProject == nil)
            }
        )
    }

    // A context menu acts on the row under the pointer, which is not always the selected one.
    @ViewBuilder
    private func menu(for ids: Set<UUID>) -> some View {
        if let id = ids.first {
            Button(String(localized: "Rename")) {
                beginRename(id)
            }
            Divider()
            Button(String(localized: "Delete Project…"), role: .destructive) {
                requestDelete(id)
            }
        } else {
            Button(String(localized: "New Project"), action: addProject)
        }
    }

    // Made with a free name and opened for renaming, as Finder does with a new folder.
    private func addProject() {
        guard commitRename(), let id = model.addProject() else { return }
        beginRename(id)
    }

    private func beginRename(_ id: UUID) {
        guard commitRename(), let project = model.projects.first(where: { $0.id == id }) else { return }
        model.selection = id
        model.errorMessage = nil
        renaming = ProjectRenameSession(project: project)
    }

    // A refused name keeps the field open with the reason, as Finder refuses one.
    @discardableResult
    private func commitRename() -> Bool {
        guard let renaming else { return true }
        guard renaming.commit(in: model) else {
            NSSound.beep()
            isRenameFieldFocused = true
            return false
        }
        endRename()
        return true
    }

    private func endRename() {
        renaming = nil
        isRenameFieldFocused = false
    }

    private func requestDeleteSelection() {
        guard commitRename() else { return }
        model.requestDeleteSelection()
    }

    private func requestDelete(_ id: UUID) {
        guard commitRename() else { return }
        model.projectPendingDeletion = model.projects.first { $0.id == id }
    }

    private func close() {
        guard commitRename() else { return }
        dismiss()
    }

    // Escape leaves a rename the way Finder does, and closes the sheet otherwise.
    private func cancel() {
        if renaming != nil {
            endRename()
        } else {
            dismiss()
        }
    }
}
