//
//  WelcomeGetStarted.swift
//  TablePro
//

import SwiftUI

internal struct WelcomeGetStartedItem: Identifiable, Equatable {
    internal enum Kind: String {
        case sample
        case connection
        case theme
        case signIn

        @MainActor
        internal func perform(opener: WindowOpener = .shared, openSample: @MainActor () -> Void) {
            switch self {
            case .sample: openSample()
            case .connection: opener.openConnectionForm()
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

    // Only what a first launch can still do from an empty library; an item a person finished says so by its symbol.
    // The sample leads, since it needs nothing set up.
    internal static func items(isSignedIn: Bool) -> [WelcomeGetStartedItem] {
        [
            WelcomeGetStartedItem(
                kind: .sample,
                title: String(localized: "Explore the sample database"),
                actionTitle: String(localized: "Open Sample"),
                symbolName: "music.note.list",
                isDone: false
            ),
            WelcomeGetStartedItem(
                kind: .connection,
                title: String(localized: "Add your first connection"),
                actionTitle: String(localized: "New Connection…"),
                symbolName: "cylinder.split.1x2",
                isDone: false
            ),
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

// Sits under the empty library's own state and replaces none of its actions.
internal struct WelcomeGetStarted: View {
    @ObservedObject var access: FeatureAccess
    let openSample: @MainActor () -> Void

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
            Label(item.title, systemImage: item.symbolName)
                .symbolRenderingMode(.hierarchical)
                .frame(maxWidth: .infinity, alignment: .leading)
            if !item.isDone {
                Button(item.actionTitle) { item.kind.perform(openSample: openSample) }
                    .controlSize(.small)
                    .accessibilityIdentifier("welcome-get-started-\(item.kind.rawValue)")
            }
        }
        .padding(.vertical, 6)
    }
}
