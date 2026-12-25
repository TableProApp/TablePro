//
//  SecondaryWindowBar.swift
//  TablePro
//

import SwiftUI

// SwiftUI toolbar items reach a window AppKit made through scene bridging, which is macOS 14. Before it the same
// controls sit in one bar over the content, so nothing in the window goes missing on macOS 13.
extension View {
    // The pane's commands: `items` in the toolbar, `stacked` as the bar over the pane.
    @ViewBuilder
    func secondaryWindowBar<Items: ToolbarContent, Stacked: View>(
        @ToolbarContentBuilder toolbar items: () -> Items,
        @ViewBuilder stacked: () -> Stacked
    ) -> some View {
        if #available(macOS 14.0, *) {
            self.toolbar(content: items)
        } else {
            VStack(spacing: 0) {
                HStack(spacing: 8) {
                    stacked()
                }
                .labelStyle(.iconOnly)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                Divider()
                self
            }
        }
    }

    // Items several panes share. Each pane's own bar repeats them before macOS 14.
    @ViewBuilder
    func secondaryWindowToolbar<Items: ToolbarContent>(@ToolbarContentBuilder _ items: () -> Items) -> some View {
        if #available(macOS 14.0, *) {
            self.toolbar(content: items)
        } else {
            self
        }
    }

    // The toolbar's search field. Before macOS 14 the pane's bar holds a `SecondaryWindowSearchField`.
    @ViewBuilder
    func secondaryWindowSearch(text: Binding<String>, prompt: String) -> some View {
        if #available(macOS 14.0, *) {
            searchable(text: text, placement: .toolbar, prompt: Text(prompt))
        } else {
            self
        }
    }
}

struct SecondaryWindowSearchField: View {
    @Binding var text: String
    let prompt: String
    let identifier: String

    var body: some View {
        NativeSearchField(text: $text, placeholder: prompt, accessibilityIdentifier: identifier)
            .frame(width: 180)
    }
}
