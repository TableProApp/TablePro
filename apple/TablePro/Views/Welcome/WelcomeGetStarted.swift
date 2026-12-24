//
//  WelcomeGetStarted.swift
//  TablePro
//

import SwiftUI

internal struct WelcomeGetStartedItem: Identifiable, Equatable {
    internal enum Kind: String {
        case theme
        case signIn

        @MainActor
        internal func perform(opener: WindowOpener = .shared) {
            switch self {
            case .theme: opener.openSettings(tab: .appearance)
            case .signIn: opener.openAccountSignIn()
            }
        }
    }

    internal let kind: Kind
    internal let title: String
    internal let actionTitle: String
    internal let symbolName: String
    internal let isDone: Bool

    internal var id: String { kind.rawValue }

    // Only what the window's own buttons don't offer; an item a person finished says so by its symbol.
    internal static func items(isSignedIn: Bool) -> [WelcomeGetStartedItem] {
        [
            WelcomeGetStartedItem(
                kind: .theme,
                title: String(localized: "Choose a theme"),
                actionTitle: String(localized: "Appearance…"),
                symbolName: "paintpalette",
                isDone: false
            ),
            WelcomeGetStartedItem(
                kind: .signIn,
                title: isSignedIn ? String(localized: "Signed in") : String(localized: "Sign in for your plan and sync"),
                actionTitle: String(localized: "Sign In…"),
                symbolName: isSignedIn ? "checkmark.circle" : "person.crop.circle",
                isDone: isSignedIn
            ),
        ]
    }
}

// Sits under the empty library's own state and repeats none of its actions.
internal struct WelcomeGetStarted: View {
    @ObservedObject var access: FeatureAccess

    var body: some View {
        GroupBox {
            VStack(spacing: 0) {
                let items = WelcomeGetStartedItem.items(isSignedIn: access.state.isSignedIn)
                ForEach(items) { item in
                    row(item)
                    if item != items.last {
                        Divider()
                    }
                }
            }
        } label: {
            Text(String(localized: "Get Started"))
                .font(.headline)
                .accessibilityAddTraits(.isHeader)
        }
        .frame(maxWidth: 440)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("welcome-get-started")
    }

    private func row(_ item: WelcomeGetStartedItem) -> some View {
        HStack(spacing: 10) {
            Label {
                Text(verbatim: item.title)
            } icon: {
                Image(systemName: item.symbolName)
                    .frame(width: 20)
            }
            .symbolRenderingMode(.hierarchical)
            .frame(maxWidth: .infinity, alignment: .leading)
            if !item.isDone {
                Button(item.actionTitle) { item.kind.perform() }
                    .controlSize(.small)
                    .accessibilityIdentifier("welcome-get-started-\(item.kind.rawValue)")
            }
        }
        .padding(.vertical, 6)
    }
}
