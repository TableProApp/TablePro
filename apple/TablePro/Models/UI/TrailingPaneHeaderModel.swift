//
//  TrailingPaneHeaderModel.swift
//  TablePro
//

import Foundation

// The command groups of a surface's header menu, drawn in this order with a separator between each.
internal enum TrailingPaneMenuSection: Hashable {
    // Copy Visible, the expansion commands and Always Expand Foreign Keys act on the JSON rendering alone.
    case jsonReading
    // Copy Node Details and Copy Operation, for the step the inspector shows.
    case queryPlanStep
    case conversations
    // Kept apart from the conversations because it deletes.
    case clearRecents
}

// Each surface draws its own header, since `WorkspacePanes` parents one surface's controller at a time; this one
// value keeps the two the same shape.
internal struct TrailingPaneHeaderModel: Equatable {
    internal let surface: TrailingPaneSurface
    internal let segments: [TrailingPaneSurface]
    internal let menuSections: [TrailingPaneMenuSection]

    // `hasContent` is false over a connection that is not up: every command acts on something the window lacks then.
    // `inspectorRendering` is nil when the selection has one rendering only, so no JSON command is offered over it.
    internal init(
        surface: TrailingPaneSurface,
        isAIEnabled: Bool,
        inspectorRendering: InspectorViewMode? = nil,
        showsQueryPlan: Bool = false,
        hasContent: Bool = true
    ) {
        self.surface = surface
        self.segments = TrailingPaneSurfaceResolver.selectable(isAIEnabled: isAIEnabled)
        self.menuSections = hasContent
            ? Self.sections(for: surface, inspectorRendering: inspectorRendering, showsQueryPlan: showsQueryPlan)
            : []
    }

    // A single segment is a control with nothing to choose, so the header names the surface instead.
    internal var showsPicker: Bool {
        segments.count > 1 && segments.contains(surface)
    }

    internal var title: String {
        surface.localizedTitle
    }

    // The ellipsis carries no text, so this is both its accessibility name and its tooltip.
    internal var menuLabel: String {
        switch surface {
        case .inspector: String(localized: "Inspector Options")
        case .assistant: String(localized: "Assistant Options")
        }
    }

    private static func sections(
        for surface: TrailingPaneSurface,
        inspectorRendering: InspectorViewMode?,
        showsQueryPlan: Bool
    ) -> [TrailingPaneMenuSection] {
        switch surface {
        case .inspector where showsQueryPlan:
            [.queryPlanStep]
        case .inspector:
            inspectorRendering == .json ? [.jsonReading] : []
        case .assistant:
            [.conversations, .clearRecents]
        }
    }
}
