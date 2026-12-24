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

    @Test("Under Reduce Motion tiles settle after a scroll in one step, with nothing in between")
    func reducedMotionSettlesAtOnce() async throws {
        let entries = (0..<30).map { entry(name: "connection \($0)") }
        let host = StubRailHost(selectedConnectionId: entries[0].workspace.connectionId)
        let stage = try RailStage(entries: entries, host: host, width: WorkspaceRailMetrics.medium.minimumWidth)
        defer { stage.tearDown() }
        stage.rail.reducesMotion = { true }
        try #require(stage.rail.presentation == .tiles)
        let outline = try #require(stage.scrollView.documentView as? WorkspaceRailOutlineView)
        let clip = stage.scrollView.contentView

        // Not the middle of the row: a 1x screen rounds a half point, and the row's two edges are equally near there.
        let row = outline.rect(ofRow: 5)
        let away = (row.minY + row.height / 4).rounded()
        let settled = outline.scrollGeometry(viewportHeight: clip.bounds.height)
            .settledOrigin(proposed: away, selectedRow: outline.selectedRow >= 0 ? outline.selectedRow : nil)
        try #require(abs(settled - away) > 5)

        var origins: [CGFloat] = []
        let observer = NotificationCenter.default.publisher(for: NSView.boundsDidChangeNotification, object: clip)
            .sink { _ in
                MainActor.assumeIsolated { origins.append(clip.bounds.origin.y) }
            }
        defer { observer.cancel() }
        clip.scroll(to: NSPoint(x: 0, y: away))

        try await waitUntil { abs(clip.bounds.origin.y - settled) <= 0.5 }
        let between = (min(away, settled) + 0.5)..<(max(away, settled) - 0.5)
        #expect(!origins.contains { between.contains($0) }, "\(origins)")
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

    init(entries: [WorkspaceRailEntry], host: StubRailHost, width: CGFloat = WorkspaceRailMetrics.defaultWidth) throws {
        self.host = host
        rail = WorkspaceRailViewController(entries: { entries })
        rail.host = host
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: 300),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentViewController = rail
        window.setContentSize(NSSize(width: width, height: 300))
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
