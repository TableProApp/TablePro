//
//  FeatureTipViews.swift
//  TablePro
//

import SwiftUI
import TipKit

@available(macOS 14.0, *)
internal struct FeatureTipInline<TipType: Tip>: View {
    let tip: TipType

    var body: some View {
        if FeatureTipsBootstrap.allows(tip.id) {
            TipView(tip)
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
        }
    }
}

@available(macOS 14.0, *)
internal struct FeatureTipPopoverAnchor<TipType: Tip>: ViewModifier {
    let tip: TipType
    let isEnabled: Bool
    let arrowEdge: Edge

    func body(content: Content) -> some View {
        if isEnabled, FeatureTipsBootstrap.allows(tip.id) {
            content.popoverTip(tip, arrowEdge: arrowEdge)
        } else {
            content
        }
    }
}

internal enum FeatureTipShortcut {
    @MainActor
    static func display(for action: ShortcutAction) -> String? {
        AppSettingsManager.shared.keyboard.shortcut(for: action)?.displayString
    }
}

internal extension View {
    // On the pending bar's Save, which sits under the rows, so it opens upward.
    @ViewBuilder
    func unsavedEditsTipAnchor(isEnabled: Bool) -> some View {
        if #available(macOS 14.0, *) {
            modifier(FeatureTipPopoverAnchor(tip: UnsavedEditsTip(), isEnabled: isEnabled, arrowEdge: .bottom))
        } else {
            self
        }
    }

    // TipKit is macOS 14; older systems get the view unchanged. Anchored on the results' bottom bar, so it opens upward.
    @ViewBuilder
    func historyTipAnchor(isEnabled: Bool) -> some View {
        if #available(macOS 14.0, *) {
            modifier(FeatureTipPopoverAnchor(
                tip: FindPastQueriesTip(shortcut: FeatureTipShortcut.display(for: .toggleHistory)),
                isEnabled: isEnabled,
                arrowEdge: .bottom
            ))
        } else {
            self
        }
    }
}
