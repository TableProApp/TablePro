import AppKit
import SwiftUI

// Not a grouped Form: a List inside one does not scroll.
struct SettingsFullPageList<Content: View, EmptyState: View, Bar: View>: View {
    private let content: Content
    private let emptyState: EmptyState
    private let bar: Bar

    init(
        @ViewBuilder content: () -> Content,
        @ViewBuilder emptyState: () -> EmptyState = { EmptyView() },
        @ViewBuilder bar: () -> Bar = { EmptyView() }
    ) {
        self.content = content()
        self.emptyState = emptyState()
        self.bar = bar()
    }

    var body: some View {
        BorderedList {
            content
        } emptyState: {
            emptyState
        } bar: {
            bar
        }
        .frame(maxHeight: .infinity)
        .padding(20)
    }
}

// A bordered list with its empty state over it and its +, - bar along the bottom edge, inside the border. A Settings
// page and a sheet's list are this.
struct BorderedList<Content: View, EmptyState: View, Bar: View>: View {
    private static var borderWidth: CGFloat { 1 }

    private let content: Content
    private let emptyState: EmptyState
    private let bar: Bar

    init(
        @ViewBuilder content: () -> Content,
        @ViewBuilder emptyState: () -> EmptyState = { EmptyView() },
        @ViewBuilder bar: () -> Bar = { EmptyView() }
    ) {
        self.content = content()
        self.emptyState = emptyState()
        self.bar = bar()
    }

    @ViewBuilder
    var body: some View {
        let bordered = content
            .listStyle(.bordered(alternatesRowBackgrounds: false))
            .overlay { emptyState }

        if Bar.self == EmptyView.self {
            bordered
        } else {
            // An inset, unlike the .listBar overlay, scrolls the last row clear of the bar.
            bordered.safeAreaInset(edge: .bottom, spacing: 0) {
                ListBar { bar }
                    // Rows scroll under the bar, so it needs the list's fill, kept inside the border.
                    .background(Color(nsColor: .controlBackgroundColor))
                    .padding([.horizontal, .bottom], Self.borderWidth)
            }
        }
    }
}
