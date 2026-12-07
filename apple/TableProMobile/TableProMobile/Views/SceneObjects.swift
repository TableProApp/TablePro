import SwiftUI
import TableProModels

// macOS 27 evaluates a presented root once without the presenter's environment (scripts/probes/check-presented-root-environment.sh).
struct SceneObjects {
    let appState: AppState
    let coordinatorStore: ConnectionCoordinatorStore
    let presenter: ScenePresenter
    let menuState: SceneMenuState?
}

extension View {
    func sceneObjects(_ objects: SceneObjects) -> some View {
        environment(objects.appState)
            .environment(objects.coordinatorStore)
            .environment(objects.presenter)
            .environment(objects.menuState)
    }
}

struct ConnectionInfoSheet: View {
    @Environment(\.dismiss) private var dismiss
    let coordinator: ConnectionCoordinator
    let objects: SceneObjects

    var body: some View {
        NavigationStack {
            ConnectionInfoView()
                .navigationTitle("Connection Info")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    if !coordinator.connection.isSample {
                        ToolbarItem(placement: .topBarLeading) {
                            Button("Edit") {
                                objects.presenter.present(.editConnection(coordinator.connection))
                            }
                        }
                    }
                    ToolbarItem(placement: .topBarTrailing) {
                        CloseButton { dismiss() }
                    }
                }
        }
        .environment(coordinator)
        .sceneObjects(objects)
    }
}

struct ConnectionFormSheet: View {
    let connection: DatabaseConnection?
    let objects: SceneObjects
    let onSaved: (UUID) -> Void

    var body: some View {
        ConnectionFormView(editing: connection, onSaved: onSaved)
            .sceneObjects(objects)
    }
}
