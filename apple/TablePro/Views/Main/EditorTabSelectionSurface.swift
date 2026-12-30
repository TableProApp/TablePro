//
//  EditorTabSelectionSurface.swift
//  TablePro
//

import AppKit

// The selected tab's Liquid Glass. The glass and its container live inside the scrolling run: a container outside the
// scroll view draws its glass past the clip.
@available(macOS 26.0, *)
@MainActor
internal enum EditorTabSelectionSurface {
    internal static func makeSelection() -> NSView {
        let glass = NSGlassEffectView()
        glass.style = .regular
        glass.cornerRadius = EditorTabStripLayout.tabHeight / 2
        return glass
    }

    internal static func makeContainer(holding selection: NSView) -> NSView {
        let content = EditorTabDocumentView()
        content.autoresizingMask = [.width, .height]
        content.addSubview(selection)
        let container = NSGlassEffectContainerView()
        container.contentView = content
        return container
    }
}
