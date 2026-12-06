//
//  NSToolbarItem+ProminentStyle.swift
//  TablePro
//

import AppKit

extension NSToolbarItem {
    // Before macOS 26 there is no prominent item style. Weight comes from position and grouping
    // alone; a hand-tinted bezel would be chrome the system does not draw.
    func applyProminentStyle() {
        if #available(macOS 26.0, *) {
            style = .prominent
        }
    }
}
