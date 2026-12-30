//
//  ContentWindowUndoTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct ContentWindowUndoTests {
    private final class Delegate: NSObject, NSWindowDelegate {
        var history: UndoManager?

        func windowWillReturnUndoManager(_ window: NSWindow) -> UndoManager? { history }
    }

    @Test("A window asked for its undo manager too early still hands out its delegate's later")
    func askedEarly() {
        let window = ContentWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        let list = NSView()
        window.contentView?.addSubview(list)
        _ = window.undoManager
        let delegate = Delegate()
        window.delegate = delegate
        _ = window.undoManager
        let first = UndoManager()
        let second = UndoManager()

        delegate.history = first
        #expect(window.undoManager === first)
        #expect(list.undoManager === first)

        delegate.history = second
        #expect(list.undoManager === second)
    }

    @Test("A connection window's sidebar registers undo on its connection's history")
    func connectionWindow() throws {
        let fixture = try OffscreenConnectionWindow(
            size: CGSize(width: 1_100, height: 700), connectedTo: TestFixtures.makeConnection(name: "Undo")
        )
        defer { fixture.tearDown() }

        #expect(fixture.window.undoManager === fixture.workspace.undoManager)
        #expect(fixture.split.view.undoManager === fixture.workspace.undoManager)
    }
}
