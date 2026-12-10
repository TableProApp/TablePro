//
//  AIChatReasoningBlockView.swift
//  TablePro
//

import SwiftUI

// Shown as it comes: the reply's 50 ms flush already coalesces it, and a longer debounce on top never fired. Open while
// it streams, closed once it settles, one symbol throughout.
struct AIChatReasoningBlockView: View {
    let block: ReasoningBlock
    let isStreaming: Bool

    @State private var manualExpanded: Bool?

    private var isExpanded: Bool {
        manualExpanded ?? isStreaming
    }

    private var expansionBinding: Binding<Bool> {
        Binding(
            get: { isExpanded },
            set: { manualExpanded = $0 }
        )
    }

    var body: some View {
        DisclosureGroup(isExpanded: expansionBinding) {
            if let text = block.text, !text.isEmpty {
                Text(text)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 4)
            }
        } label: {
            Label(
                isStreaming ? String(localized: "Reasoning…") : String(localized: "Reasoning"),
                systemImage: "lightbulb"
            )
            .font(.caption)
            .foregroundStyle(.secondary)
        }
    }
}
