//
//  WindowTabGroupingTests.swift
//  TableProTests
//

import AppKit
import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct WindowTabGroupingTests {
    // The rail switches connections and the editor strip switches tabs; a native tab bar would be a third switcher.
    @Test("A connection window never joins a window tab group")
    func connectionWindowNeverTabs() {
        let window = TabWindowController.makeEditorWindow()
        window.isReleasedWhenClosed = false
        defer { window.orderOut(nil) }
        #expect(window.tabbingMode == .disallowed)
    }

    @Test("A main window is recognised by its identifier prefix")
    func mainWindowIdentification() {
        let window = NSWindow()
        window.identifier = NSUserInterfaceItemIdentifier("main")
        #expect(WindowManager.isMainWindow(window))

        window.identifier = NSUserInterfaceItemIdentifier("main-inspector")
        #expect(WindowManager.isMainWindow(window))

        window.identifier = NSUserInterfaceItemIdentifier("welcome")
        #expect(WindowManager.isMainWindow(window) == false)
    }
}
