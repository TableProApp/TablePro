import SwiftUI
import TableProModels

// A file opened from another app while no connection is open: the person picks where it goes, and that connection
// opens with the import sheet over it.
struct DataImportConnectionChooser: View {
    let fileURL: URL
    let objects: SceneObjects
    let choose: (UUID) -> Void

    @State private var isAddingConnection = false
    @Environment(AppState.self) private var appState
    @Environment(\.dismiss) private var dismiss

    init(fileURL: URL, objects: SceneObjects, choose: @escaping (UUID) -> Void) {
        self.fileURL = fileURL
        self.objects = objects
        self.choose = choose
    }

    var body: some View {
        let connections = ConnectionListSelection.openable(in: appState.scopedConnections)
        NavigationStack {
            Group {
                if connections.isEmpty {
                    ContentUnavailableView {
                        Label("No Connections", systemImage: "cylinder.split.1x2")
                    } description: {
                        Text("Add a connection to import this file into.")
                    } actions: {
                        Button("New Connection") { isAddingConnection = true }
                            .buttonStyle(.borderedProminent)
                            .disabled(!appState.isLibraryWritable)
                    }
                } else {
                    List {
                        Section {
                            ForEach(connections) { connection in
                                Button {
                                    choose(connection.id)
                                } label: {
                                    HStack(spacing: 12) {
                                        DatabaseIconView(type: connection.type, size: 22)
                                            .frame(width: 28)
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(verbatim: connection.name.isEmpty ? connection.host : connection.name)
                                                .foregroundStyle(.primary)
                                            Text(verbatim: connection.type.mobileDisplayName)
                                                .font(.caption)
                                                .foregroundStyle(.secondary)
                                        }
                                    }
                                }
                                .tint(.primary)
                            }
                        } header: {
                            Text(verbatim: fileURL.lastPathComponent)
                                .textCase(nil)
                        }
                    }
                }
            }
            .navigationTitle(Text("Import Into"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    CancelButton {
                        discardInboxCopy()
                        dismiss()
                    }
                }
            }
            // The new connection joins the list here, so the file is still waiting for it.
            .sheet(isPresented: $isAddingConnection) {
                ConnectionFormSheet(connection: nil, objects: objects) { _ in
                    isAddingConnection = false
                }
            }
        }
    }

    // Another app's "Open in" leaves its copy in the app's own Inbox, which nothing else would empty.
    private func discardInboxCopy() {
        guard ImportFileStaging.isInInbox(fileURL) else { return }
        try? FileManager.default.removeItem(at: fileURL)
    }
}
