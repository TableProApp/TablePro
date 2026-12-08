//
//  AgentSessionStatus.swift
//  TablePro
//

import Foundation

internal enum AgentSessionStatus: String, Codable, Equatable, Sendable, CaseIterable {
    case working
    case waitingOnYou
    case queued
    case ready
    case stopped
    case failed

    internal var title: String {
        switch self {
        case .working: return String(localized: "Working")
        case .waitingOnYou: return String(localized: "Waiting on you")
        case .queued: return String(localized: "Queued")
        case .ready: return String(localized: "Ready")
        case .stopped: return String(localized: "Stopped")
        case .failed: return String(localized: "Failed")
        }
    }

    internal var symbolName: String {
        switch self {
        case .working: return "circle.dotted"
        case .waitingOnYou: return "hand.raised"
        case .queued: return "hourglass"
        case .ready: return "circle"
        case .stopped: return "pause.circle"
        case .failed: return "exclamationmark.triangle"
        }
    }

    internal var isBusy: Bool {
        self == .working || self == .waitingOnYou
    }

    internal var isEnded: Bool {
        self == .stopped || self == .failed
    }
}
