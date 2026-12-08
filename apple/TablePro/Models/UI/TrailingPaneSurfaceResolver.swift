//
//  TrailingPaneSurfaceResolver.swift
//  TablePro
//

import Foundation

// Which surface the window's trailing pane draws, and which ones the user may pick.
internal enum TrailingPaneSurfaceResolver {
    internal static func resolve(stored: TrailingPaneSurface, isAIEnabled: Bool) -> TrailingPaneSurface {
        TrailingPaneSurface.resolved(stored, isAIEnabled: isAIEnabled)
    }

    // A command that revealed the pane for a surface the settings rule out would open a column showing another one.
    internal static func draws(_ surface: TrailingPaneSurface, isAIEnabled: Bool) -> Bool {
        resolve(stored: surface, isAIEnabled: isAIEnabled) == surface
    }

    internal static func selectable(isAIEnabled: Bool) -> [TrailingPaneSurface] {
        isAIEnabled ? [.inspector, .assistant] : [.inspector]
    }
}
