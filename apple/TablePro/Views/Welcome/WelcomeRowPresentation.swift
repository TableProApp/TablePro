//
//  WelcomeRowPresentation.swift
//  TablePro
//

import AppKit
import TableProConnectionLibrary
import TableProImport

internal enum WelcomeRowModel: Equatable {
    case section(title: String)
    case teamLibrarySection(title: String)
    // The library's sync status sits on one header, the first vault's.
    case vaultSection(id: String, title: String, isEmpty: Bool, showsStatus: Bool)
    case group(WelcomeGroupRowModel)
    case connection(WelcomeConnectionRowModel)
    case empty
}

internal struct WelcomeGroupRowModel: Equatable {
    internal let id: UUID
    internal let name: String
    internal let color: ConnectionColor
    internal let symbolName: String
    internal let connectionCount: Int
}

// Shared by tags and groups: a group draws the icon it was given, a tag always draws the tag.
internal struct WelcomeTagLabel: Hashable {
    internal let name: String
    internal let color: ConnectionColor
    internal let symbolName: String
}

internal struct WelcomeConnectionRowModel: Equatable {
    internal let id: UUID
    internal let name: String
    internal let detail: String
    internal let type: DatabaseType
    internal let iconName: String?
    internal let identityColor: ConnectionColor?
    internal let environment: ConnectionEnvironment
    internal let safeModeLevel: SafeModeLevel
    internal let tags: [WelcomeTagLabel]
    internal let hiddenTagCount: Int
    internal let groupLabel: WelcomeTagLabel?
    internal let isLocalOnly: Bool
    internal let isDriverRejected: Bool
    internal let tooltip: String
    // Part of the model so a reload hands a reused row a changed value; status has no observable home.
    internal let status: ConnectionDisplayStatus

    // The engine always shows, since a custom icon can stand in for the engine's tile.
    internal var detailLine: String {
        detail.isEmpty ? type.displayName : String(format: String(localized: "%1$@, %2$@"), type.displayName, detail)
    }

    // Plain secondary text: a tag's color stays in the tag editor and the Tags menu.
    internal var labelsText: String {
        var names = (groupLabel.map { [$0.name] } ?? []) + tags.map(\.name)
        if hiddenTagCount > 0 { names.append(String(format: String(localized: "+%lld"), Int64(hiddenTagCount))) }
        return names.joined(separator: ", ")
    }

    // The tile is hidden from VoiceOver, so the label names the engine a custom icon may replace.
    internal var accessibilityLabel: String {
        [name, type.displayName, environment.accessibilityName]
            .compactMap { $0 }
            .joined(separator: ", ")
    }

    internal var accessibilityValue: String {
        let presentation = ConnectionStatusPresentation(status)
        var parts: [String] = []
        if isDriverRejected { parts.append(String(localized: "Plugin not loaded")) }
        if isLocalOnly { parts.append(String(localized: "Local only")) }
        if presentation.symbol != nil { parts.append(presentation.accessibilityStatus) }
        parts.append(detail)
        if let groupLabel { parts.append(groupLabel.name) }
        parts.append(contentsOf: tags.map(\.name))
        if hiddenTagCount > 0 { parts.append(String(format: String(localized: "+%lld"), Int64(hiddenTagCount))) }
        return parts.filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

internal enum WelcomeSortOption: CaseIterable {
    case manual
    case name
    case databaseType
    case lastConnected

    internal var mode: LibrarySortMode {
        switch self {
        case .manual: return .manual
        case .name: return .name
        case .databaseType: return .databaseType
        case .lastConnected: return .lastConnected
        }
    }

    internal var title: String {
        switch self {
        case .manual: return String(localized: "Manual")
        case .name: return String(localized: "Name")
        case .databaseType: return String(localized: "Database Type")
        case .lastConnected: return String(localized: "Last Connected")
        }
    }
}

@MainActor
internal enum WelcomeRowPresentation {
    internal static let visibleTagLimit = 2

    internal static func title(for kind: LibrarySectionKind) -> String {
        switch kind {
        case .favorites: return String(localized: "Favorites")
        case .recent: return String(localized: "Recent")
        case .connections: return String(localized: "Connections")
        case .linkedFolders: return String(localized: "Linked Folders")
        case .teamLibrary, .vault: return String(localized: "Team Library")
        }
    }

    internal static func group(_ group: ConnectionGroup, connectionCount: Int) -> WelcomeGroupRowModel {
        WelcomeGroupRowModel(
            id: group.id,
            name: group.name,
            color: group.color,
            symbolName: LibraryGlyph.groupSymbol(group.iconName),
            connectionCount: connectionCount
        )
    }

    internal static func groupLabel(_ group: ConnectionGroup) -> WelcomeTagLabel {
        WelcomeTagLabel(name: group.name, color: group.color, symbolName: LibraryGlyph.groupSymbol(group.iconName))
    }

    internal static func tagLabel(_ tag: ConnectionTag) -> WelcomeTagLabel {
        WelcomeTagLabel(name: tag.name, color: tag.color, symbolName: "tag.fill")
    }

    internal static let renameGlyphSide: CGFloat = 16

    // Whichever service syncs, or none: Local only keeps the connection and its passwords here.
    internal static var localOnlyNote: String { String(localized: "Local only, stays on this Mac") }

    // An asset logo comes at its artboard size, which the width-only rename image view takes as its height.
    internal static func renameGlyph(for connection: DatabaseConnection) -> NSImage? {
        guard let image = LibraryGlyph.connectionNSImage(
            type: connection.type,
            iconName: connection.iconName,
            accessibilityDescription: nil
        ) else { return nil }
        let side = max(image.size.width, image.size.height)
        guard side > renameGlyphSide else { return image }
        let scale = renameGlyphSide / side
        image.size = NSSize(width: image.size.width * scale, height: image.size.height * scale)
        return image
    }

    internal static func renameGlyph(for group: ConnectionGroup?) -> NSImage? {
        NSImage(systemSymbolName: LibraryGlyph.groupSymbol(group?.iconName), accessibilityDescription: nil)
    }

    internal static func savedConnection(
        _ connection: DatabaseConnection,
        section: LibrarySectionKind,
        tags: [ConnectionTag],
        group: ConnectionGroup?,
        groupPath: [String],
        isDriverRejected: Bool
    ) -> WelcomeConnectionRowModel {
        let labels = tags.map { tagLabel($0) }
        return WelcomeConnectionRowModel(
            id: connection.id,
            name: connection.name,
            detail: Self.place(of: connection, named: connection.name),
            type: connection.type,
            iconName: connection.iconName,
            identityColor: connection.identityColor,
            environment: ConnectionEnvironment.stored(in: connection.additionalFields),
            safeModeLevel: connection.safeModeLevel,
            tags: Array(labels.prefix(visibleTagLimit)),
            hiddenTagCount: max(0, labels.count - visibleTagLimit),
            groupLabel: section == .connections ? nil : group.map { groupLabel($0) },
            isLocalOnly: connection.localOnly && !connection.isSample,
            isDriverRejected: isDriverRejected,
            tooltip: tooltip(for: connection, groupPath: groupPath, tags: tags),
            status: ConnectionStatusResolver.status(for: connection.id)
        )
    }

    // A team's copy says in its tooltip who last changed it, as the core reports for the item.
    internal static func teamConnection(
        _ connection: DatabaseConnection,
        section: LibrarySectionKind,
        lastWriter: String?,
        lastChangedAt: Date?
    ) -> WelcomeConnectionRowModel {
        let row = savedConnection(connection, section: section, tags: [], group: nil, groupPath: [], isDriverRejected: false)
        guard let lastChange = lastChangeLine(by: lastWriter, at: lastChangedAt) else { return row }
        return WelcomeConnectionRowModel(
            id: row.id,
            name: row.name,
            detail: row.detail,
            type: row.type,
            iconName: row.iconName,
            identityColor: row.identityColor,
            environment: row.environment,
            safeModeLevel: row.safeModeLevel,
            tags: row.tags,
            hiddenTagCount: row.hiddenTagCount,
            groupLabel: row.groupLabel,
            isLocalOnly: row.isLocalOnly,
            isDriverRejected: row.isDriverRejected,
            tooltip: row.tooltip + "\n" + lastChange,
            status: row.status
        )
    }

    // Nil when the pull named no one to this account.
    internal static func lastChangeLine(by writer: String?, at date: Date?) -> String? {
        guard let writer else { return nil }
        guard let date else { return String(format: String(localized: "Last changed by %@"), writer) }
        return String(
            format: String(localized: "Last changed by %1$@ on %2$@"),
            writer,
            date.formatted(date: .abbreviated, time: .shortened)
        )
    }

    internal static func sharedConnection(_ linked: LinkedConnection, section: LibrarySectionKind) -> WelcomeConnectionRowModel {
        let exportable = linked.connection
        let type = DatabaseType(rawValue: exportable.type)
        let database = linked.databaseConnection()
        let account = exportable.username.isEmpty ? "" : exportable.username + "@"
        return WelcomeConnectionRowModel(
            id: linked.id,
            name: exportable.name,
            detail: Self.place(of: database, named: exportable.name),
            type: type,
            iconName: LibrarySymbolCatalog.normalizedName(exportable.iconName),
            identityColor: exportable.color.flatMap { ConnectionColor(rawValue: $0) }.flatMap { $0.isDefault ? nil : $0 },
            environment: ConnectionEnvironment.stored(in: exportable.additionalFields),
            safeModeLevel: database.safeModeLevel,
            tags: [],
            hiddenTagCount: 0,
            groupLabel: nil,
            isLocalOnly: false,
            isDriverRejected: false,
            tooltip: [exportable.name, type.displayName, account + database.connectionSubtitle].joined(separator: "\n"),
            status: ConnectionStatusResolver.status(for: linked.id)
        )
    }

    // Where the connection lives, short: the host or a file's folder. The tooltip carries the whole address, and a
    // connection saved with no name is named after it, so it would only repeat.
    internal static func place(of connection: DatabaseConnection, named name: String) -> String {
        let trimmedName = name.trimmingCharacters(in: .whitespaces)
        guard trimmedName != connection.connectionSubtitle.trimmingCharacters(in: .whitespaces) else { return "" }
        let endpoint = connection.endpointDescription
        let sockets = [connection.localSocketFile, connection.sshForwardUnixSocketPath].compactMap { $0 }
        if sockets.contains(where: { ($0 as NSString).abbreviatingWithTildeInPath == endpoint }) {
            return (endpoint as NSString).lastPathComponent
        }
        if let file = connection.localDatabaseFiles.first ?? (endpoint.hasPrefix("/") || endpoint.hasPrefix("~") ? endpoint : nil) {
            return URL(fileURLWithPath: (file as NSString).expandingTildeInPath).deletingLastPathComponent().lastPathComponent
        }
        if !connection.host.isEmpty, !connection.hostIsPlaceholder, endpoint.hasPrefix(connection.host) {
            return connection.host
        }
        return endpoint
    }

    internal static func tooltip(for connection: DatabaseConnection, groupPath: [String], tags: [ConnectionTag]) -> String {
        var lines = [connection.name, connection.type.displayName]
        let account = connection.username.isEmpty ? "" : connection.username + "@"
        lines.append(account + connection.connectionSubtitle)
        if !groupPath.isEmpty {
            lines.append(String(format: String(localized: "Group: %@"), groupPath.joined(separator: " / ")))
        }
        if !tags.isEmpty {
            lines.append(String(format: String(localized: "Tags: %@"), tags.map(\.name).joined(separator: ", ")))
        }
        if connection.localOnly && !connection.isSample {
            lines.append(localOnlyNote)
        }
        return lines.joined(separator: "\n")
    }
}
