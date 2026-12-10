//
//  NSSegmentedControl+TabsRole.swift
//  TablePro
//

import AppKit

extension NSSegmentedControl {
    // Returns whether the control took the tabs role, so a caller can pick the size that role is drawn at.
    @discardableResult
    func adoptTabsRole() -> Bool {
        #if SDK_MACOS_27
        if #available(macOS 27.0, *) {
            role = .tabs
            return true
        }
        #endif
        return false
    }
}
