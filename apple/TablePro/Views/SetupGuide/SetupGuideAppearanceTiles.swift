import AppKit
import SwiftUI

internal struct SetupGuideAppearanceTiles: View {
    @Binding var mode: AppAppearanceMode

    var body: some View {
        PreviewTiles(
            label: String(localized: "Appearance"),
            choices: AppAppearanceMode.choices,
            selection: $mode,
            cornerRadius: AppearanceThumbnail.cornerRadius,
            title: \.title,
            identifier: { "appearance-mode-\($0.rawValue)" }
        ) { choice in
            AppearanceThumbnail(mode: choice)
        }
        .accessibilityIdentifier("appearance-mode-picker")
    }
}

// A small window drawn in the scheme it stands for, so each tile previews its mode whatever the guide's own.
private struct AppearanceThumbnail: View {
    let mode: AppAppearanceMode

    private static let size = CGSize(width: 104, height: 66)
    static let cornerRadius: CGFloat = 8
    private static let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)

    var body: some View {
        Group {
            switch mode {
            case .light:
                window(.light)
            case .dark:
                window(.dark)
            case .auto:
                window(.light)
                    .overlay {
                        window(.dark)
                            .mask(alignment: .trailing) {
                                Rectangle().frame(width: Self.size.width / 2)
                            }
                    }
            }
        }
        .frame(width: Self.size.width, height: Self.size.height)
        .clipShape(Self.shape)
        .overlay {
            Self.shape.strokeBorder(Color(nsColor: .separatorColor), lineWidth: 1)
        }
        .accessibilityHidden(true)
    }

    private func window(_ scheme: ColorScheme) -> some View {
        HStack(spacing: 0) {
            Rectangle()
                .fill(Color(nsColor: .quaternaryFill))
                .frame(width: 26)
            VStack(alignment: .leading, spacing: 5) {
                Capsule()
                    .fill(.tint)
                    .frame(width: 34, height: 5)
                Capsule()
                    .fill(.tertiary)
                    .frame(width: 52, height: 4)
                Capsule()
                    .fill(.tertiary)
                    .frame(width: 40, height: 4)
                RoundedRectangle(cornerRadius: 3, style: .continuous)
                    .fill(Color(nsColor: .tertiaryFill))
                    .frame(height: 16)
            }
            .padding(8)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(width: Self.size.width, height: Self.size.height)
        .background(.background)
        .environment(\.colorScheme, scheme)
    }
}
