//
//  FormFooter.swift
//  TablePro
//

import SwiftUI

// The note under a section of a grouped form. macOS 13 sets one in the body text, against the trailing edge, so there
// it takes the size, color and leading edge the system gives it from macOS 14.
struct FormFooter<Content: View>: View {
    private let content: Content

    init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    var body: some View {
        if #available(macOS 14.0, *) {
            content
        } else {
            content
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 10)
        }
    }
}
