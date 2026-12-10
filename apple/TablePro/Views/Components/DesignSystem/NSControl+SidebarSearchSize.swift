//
//  NSControl+SidebarSearchSize.swift
//  TablePro
//

import AppKit

extension NSControl.ControlSize {
    static var sidebarSearchField: NSControl.ControlSize {
        if #available(macOS 26.0, *) {
            return .large
        }
        return .regular
    }
}
