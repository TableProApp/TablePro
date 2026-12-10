//
//  ThemePreviewTile.swift
//  TablePro
//

import SwiftUI
import TableProTheme

// A theme's own content colors in miniature: the editor background with three lines of code in its keyword, string and
// comment colors. Content, not chrome (theme.md), drawn in the theme's appearance so its system fallbacks resolve there.
struct ThemePreviewTile: View {
    let theme: ThemeDefinition

    static let lineSlots: [ThemeSlot] = [.syntaxKeyword, .syntaxString, .syntaxComment]
    private static let lineWidths: [CGFloat] = [0.55, 0.75, 0.4]

    var body: some View {
        let background = Color(nsColor: theme.color(for: .editorBackground))
        let lines = Self.lineSlots.map { Color(nsColor: theme.color(for: $0)) }
        Canvas { context, size in
            let inset = size.height * 0.2
            let lineHeight = max(1.5, size.height * 0.1)
            let step = (size.height - 2 * inset - lineHeight) / CGFloat(max(1, lines.count - 1))
            for (index, color) in lines.enumerated() {
                let rect = CGRect(
                    x: inset,
                    y: inset + CGFloat(index) * step,
                    width: (size.width - 2 * inset) * Self.lineWidths[index % Self.lineWidths.count],
                    height: lineHeight
                )
                context.fill(Path(roundedRect: rect, cornerRadius: lineHeight / 2), with: .color(color))
            }
        }
        .background(background, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 4, style: .continuous)
                .strokeBorder(Color(nsColor: .separatorColor))
        }
        .frame(width: 36, height: 24)
        .environment(\.colorScheme, theme.appearance == .dark ? .dark : .light)
        .accessibilityHidden(true)
    }
}
