import SwiftUI
import TableProModels

struct TagRow: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    let tag: ConnectionTag
    let connectionCount: Int

    private var textLayout: AnyLayout {
        dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(spacing: 12))
    }

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: "tag.fill")
                .foregroundStyle(ConnectionColorPicker.swiftUIColor(for: tag.color))
                .accessibilityHidden(true)

            textLayout {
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
    }

    nonisolated static func usage(connectionCount: Int) -> String {
        connectionCount == 1
            ? String(localized: "1 connection")
            : String(format: String(localized: "%d connections"), connectionCount)
    }
}
