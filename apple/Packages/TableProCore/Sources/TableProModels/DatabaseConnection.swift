import Foundation
@_exported import TableProCoreTypes
import TableProSSHTransport

public struct DatabaseConnection: Identifiable, Hashable, Sendable {
    public static let connectTimeoutSecondsKey = "connectTimeoutSeconds"
    public static let queryTimeoutSecondsKey = "queryTimeoutSeconds"
    // Set only on the copy a driver gets behind an SSH tunnel, whose host is then the local forward.
    public static let preTunnelHostKey = "preTunnelHost"
    public static let connectTimeoutSecondsRange = 1 ... 600
    public static let queryTimeoutSecondsRange = 0 ... Int(Int32.max) / 1_000

    public var id: UUID
    public var name: String
    public var type: DatabaseType
    public var host: String
    public var port: Int
    public var username: String
    public var database: String
    /// The connection's colour, the same enum `ConnectionGroup` and `ConnectionTag` already use.
    ///
    /// This was `colorTag: String?` holding free-form hex, which synced on its own CloudKit field
    /// and meant a colour set on one platform was invisible on the other.
    public var color: ConnectionColor
    /// An SF Symbol the user picked to draw instead of the engine icon. Nil draws the engine icon.
    public var iconName: String?
    public var isReadOnly: Bool
    public var safeModeLevel: SafeModeLevel
    public var queryTimeoutSeconds: Int?
    public var additionalFields: [String: String]

    public var connectTimeoutSeconds: Int? {
        get {
            guard let value = additionalFields[Self.connectTimeoutSecondsKey].flatMap(Int.init),
                  Self.connectTimeoutSecondsRange.contains(value)
            else { return nil }
            return value
        }
        set {
            if let newValue, Self.connectTimeoutSecondsRange.contains(newValue) {
                additionalFields[Self.connectTimeoutSecondsKey] = String(newValue)
            } else {
                additionalFields.removeValue(forKey: Self.connectTimeoutSecondsKey)
            }
        }
    }

    public var sshEnabled: Bool
    public var sshConfiguration: SSHConfiguration?
    // The Mac's SSH profile this tunnel follows. The Mac owns its settings; its secrets sync by profile id.
    public var sshProfileId: UUID?
    // Set when this device unlinks the profile, until a pull shows the record without it. Never synced.
    public var clearsSSHProfileLink = false
    // What a Mac dialed after reading its ~/.ssh/config. Only the Mac writes it.
    public var sshRoute: PublishedSSHRoute?

    public var sslEnabled: Bool
    public var sslConfiguration: SSLConfiguration?

    public var groupId: UUID?
    // Counts only while the connection is in no group. A grouped one follows its top-level group.
    public var projectId: UUID?
    public var tagIds: [UUID]
    public var sortOrder: Int
    public var isFavorite: Bool
    public var isSample: Bool

    public var participatesInSync: Bool {
        !isSample
    }

    public var tagId: UUID? {
        get { tagIds.first }
        set { tagIds = newValue.map { [$0] } ?? [] }
    }

    public init(
        id: UUID = UUID(),
        name: String = "",
        type: DatabaseType = .mysql,
        host: String = "127.0.0.1",
        port: Int = 3_306,
        username: String = "",
        database: String = "",
        color: ConnectionColor = .none,
        iconName: String? = nil,
        isReadOnly: Bool = false,
        safeModeLevel: SafeModeLevel = .off,
        queryTimeoutSeconds: Int? = nil,
        additionalFields: [String: String] = [:],
        sshEnabled: Bool = false,
        sshConfiguration: SSHConfiguration? = nil,
        sslEnabled: Bool = false,
        sslConfiguration: SSLConfiguration? = nil,
        groupId: UUID? = nil,
        tagIds: [UUID] = [],
        sortOrder: Int = 0,
        isFavorite: Bool = false,
        isSample: Bool = false,
        projectId: UUID? = nil
    ) {
        self.id = id
        self.name = name
        self.type = type
        self.host = host
        self.port = port
        self.username = username
        self.database = database
        self.color = color
        self.iconName = iconName
        self.isReadOnly = isReadOnly
        self.safeModeLevel = safeModeLevel
        self.queryTimeoutSeconds = queryTimeoutSeconds.flatMap {
            Self.queryTimeoutSecondsRange.contains($0) ? $0 : nil
        }
        self.additionalFields = additionalFields
        self.sshEnabled = sshEnabled
        self.sshConfiguration = sshConfiguration
        self.sslEnabled = sslEnabled
        self.sslConfiguration = sslConfiguration
        self.groupId = groupId
        self.tagIds = tagIds
        self.sortOrder = sortOrder
        self.isFavorite = isFavorite
        self.isSample = isSample
        self.projectId = projectId
    }

    private enum CodingKeys: String, CodingKey {
        case id, name, type, host, port, username, database, color, colorTag, iconName
        case isReadOnly, safeModeLevel, exactSafeModeLevel, queryTimeoutSeconds, additionalFields
        case sshEnabled, sshConfiguration, sshProfileId, clearsSSHProfileLink, sshRoute, sslEnabled, sslConfiguration
        case groupId, projectId, tagId, tagIds, sortOrder, isFavorite, isSample
    }
}

extension DatabaseConnection: Codable {
    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(UUID.self, forKey: .id)
        name = try container.decode(String.self, forKey: .name)
        type = try container.decode(DatabaseType.self, forKey: .type)
        host = try container.decode(String.self, forKey: .host)
        port = try container.decode(Int.self, forKey: .port)
        username = try container.decode(String.self, forKey: .username)
        database = try container.decode(String.self, forKey: .database)
        if let decodedColor = try container.decodeIfPresent(ConnectionColor.self, forKey: .color) {
            color = decodedColor
        } else if let legacyTag = try container.decodeIfPresent(String.self, forKey: .colorTag) {
            color = ConnectionColor(storedValue: legacyTag)
        } else {
            color = .none
        }
        iconName = try container.decodeIfPresent(String.self, forKey: .iconName)
        isReadOnly = try container.decodeIfPresent(Bool.self, forKey: .isReadOnly) ?? false
        if let exact = try container.decodeIfPresent(SafeModeLevel.self, forKey: .exactSafeModeLevel) {
            safeModeLevel = exact
        } else if let level = try container.decodeIfPresent(SafeModeLevel.self, forKey: .safeModeLevel) {
            safeModeLevel = level
        } else {
            safeModeLevel = isReadOnly ? .readOnly : .off
        }
        queryTimeoutSeconds = try container.decodeIfPresent(Int.self, forKey: .queryTimeoutSeconds)
            .flatMap { Self.queryTimeoutSecondsRange.contains($0) ? $0 : nil }
        additionalFields = try container.decodeIfPresent([String: String].self, forKey: .additionalFields) ?? [:]
        sshEnabled = try container.decodeIfPresent(Bool.self, forKey: .sshEnabled) ?? false
        sshConfiguration = try container.decodeIfPresent(SSHConfiguration.self, forKey: .sshConfiguration)
        sshProfileId = try? container.decodeIfPresent(UUID.self, forKey: .sshProfileId)
        clearsSSHProfileLink = (try? container.decodeIfPresent(Bool.self, forKey: .clearsSSHProfileLink)) ?? false
        sshRoute = try? container.decodeIfPresent(PublishedSSHRoute.self, forKey: .sshRoute)
        sslEnabled = try container.decodeIfPresent(Bool.self, forKey: .sslEnabled) ?? false
        sslConfiguration = try container.decodeIfPresent(SSLConfiguration.self, forKey: .sslConfiguration)
        groupId = try container.decodeIfPresent(UUID.self, forKey: .groupId)
        projectId = try container.decodeIfPresent(UUID.self, forKey: .projectId)
        let decodedTagIds = try container.decodeIfPresent([UUID].self, forKey: .tagIds) ?? []
        if decodedTagIds.isEmpty {
            tagIds = try container.decodeIfPresent(UUID.self, forKey: .tagId).map { [$0] } ?? []
        } else {
            tagIds = decodedTagIds
        }
        sortOrder = try container.decodeIfPresent(Int.self, forKey: .sortOrder) ?? 0
        isFavorite = try container.decodeIfPresent(Bool.self, forKey: .isFavorite) ?? false
        isSample = try container.decodeIfPresent(Bool.self, forKey: .isSample) ?? false
        adoptConfigurationSwitches()
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encode(name, forKey: .name)
        try container.encode(type, forKey: .type)
        try container.encode(host, forKey: .host)
        try container.encode(port, forKey: .port)
        try container.encode(username, forKey: .username)
        try container.encode(database, forKey: .database)
        try container.encode(color, forKey: .color)
        try container.encodeIfPresent(iconName, forKey: .iconName)
        try container.encode(isReadOnly, forKey: .isReadOnly)
        // The previous stable reads this file and has three levels; a level it has no case for also goes in a key it skips.
        if encoder.userInfo[.deviceLibraryFile] as? Bool == true {
            try container.encode(safeModeLevel.previousStableValue, forKey: .safeModeLevel)
            if safeModeLevel.previousStableValue != safeModeLevel.rawValue {
                try container.encode(safeModeLevel, forKey: .exactSafeModeLevel)
            }
        } else {
            try container.encode(safeModeLevel, forKey: .safeModeLevel)
        }
        try container.encodeIfPresent(queryTimeoutSeconds, forKey: .queryTimeoutSeconds)
        try container.encode(additionalFields, forKey: .additionalFields)
        try container.encode(sshEnabled, forKey: .sshEnabled)
        try container.encodeIfPresent(sshConfiguration, forKey: .sshConfiguration)
        try container.encodeIfPresent(sshProfileId, forKey: .sshProfileId)
        if clearsSSHProfileLink {
            try container.encode(clearsSSHProfileLink, forKey: .clearsSSHProfileLink)
        }
        try container.encodeIfPresent(sshRoute, forKey: .sshRoute)
        try container.encode(sslEnabled, forKey: .sslEnabled)
        try container.encodeIfPresent(sslConfiguration, forKey: .sslConfiguration)
        try container.encodeIfPresent(groupId, forKey: .groupId)
        try container.encodeIfPresent(projectId, forKey: .projectId)
        if !tagIds.isEmpty {
            try container.encode(tagIds, forKey: .tagIds)
        }
        try container.encode(sortOrder, forKey: .sortOrder)
        try container.encode(isFavorite, forKey: .isFavorite)
        if isSample {
            try container.encode(isSample, forKey: .isSample)
        }
    }
}

public extension DatabaseConnection {
    // The Mac keeps both switches inside the configurations and never writes these two fields, so a configuration that
    // carries a switch decides. A copy stored before this read them the other way and heals on load.
    mutating func adoptConfigurationSwitches() {
        if let enabled = sshConfiguration?.macEnabled {
            sshEnabled = enabled
        }
        if let ssl = sslConfiguration {
            sslEnabled = ssl.mode != .disable
        }
    }
}
