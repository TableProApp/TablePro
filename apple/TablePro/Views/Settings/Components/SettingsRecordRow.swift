import SwiftUI

struct SettingsRecordRow<Trailing: View>: View {
    private let title: String
    private let subtitle: String?
    private let value: String?
    private let trailing: Trailing

    init(
        title: String,
        subtitle: String? = nil,
        value: String? = nil,
        @ViewBuilder trailing: () -> Trailing = { EmptyView() }
    ) {
        self.title = title
        self.subtitle = subtitle
        self.value = value
        self.trailing = trailing()
    }

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: title)
                    .lineLimit(1)
                if let subtitle {
                    Text(verbatim: subtitle)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            .accessibilityElement(children: .combine)

            Spacer(minLength: 8)

            if let value {
                Text(verbatim: value)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }

            trailing
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .contain)
    }
}
