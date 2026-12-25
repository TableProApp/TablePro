import SwiftUI

// Shared by the title menu and an empty Objects list, so both offer the same choice under the same rule.
struct DatabasePicker: View {
    let coordinator: ConnectionCoordinator
    let select: (String) -> Void

    var body: some View {
        Picker(selection: Binding(get: { coordinator.activeDatabase }, set: select)) {
            ForEach(coordinator.databases, id: \.self) { database in
                Text(verbatim: database).tag(database)
            }
        } label: {
            Label("Database", systemImage: "cylinder.split.1x2")
        }
        .disabled(coordinator.isSwitching || coordinator.isLost || coordinator.anotherWindowHoldsEditor)
    }
}

struct SchemaPicker: View {
    let coordinator: ConnectionCoordinator

    var body: some View {
        Picker(selection: Binding(
            get: { coordinator.activeSchema },
            set: { schema in Task { await coordinator.switchSchema(to: schema) } }
        )) {
            ForEach(coordinator.schemas, id: \.self) { schema in
                Text(verbatim: schema).tag(schema)
            }
        } label: {
            Label("Schema", systemImage: "square.3.layers.3d")
        }
        .disabled(coordinator.isSwitching || coordinator.isLost)
    }
}
