//
//  DashboardTile.swift
//  TablePro
//

import Foundation

struct DashboardTile: Codable, Equatable, Identifiable, Sendable {
    let id: UUID
    let favoriteId: UUID
    var interval: DashboardTileInterval
    var size: DashboardTileSize

    init(
        id: UUID = UUID(),
        favoriteId: UUID,
        interval: DashboardTileInterval = .dashboard,
        size: DashboardTileSize = .small
    ) {
        self.id = id
        self.favoriteId = favoriteId
        self.interval = interval
        self.size = size
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(UUID.self, forKey: .id)
        favoriteId = try container.decode(UUID.self, forKey: .favoriteId)
        // A value a newer build added must not drop the whole layout.
        let seconds = try container.decodeIfPresent(Int.self, forKey: .interval) ?? 0
        interval = DashboardTileInterval(rawValue: seconds) ?? .dashboard
        size = (try? container.decodeIfPresent(String.self, forKey: .size)).flatMap(DashboardTileSize.init(rawValue:)) ?? .small
    }
}

// The sizes of a Mac desktop widget, in grid cells: Small 1x1, Medium 2x1, Large 2x2, Extra Large 4x2.
enum DashboardTileSize: String, Codable, CaseIterable, Identifiable, Sendable {
    case small
    case medium
    case large
    case extraLarge

    var id: String { rawValue }

    var columns: Int {
        switch self {
        case .small: return 1
        case .medium, .large: return 2
        case .extraLarge: return 4
        }
    }

    var rows: Int {
        switch self {
        case .small, .medium: return 1
        case .large, .extraLarge: return 2
        }
    }

    var displayLabel: String {
        switch self {
        case .small: return String(localized: "Small")
        case .medium: return String(localized: "Medium")
        case .large: return String(localized: "Large")
        case .extraLarge: return String(localized: "Extra Large")
        }
    }
}

/// Only ever slower than the dashboard: an expensive count should not run every second.
enum DashboardTileInterval: Int, Codable, CaseIterable, Identifiable, Sendable {
    case dashboard = 0
    case oneMinute = 60
    case fiveMinutes = 300
    case fifteenMinutes = 900
    case oneHour = 3_600

    var id: Int { rawValue }

    var displayLabel: String {
        switch self {
        case .dashboard: return String(localized: "With the Dashboard")
        case .oneMinute: return String(localized: "Every Minute")
        case .fiveMinutes: return String(localized: "Every 5 Minutes")
        case .fifteenMinutes: return String(localized: "Every 15 Minutes")
        case .oneHour: return String(localized: "Every Hour")
        }
    }

    func isDue(lastRun: Date?, now: Date) -> Bool {
        guard self != .dashboard, let lastRun else { return true }
        // The cycle sleeps after its work, so a tick can land a little short of a whole minute.
        return now.timeIntervalSince(lastRun) >= TimeInterval(rawValue) - 1
    }
}

struct ServerDashboardTileLayout: Codable, Equatable, Sendable {
    var tiles: [DashboardTile]

    static let empty = ServerDashboardTileLayout(tiles: [])

    init(tiles: [DashboardTile]) {
        self.tiles = tiles
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        tiles = try container.decodeIfPresent([DashboardTile].self, forKey: .tiles) ?? []
    }
}
