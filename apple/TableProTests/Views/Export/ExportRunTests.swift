import AppKit
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct ExportRunTests {
    @Test("Stop ends the replace question, which then replaces nothing")
    func stopEndsTheQuestion() async throws {
        let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let run = ExportRun()
        let answer = Task { await run.confirms(AlertContent(title: "Replace?", kind: .loss("Replace")), in: window) }
        try await waitUntil { window.attachedSheet != nil }

        run.stop()

        #expect(await answer.value == false)
        #expect(window.attachedSheet == nil)
        #expect(await run.confirms(AlertContent(title: "Again?", kind: .loss("Replace")), in: window) == false)
    }
}
