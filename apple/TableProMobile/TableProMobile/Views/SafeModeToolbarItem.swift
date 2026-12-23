import SwiftUI
import TableProModels
import TableProUIModels

struct SafeModeToolbarItem: ToolbarContent {
    let level: SafeModeLevel

    var body: some ToolbarContent {
        if let badge = SafeModeBadge(level: level, proof: .current) {
            ToolbarItem(placement: .topBarTrailing) {
                SafeModeBadgeButton(badge: badge, detail: level.presentation.detail)
            }
        }
    }
}

// Neutral, as the state is no warning. A bar shows the symbol alone, so a tap says what it means.
private struct SafeModeBadgeButton: View {
    let badge: SafeModeBadge
    let detail: String

    @State private var showsExplanation = false

    var body: some View {
        Button {
            showsExplanation = true
        } label: {
            Label(badge.title, systemImage: badge.symbolName)
        }
        .tint(.primary)
        .accessibilityLabel(Text("Safe Mode"))
        .accessibilityValue(Text(verbatim: badge.title))
        .popover(isPresented: $showsExplanation) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Safe Mode")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                Text(verbatim: badge.title)
                    .font(.headline)
                Text(verbatim: detail)
                    .font(.subheadline)
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(width: 280, alignment: .leading)
            .padding()
            .presentationCompactAdaptation(.popover)
        }
    }
}
