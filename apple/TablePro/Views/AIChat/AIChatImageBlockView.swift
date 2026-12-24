//
//  AIChatImageBlockView.swift
//  TablePro
//

import SwiftUI

struct AIChatImageBlockView: View {
    let input: ChatImageInput

    private static let thumbnailSize: CGFloat = 96

    var body: some View {
        ChatImageThumbnailView(input: input)
            .frame(width: Self.thumbnailSize, height: Self.thumbnailSize)
            .clipShape(RoundedRectangle(cornerRadius: 6))
            .overlay(
                RoundedRectangle(cornerRadius: 6)
                    .strokeBorder(Color(nsColor: .separatorColor), lineWidth: 1)
            )
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(String(localized: "Attached image"))
            .accessibilityAddTraits(.isImage)
    }
}
