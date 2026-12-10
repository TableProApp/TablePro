import SwiftUI

internal struct SetupGuideOriginStep: View {
    @ObservedObject var model: SetupGuideModel

    @FocusState private var focused: SetupGuideOrigin?

    // The sample leads: it is selected while the probe finds nothing to import (core ADR 0125).
    static let tiles: [SetupGuideOrigin] = [.sample, .newConnection, .command(.otherApp)]
    private static let compact: [SetupGuideOrigin] = [
        .command(.connectionsFile), .command(.url), .command(.aws), .command(.projectFolder),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(spacing: 8) {
                ForEach(Self.tiles, id: \.self) { origin in
                    tile(origin)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "How to start"))
            .modifier(SetupGuideArrowKeys(move: move))

            Menu {
                ForEach(Self.compact, id: \.self) { origin in
                    Button {
                        model.choose(origin)
                        model.primary()
                    } label: {
                        Label(Self.title(for: origin), systemImage: Self.symbol(for: origin))
                    }
                    .help(Self.detail(for: origin))
                    .accessibilityIdentifier("setup-guide-origin-\(Self.identifier(for: origin))")
                }
            } label: {
                Text(String(localized: "Other Ways to Import"))
            }
            .fixedSize()
            .accessibilityIdentifier("setup-guide-other-ways")
        }
    }

    private func tile(_ origin: SetupGuideOrigin) -> some View {
        let isSelected = model.origin == origin
        let title = Self.title(for: origin)
        let detail = Self.detail(for: origin, foundApps: model.foundApps)
        return SetupGuideChoiceTile(
            symbol: Self.symbol(for: origin),
            title: title,
            detail: detail,
            isSelected: isSelected,
            select: { select(origin) }
        )
        .simultaneousGesture(TapGesture(count: 2).onEnded { model.primary() })
        .focused($focused, equals: origin)
        .accessibilityLabel(title)
        .accessibilityHint(detail)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier("setup-guide-origin-\(Self.identifier(for: origin))")
    }

    // Only a change counts as the user's choice; the probe still decides while the default stands.
    private func select(_ origin: SetupGuideOrigin) {
        guard origin != model.origin else { return }
        model.choose(origin)
    }

    // Up and down walk the tiles; the other ways to import are a menu, with its own keys.
    private func move(_ direction: SetupGuideArrowKeys.Direction) -> Bool {
        guard direction == .up || direction == .down else { return false }
        let current = focused ?? model.origin
        guard let index = Self.tiles.firstIndex(of: current) else { return false }
        let next = Self.tiles[min(max(index + (direction == .up ? -1 : 1), 0), Self.tiles.count - 1)]
        select(next)
        focused = next
        return true
    }

    static func title(for origin: SetupGuideOrigin) -> String {
        switch origin {
        case .command(.otherApp): String(localized: "Import from Another App")
        case .command(.connectionsFile): String(localized: "Connections File")
        case .command(.url): String(localized: "Connection URL")
        case .command(.aws): String(localized: "AWS Account")
        case .command(.projectFolder): String(localized: "Project Folder")
        case .newConnection: String(localized: "New Connection")
        case .sample: String(localized: "Sample Database")
        }
    }

    static func detail(for origin: SetupGuideOrigin, foundApps: [String] = []) -> String {
        switch origin {
        case .command(.otherApp) where !foundApps.isEmpty:
            String(format: String(localized: "Found on this Mac: %@"), ListFormatter.localizedString(byJoining: foundApps))
        case .command(.otherApp): String(localized: "Connections and saved queries from apps on this Mac")
        case .command(.connectionsFile): String(localized: "A file exported from TablePro")
        case .command(.url): String(localized: "A connection URL you paste")
        case .command(.aws): String(localized: "Databases in your AWS account")
        case .command(.projectFolder): String(localized: "Settings found in a project's files")
        case .newConnection: String(localized: "Enter the details of your own database")
        case .sample: String(localized: "A small music store to explore. Nothing to set up.")
        }
    }

    static func symbol(for origin: SetupGuideOrigin) -> String {
        switch origin {
        case .command(.otherApp): "square.and.arrow.down.on.square"
        case .command(.connectionsFile): "doc"
        case .command(.url): "link"
        case .command(.aws): "cloud"
        case .command(.projectFolder): "folder"
        case .newConnection: "plus.circle"
        case .sample: "cylinder.split.1x2"
        }
    }

    private static func identifier(for origin: SetupGuideOrigin) -> String {
        switch origin {
        case .command(.connectionsFile): "file"
        case .command(.url): "url"
        case .command(.otherApp): "other-app"
        case .command(.aws): "aws"
        case .command(.projectFolder): "project-folder"
        case .newConnection: "new-connection"
        case .sample: "sample"
        }
    }
}
