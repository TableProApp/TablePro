import SwiftUI
import TableProModels

struct TagRow: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    let tag: ConnectionTag
    let connectionCount: Int

    // Stacked at the largest sizes, so the name has the whole width and isn't cut off.
    private var layout: AnyLayout {
        dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(spacing: 12))
    }

    var body: some View {
        layout {
            Image(systemName: "tag.fill")
                .foregroundStyle(ConnectionColorPicker.swiftUIColor(for: tag.color))
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: tag.name)
                    .foregroundStyle(.primary)
                if tag.isPreset {
                    Text("Built-in")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Text(verbatim: Self.usage(connectionCount: connectionCount))
                .font(.subheadline)
                .foregroundStyle(.secondary)
        }
    }

    nonisolated static func usage(connectionCount: Int) -> String {
        connectionCount == 1
            ? String(localized: "1 connection")
            : String(format: String(localized: "%d connections"), connectionCount)
    }
}
