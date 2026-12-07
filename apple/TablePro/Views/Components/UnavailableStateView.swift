//
//  UnavailableStateView.swift
//  TablePro
//

import SwiftUI

// The view-builder form of `StatePane`, shaped like `ContentUnavailableView` for call sites that compose their own label.
internal struct UnavailableStateView<Label: View, Description: View, Actions: View>: View {
    private let label: Label
    private let description: Description
    private let actions: Actions

    internal init(
        @ViewBuilder label: () -> Label,
        @ViewBuilder description: () -> Description = { EmptyView() },
        @ViewBuilder actions: () -> Actions = { EmptyView() }
    ) {
        self.label = label()
        self.description = description()
        self.actions = actions()
    }

    internal var body: some View {
        StatePaneLayout {
            label
        } description: {
            description
        } actions: {
            actions
        }
    }
}

internal extension UnavailableStateView where Label == SwiftUI.Label<Text, Image>, Description == Text?, Actions == EmptyView {
    init(_ title: LocalizedStringKey, systemImage: String, description: Text? = nil) {
        self.init(label: { SwiftUI.Label(title, systemImage: systemImage) }, description: { description }, actions: { EmptyView() })
    }

    init(_ title: String, systemImage: String, description: Text? = nil) {
        self.init(label: { SwiftUI.Label(title, systemImage: systemImage) }, description: { description }, actions: { EmptyView() })
    }

    static func search(text: String) -> UnavailableStateView {
        UnavailableStateView(
            String(localized: "No Results"),
            systemImage: "magnifyingglass",
            description: text.isEmpty
                ? nil
                : Text(String(format: String(localized: "No results for \"%@\"."), text))
        )
    }

    static var search: UnavailableStateView {
        UnavailableStateView(String(localized: "No Results"), systemImage: "magnifyingglass")
    }
}
