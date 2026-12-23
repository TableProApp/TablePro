import SwiftUI

struct OnboardingChoiceCard: View {
    let title: LocalizedStringResource
    let detail: LocalizedStringResource
    let systemImage: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            OnboardingChoiceCardLabel(title: title, detail: detail, systemImage: systemImage)
        }
        .buttonStyle(.bordered)
        .buttonBorderShape(.roundedRectangle)
        .controlSize(.large)
        .accessibilityLabel(Text(title))
        .accessibilityHint(Text(detail))
    }
}

private struct OnboardingChoiceCardLabel: View {
    let title: LocalizedStringResource
    let detail: LocalizedStringResource
    let systemImage: String

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.isEnabled) private var isEnabled
    @ScaledMetric(relativeTo: .title2) private var symbolSize: CGFloat = 28
    @ScaledMetric(relativeTo: .title2) private var symbolFrame: CGFloat = 36

    private var layout: AnyLayout {
        dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(spacing: 12))
    }

    // Inside a bordered button the hierarchical styles are shades of the accent color, so the text names its colors. The
    // button does not dim those when it is disabled, so the label does.
    var body: some View {
        layout {
            Image(systemName: systemImage)
                .font(.system(size: symbolSize))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(.tint)
                .frame(width: symbolFrame, height: symbolFrame)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.headline)
                    .foregroundStyle(Color.primary)
                Text(detail)
                    .font(.subheadline)
                    .foregroundStyle(Color.secondary)
            }
            .multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
            if !dynamicTypeSize.isAccessibilitySize {
                Spacer(minLength: 0)
                Image(systemName: "chevron.forward")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(Color(.tertiaryLabel))
                    .accessibilityHidden(true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 6)
        .opacity(isEnabled ? 1 : 0.5)
    }
}
