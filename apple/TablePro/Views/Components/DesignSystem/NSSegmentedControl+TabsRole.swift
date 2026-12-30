//
//  NSSegmentedControl+TabsRole.swift
//  TablePro
//

import AppKit

extension NSSegmentedControl {
    // Returns whether the control took the tabs role, so a caller can pick the size that role is drawn at.
    @discardableResult
    func adoptTabsRole(inToolbar: Bool = false) -> Bool {
        #if SDK_MACOS_27
        if #available(macOS 27.0, *) {
            role = .tabs
            return true
        }
        #endif
        // macOS 26 fills the selected segment with the accent color outside a toolbar, where it reads as a value.
        if !inToolbar, #available(macOS 26.0, *) {
            selectedSegmentBezelColor = .unemphasizedSelectedContentBackgroundColor
        }
        return false
    }
}
