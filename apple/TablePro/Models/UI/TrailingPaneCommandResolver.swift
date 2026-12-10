//
//  TrailingPaneCommandResolver.swift
//  TablePro
//

import Foundation

// What the trailing-pane commands say, do and allow, decided from the surface the pane actually draws. The View
// menu, the toolbar and the focus commands all read it.
internal enum TrailingPaneCommandResolver {
    internal struct Context: Equatable {
        internal let storedSurface: TrailingPaneSurface
        internal let isPaneOpen: Bool
        internal let isAIEnabled: Bool
        // Opening a surface needs content behind it; closing a pane left open over a dropped connection does not.
        internal let hasContent: Bool

        internal init(
            storedSurface: TrailingPaneSurface,
            isPaneOpen: Bool,
            isAIEnabled: Bool,
            hasContent: Bool
        ) {
            self.storedSurface = storedSurface
            self.isPaneOpen = isPaneOpen
            self.isAIEnabled = isAIEnabled
            self.hasContent = hasContent
        }

        internal var drawnSurface: TrailingPaneSurface {
            TrailingPaneSurfaceResolver.resolve(stored: storedSurface, isAIEnabled: isAIEnabled)
        }

        internal func isShowing(_ surface: TrailingPaneSurface) -> Bool {
            isPaneOpen && drawnSurface == surface
        }
    }

    internal enum Effect: Equatable {
        case reveal(TrailingPaneSurface)
        case hide
    }

    internal struct Reveal: Equatable {
        internal let opensPane: Bool
        internal let storesChoice: Bool
    }

    // MARK: - Asking for a Surface

    internal static func reveal(_ surface: TrailingPaneSurface, _ context: Context) -> Reveal {
        let isDrawn = TrailingPaneSurfaceResolver.draws(surface, isAIEnabled: context.isAIEnabled)
        return Reveal(opensPane: isDrawn, storesChoice: isDrawn)
    }

    // A grid click is a suggestion, so it never stores anything. It reads the stored surface, since a collapsed
    // pane left on the assistant shows nothing and must not open on the inspector.
    internal static func revealsForSelection(_ context: Context) -> Bool {
        context.drawnSurface == .inspector && !context.isPaneOpen
    }

    // MARK: - The Pane Toggle

    internal static func paneToggleTitle(_ context: Context) -> String {
        context.isShowing(.inspector)
            ? String(localized: "Hide Inspector")
            : String(localized: "Show Inspector")
    }

    // Over the other surface it swaps rather than closes.
    internal static func paneToggle(_ context: Context) -> Effect {
        context.isShowing(.inspector) ? .hide : .reveal(.inspector)
    }

    internal static func canTogglePane(_ context: Context) -> Bool {
        context.hasContent || context.isPaneOpen
    }

    // MARK: - The Assistant

    internal static func assistantToggleTitle(_ context: Context) -> String {
        context.isShowing(.assistant) ? String(localized: "Hide Assistant") : String(localized: "Show Assistant")
    }

    internal static func assistantToggle(_ context: Context) -> Effect? {
        if context.isShowing(.assistant) { return .hide }
        guard context.isAIEnabled, context.hasContent else { return nil }
        return .reveal(.assistant)
    }

    internal static func canToggleAssistant(_ context: Context) -> Bool {
        assistantToggle(context) != nil
    }

    // MARK: - Focus

    internal static func inspectorFocus(_ context: Context) -> TrailingPaneSurface? {
        canTogglePane(context) ? .inspector : nil
    }

    internal static func assistantFocus(_ context: Context) -> TrailingPaneSurface? {
        canToggleAssistant(context) ? .assistant : nil
    }
}
