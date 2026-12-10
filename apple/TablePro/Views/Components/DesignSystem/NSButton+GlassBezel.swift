//
//  NSButton+GlassBezel.swift
//  TablePro
//

import AppKit

enum GlassBezelShape: Equatable {
    case capsule
    case circle
}

extension NSButton {
    // `NSControl.BorderShape` is macOS 26 API, so callers name the shape through `GlassBezelShape`.
    func applyGlassBezel(
        _ shape: GlassBezelShape,
        glassControlSize: NSControl.ControlSize? = nil,
        fallback: NSButton.BezelStyle
    ) {
        if #available(macOS 26.0, *) {
            bezelStyle = .glass
            switch shape {
            case .capsule: borderShape = .capsule
            case .circle: borderShape = .circle
            }
            if let glassControlSize {
                controlSize = glassControlSize
            }
        } else {
            bezelStyle = fallback
        }
    }
}
