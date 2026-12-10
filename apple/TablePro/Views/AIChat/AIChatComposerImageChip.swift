//
//  AIChatComposerImageChip.swift
//  TablePro
//

import SwiftUI

// A thumbnail, as Quick Look shows one; Remove is in its context menu and its VoiceOver actions.
struct AIChatComposerImageChip: View {
    let input: ChatImageInput
    let onRemove: () -> Void

    private static let chipSize: CGFloat = 56

    var body: some View {
        ChatImageThumbnailView(input: input)
            .frame(width: Self.chipSize, height: Self.chipSize)
            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            .contextMenu {
                Button(String(localized: "Remove"), role: .destructive, action: onRemove)
            }
            .help(String(localized: "Attached image"))
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(String(localized: "Attached image"))
            .accessibilityAction(named: String(localized: "Remove")) { onRemove() }
    }
}
