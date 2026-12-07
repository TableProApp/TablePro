import Foundation
import TableProConnectionLibrary
import TableProModels
import TableProUIModels

nonisolated struct ConnectionListLabel: Hashable, Sendable {
    let name: String
    let color: ConnectionColor
}

nonisolated struct ConnectionListGroupLabel: Hashable, Sendable {
    let name: String
    let color: ConnectionColor
    let iconName: String?
}

nonisolated struct ConnectionListRowModel: Equatable, Sendable {
    static let visibleTagLimit = LibraryRowPresentation.visibleTagLimit

    let id: UUID
    let presentation: LibraryRowPresentation
    let detail: String
    let type: DatabaseType
    let iconName: String?
    let color: ConnectionColor
    let tags: [ConnectionListLabel]
    let hiddenTagCount: Int
    let tagNames: [String]
    let groupLabel: ConnectionListGroupLabel?
    let isFavorite: Bool
    let showsFavoriteMark: Bool
    let isMacOnly: Bool
    let holdsTransaction: Bool
    let environment: ConnectionEnvironment
    let safeModeSymbol: String?

    var title: String { presentation.title }
    var status: ConnectionDisplayStatus { presentation.status }

    init(
        connection: DatabaseConnection,
        section: LibrarySectionKind,
        tags allTags: [ConnectionTag],
        groups: [ConnectionGroup],
        holdsTransaction: Bool = false,
        status: ConnectionDisplayStatus = .notConnected,
        safeModeProof: DeviceOwnerProof = DeviceOwnerProof(biometry: nil, secret: .passcode)
    ) {
        id = connection.id
        detail = ConnectionDetailFormatter.detail(for: connection)
        type = connection.type
        iconName = connection.iconName
        color = connection.color
        isFavorite = connection.isFavorite
        showsFavoriteMark = connection.isFavorite && section == .connections
        isMacOnly = MacOnlyConnection.isMacOnly(connection)
        self.holdsTransaction = holdsTransaction
        environment = ConnectionEnvironment.stored(in: connection.additionalFields)
        let safeMode = SafeModeBadge(level: connection.safeModeLevel, proof: safeModeProof)
        safeModeSymbol = safeMode?.symbolName

        let tagsById = Dictionary(allTags.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let resolved = connection.tagIds.compactMap { tagsById[$0] }
        tags = resolved.prefix(Self.visibleTagLimit).map { ConnectionListLabel(name: $0.name, color: $0.color) }
        hiddenTagCount = max(0, resolved.count - Self.visibleTagLimit)
        tagNames = resolved.map(\.name)

        let showsGroup = section == .favorites || section == .recent
        let group = connection.groupId.flatMap { id in groups.first { $0.id == id } }
        let groupLabel = showsGroup
            ? group.map { ConnectionListGroupLabel(name: $0.name, color: $0.color, iconName: $0.iconName) }
            : nil
        self.groupLabel = groupLabel

        var notes: [String] = []
        if isMacOnly {
            notes.append(MacOnlyConnection.status)
        }
        if let safeMode {
            notes.append(safeMode.title)
        }
        if connection.isFavorite {
            notes.append(String(localized: "Favorite"))
        }
        if holdsTransaction {
            notes.append(String(localized: "Transaction open"))
        }
        presentation = LibraryRowPresentation(
            title: connection.name.isEmpty ? connection.host : connection.name,
            engineName: connection.type.mobileDisplayName,
            place: detail,
            environmentName: environment.accessibilityName,
            groupName: groupLabel?.name,
            tagNames: resolved.map(\.name),
            status: status,
            notes: notes
        )
    }

    // What the row says under its title after the engine and place: the environment, then the group and tags.
    var captionText: String {
        [environment.displayNameIfSet, presentation.labelsText]
            .compactMap { $0 }
            .filter { !$0.isEmpty }
            .joined(separator: ", ")
    }

    var accessibilityLabel: String {
        [presentation.accessibilityLabel, presentation.accessibilityValue]
            .filter { !$0.isEmpty }
            .joined(separator: ", ")
    }
}

nonisolated extension ConnectionEnvironment {
    var displayNameIfSet: String? {
        self == .none ? nil : displayName
    }
}
