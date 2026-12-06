import AppKit
import Combine
import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProTestSupport
import Testing

@MainActor
struct WorkspaceRailControllerTests {
    @Test("A reload leaves a strip the user scrolled away from the active connection where it was")
    func reloadKeepsTheScrollPosition() async throws {
        let entries = (0..<30).map { entry(name: "connection \($0)") }
        let host = StubRailHost(selectedConnectionId: entries[0].workspace.connectionId)
        let stage = try RailStage(entries: entries, host: host)
        defer { stage.tearDown() }
        let reloadsBefore = stage.reloads

        let clip = stage.scrollView.contentView
        let away = min(600, stage.scrollView.documentView!.frame.height - clip.bounds.height)
        try #require(away > 100)
        clip.scroll(to: NSPoint(x: 0, y: away))
        stage.scrollView.reflectScrolledClipView(clip)

        AppEvents.shared.workspaceTabsChanged.send(())
        try await waitUntil { stage.reloads > reloadsBefore }

        #expect(clip.bounds.origin.y == away)
    }

    @Test("Escape during a drag marks it canceled, and reading the mark stops the watch")
    func escapeDuringADragCancelsIt() {
        let rail = WorkspaceRailViewController(entries: { [] })
        rail.isPrimaryButtonDown = { false }

        rail.beginWatchingForDragCancel()
        #expect(rail.isWatchingForDragCancel)
        rail.noteKeyDuringDrag(KeyCode.escape.rawValue)
        #expect(rail.takeDragCancel())
        #expect(!rail.isWatchingForDragCancel)

        rail.beginWatchingForDragCancel()
        rail.noteKeyDuringDrag(KeyCode.return.rawValue)
        #expect(!rail.takeDragCancel())
    }

    @Test("A drag that ends with the button still down counts as canceled")
    func heldButtonCancelsTheDrag() {
        let rail = WorkspaceRailViewController(entries: { [] })
        rail.isPrimaryButtonDown = { true }
        rail.beginWatchingForDragCancel()
        #expect(rail.takeDragCancel())
    }

    private func entry(name: String) -> WorkspaceRailEntry {
        var connection = TestFixtures.makeConnection(database: "app")
        connection.name = name
        return WorkspaceRailEntry(
            workspace: WorkspaceID(connectionId: connection.id, container: "app"),
            connection: connection,
            status: .connected,
            containerTarget: .database
        )
    }
}

@MainActor
private final class StubRailHost: WorkspaceRailHost {
    let selectedConnectionId: UUID?
    var hostedConnectionIds: [UUID] { selectedConnectionId.map { [$0] } ?? [] }

    init(selectedConnectionId: UUID?) {
        self.selectedConnectionId = selectedConnectionId
    }

    func selectHostedConnection(_ connectionId: UUID) {}
}

@MainActor
private final class RailStage {
    let window: NSWindow
    let rail: WorkspaceRailViewController
    let scrollView: NSScrollView
    private(set) var reloads = 0
    private let host: StubRailHost

    init(entries: [WorkspaceRailEntry], host: StubRailHost) throws {
        self.host = host
        rail = WorkspaceRailViewController(entries: { entries })
        rail.host = host
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: WorkspaceRailMetrics.defaultWidth, height: 300),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentViewController = rail
        window.orderFront(nil)
        window.layoutIfNeeded()
        scrollView = try #require(rail.view.firstDescendant(of: NSScrollView.self))
        rail.onEntryCountChange = { [weak self] _ in self?.reloads += 1 }
    }

    func tearDown() {
        window.orderOut(nil)
        window.contentViewController = nil
    }
}
