import SwiftUI

struct MediumWidgetView: View {
    let connections: [WidgetConnectionItem]

    private var displayedConnections: [WidgetConnectionItem] {
        Array(connections.prefix(4))
    }

    private let columns = [
        GridItem(.flexible(), spacing: 8),
        GridItem(.flexible(), spacing: 8)
    ]

    var body: some View {
        if connections.isEmpty {
            VStack(spacing: 8) {
                Image(systemName: "server.rack")
                    .font(.title2)
                    .foregroundStyle(.secondary)
                Text("Add a connection in TablePro")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            LazyVGrid(columns: columns, spacing: 8) {
                ForEach(displayedConnections) { connection in
                    if let url = URL(string: "tablepro://connect/\(connection.id.uuidString)") {
                        Link(destination: url) {
                            HStack(spacing: 8) {
                                DatabaseTypeStyle.iconImage(for: connection.glyph, size: 16)
                                    .foregroundStyle(DatabaseTypeStyle.iconColor(for: connection.type))
                                    .frame(width: 24, height: 24)

                                Text(connection.name)
                                    .font(.subheadline)
                                    .foregroundStyle(.primary)
                                    .lineLimit(1)

                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, 10)
                            .padding(.vertical, 8)
                            // Concentric with the widget's own corners, wherever the tile sits in the grid.
                            .background(.fill.quaternary, in: ContainerRelativeShape())
                        }
                    }
                }
            }
        }
    }
}
