//
//  ServerDashboardModels.swift
//  TablePro
//

import Combine
import Foundation
import TableProUIModels

// MARK: - Dashboard Panel

enum DashboardPanel: Hashable {
    case activeSessions
    case serverMetrics
    case slowQueries
}

// MARK: - Dashboard Session

// What a session is doing, as its provider reads the engine's own words; the State column still shows those words.
enum DashboardSessionActivity: Equatable {
    case running
    case idle
    case idleInTransaction
    case waiting
    case other
}

struct DashboardSession: Identifiable, Equatable {
    let id: String
    let user: String
    let database: String
    let state: String
    let durationSeconds: Int
    let duration: String
    let query: String
    var canKill: Bool = true
    var canCancel: Bool = true
    var activity: DashboardSessionActivity = .other
}

// MARK: - Dashboard Metric

struct DashboardMetric: Identifiable, Equatable {
    let id: String
    let label: String
    let value: String
    let unit: String
    let icon: String
}

// MARK: - Dashboard Slow Query

struct DashboardSlowQuery: Identifiable {
    let id = UUID()
    let duration: String
    let query: String
    let user: String
    let database: String

    func hasSameContent(as other: DashboardSlowQuery) -> Bool {
        duration == other.duration && query == other.query && user == other.user && database == other.database
    }
}

struct DashboardBoard {
    var sessions: [DashboardSession] = []
    var metrics: [DashboardMetric] = []
    var slowQueries: [DashboardSlowQuery] = []
    var panelErrors: [DashboardPanel: String] = [:]
    // The panels a read has landed for, so an empty list reads as empty rather than as still loading.
    var loadedPanels: Set<DashboardPanel> = []

    func hasSameContent(as other: DashboardBoard) -> Bool {
        sessions == other.sessions
            && metrics == other.metrics
            && panelErrors == other.panelErrors
            && loadedPanels == other.loadedPanels
            && slowQueries.elementsEqual(other.slowQueries, by: { $0.hasSameContent(as: $1) })
    }

    func state(of panel: DashboardPanel) -> ToolPanelState {
        let isEmpty = switch panel {
        case .activeSessions: sessions.isEmpty
        case .serverMetrics: metrics.isEmpty
        case .slowQueries: slowQueries.isEmpty
        }
        return ToolPanelState.resolve(hasLoaded: loadedPanels.contains(panel), isEmpty: isEmpty, failure: panelErrors[panel])
    }
}

@MainActor
final class DashboardRefreshStatus: ObservableObject {
    @Published var isRefreshing = false
    @Published var lastRefreshDate: Date?
}
