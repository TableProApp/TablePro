import SwiftUI
import TableProModels

struct TagManagementView: View {
    @Environment(AppState.self) private var appState
    @Environment(\.dismiss) private var dismiss
    @State private var editingTag: ConnectionTag?
    @State private var showingAddTag = false
    @State private var tagPendingDeletion: TagDeletionRequest?

    var body: some View {
        let usage = ConnectionLibraryEditing.tagUsageCounts(in: appState.connections)
        NavigationStack {
            List {
                ForEach(appState.tags) { tag in
                    let row = TagRow(tag: tag, connectionCount: usage[tag.id] ?? 0)
                    if tag.isPreset {
                        row.accessibilityElement(children: .combine)
                    } else {
                        editableRow(tag, row: row)
                    }
                }
            }
            .confirmationDialog(
                ConfirmationText.deleteTitle(tagPendingDeletion?.tag.name ?? ""),
                isPresented: deletionPresented,
                titleVisibility: .visible,
                presenting: tagPendingDeletion
            ) { request in
                Button(String(localized: "Delete"), role: .destructive) {
                    appState.deleteTag(request.tag.id)
                }
            } message: { request in
                Text(request.message)
            }
            .overlay {
                if appState.tags.isEmpty {
                    ContentUnavailableView {
                        Label("No Tags", systemImage: "tag")
                    } description: {
                        Text("Create a tag to organize your connections.")
                    } actions: {
                        Button("Create Tag") { showingAddTag = true }
                            .buttonStyle(.borderedProminent)
                    }
                }
            }
            .navigationTitle("Tags")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItemGroup(placement: .topBarTrailing) {
                    Button {
                        showingAddTag = true
                    } label: {
                        Label("Add Tag", systemImage: "plus")
                    }
                    CloseButton { dismiss() }
                }
            }
            .sheet(isPresented: $showingAddTag) {
                TagFormSheet()
            }
            .sheet(item: $editingTag) { tag in
                TagFormSheet(editing: tag)
            }
        }
    }

    private func editableRow(_ tag: ConnectionTag, row: TagRow) -> some View {
        Button {
            editingTag = tag
        } label: {
            row
        }
        .tint(.primary)
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            Button {
                requestDeletion(of: tag)
            } label: {
                Label("Delete", systemImage: "trash")
            }
            .tint(.red)
        }
        .contextMenu {
            Button {
                editingTag = tag
            } label: {
                Label("Edit Tag", systemImage: "pencil")
            }
            Divider()
            Button(role: .destructive) {
                requestDeletion(of: tag)
            } label: {
                Label("Delete Tag", systemImage: "trash")
            }
        }
        .accessibilityActions {
            Button("Delete Tag") { requestDeletion(of: tag) }
        }
    }

    private var deletionPresented: Binding<Bool> {
        Binding(
            get: { tagPendingDeletion != nil },
            set: { if !$0 { tagPendingDeletion = nil } }
        )
    }

    private func requestDeletion(of tag: ConnectionTag) {
        tagPendingDeletion = ConnectionLibraryEditing.tagDeletionRequest(
            tag.id,
            tags: appState.tags,
            connections: appState.connections
        )
    }
}
