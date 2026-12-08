//
//  EditorTabSelectionSurface.swift
//  TablePro
//

import AppKit
import SwiftUI

// The one check for the selected tab's surface: Liquid Glass from macOS 26, the system material in the same capsule
// before. The glass and its container live inside the scrolling run: a container outside the scroll view draws its
// glass past the clip.
@MainActor
internal enum EditorTabSelectionSurface {
    internal static func makeSelection() -> NSView {
        if #available(macOS 26.0, *) {
            let glass = NSGlassEffectView()
            glass.style = .regular
            glass.cornerRadius = EditorTabStripLayout.tabHeight / 2
            return glass
        }
        let host = NSHostingView(rootView: EditorTabLegacySelection())
        host.sizingOptions = []
        return host
    }

    internal static func makeContainer(holding selection: NSView) -> NSView {
        let content = EditorTabDocumentView()
        content.autoresizingMask = [.width, .height]
        content.addSubview(selection)
        guard #available(macOS 26.0, *) else { return content }
        let container = NSGlassEffectContainerView()
        container.contentView = content
        return container
    }
}

// Reduce Transparency and Increase Contrast turn it solid through `themeMaterial`, as glass does by itself.
private struct EditorTabLegacySelection: View {
    var body: some View {
        Color.clear
            .themeMaterial(.toolbar, .regularMaterial, in: Capsule())
            .accessibilityHidden(true)
    }
}
