//
//  TrailingPaneSurface.swift
//  TablePro
//

import Foundation

internal enum TrailingPaneSurface: String, CaseIterable, Hashable {
    case inspector
    case assistant

    internal var localizedTitle: String {
        switch self {
        case .inspector: String(localized: "Inspector")
        case .assistant: String(localized: "Assistant")
        }
    }

    internal var symbolName: String {
        switch self {
        case .inspector: "info.circle"
        case .assistant: "sparkles"
        }
    }

    internal static func resolved(_ surface: TrailingPaneSurface, isAIEnabled: Bool) -> TrailingPaneSurface {
        guard isAIEnabled else {
            return surface == .inspector ? surface : .inspector
        }
        return surface
    }
}
