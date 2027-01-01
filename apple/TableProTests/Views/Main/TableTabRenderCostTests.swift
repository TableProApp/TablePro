import AppKit
import Darwin
import SwiftUI
import Testing

@testable import TablePro

// The old table tab rendered through `.view(AnyView(wholeTree))`, so each editor-area pass reassigned one
// hosting root and re-laid-out the bars and the grid. The tableTab path holds the content host while its
// token is unchanged, so a selection or status pass touches only the status leaf. This holds that a
// selection pass costs the main thread less than the whole-tree reassign did, with the same content.
// Serialized: it reads the main thread's CPU time, which a case beside it would add to.
@MainActor
@Suite(.serialized)
struct TableTabRenderCostTests {
    private final class Flags {}

    // CI logs only an issue's first line, which has an error's text and not an expectation's comment.
    private struct CutTooSmall: Error, CustomStringConvertible {
        let new: Double
        let old: Double

        var description: String { "A selection pass took \(new) ms with tableTab and \(old) ms with the whole tree" }
    }

    private let contentToken = TableTabContentToken(
        tabId: UUID(),
        content: .grid,
        gridPresentation: nil,
        standsInForGrid: false
    )

    private func input(_ content: EditorAreaContent, _ flags: Flags) -> EditorAreaInput {
        EditorAreaInput(content: content)
    }

    private func body() -> AnyView {
        AnyView(
            VStack(spacing: 0) {
                ForEach(0..<160, id: \.self) { row in
                    HStack(spacing: 0) {
                        ForEach(0..<8, id: \.self) { column in
                            Text("r\(row)c\(column)").frame(width: 90, alignment: .leading)
                        }
                    }
                }
            }
        )
    }

    private func status(_ selected: Int) -> AnyView {
        AnyView(Text("rows selected: \(selected)").frame(maxWidth: .infinity, alignment: .leading))
    }

    private func wholeTree(_ selected: Int, content: AnyView) -> EditorAreaContent {
        .view(AnyView(
            VStack(spacing: 0) {
                Text("preview tip")
                Divider()
                content
                Divider()
                status(selected)
            }
        ))
    }

    private func tableTab(_ selected: Int, content: AnyView) -> EditorAreaContent {
        .tableTab(TableTabInput(
            contentToken: contentToken,
            featureTip: AnyView(Text("preview tip")),
            resultSetBar: nil,
            errorBanner: nil,
            outdatedNotice: nil,
            filterChrome: nil,
            content: content,
            statusBar: status(selected)
        ))
    }

    private static func mainThreadCPUMilliseconds() -> Double {
        var info = thread_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout<thread_basic_info>.size / MemoryLayout<natural_t>.size)
        let thread = pthread_mach_thread_np(pthread_self())
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                thread_info(thread, thread_flavor_t(THREAD_BASIC_INFO), $0, &count)
            }
        }
        guard result == KERN_SUCCESS else { return 0 }
        return Double(info.user_time.seconds + info.system_time.seconds) * 1_000
            + Double(info.user_time.microseconds + info.system_time.microseconds) / 1_000
    }

    private func lay(out area: EditorAreaController) {
        area.root.view.frame = NSRect(x: 0, y: 0, width: 1_200, height: 800)
        area.root.view.layoutSubtreeIfNeeded()
    }

    private func passCost(_ content: EditorAreaContent, flags: Flags, area: EditorAreaController) -> Double {
        let root = area.root.view
        let start = Self.mainThreadCPUMilliseconds()
        area.apply(input(content, flags))
        root.layoutSubtreeIfNeeded()
        root.displayIfNeeded()
        return Self.mainThreadCPUMilliseconds() - start
    }

    @Test("A selection pass costs the main thread less than the whole-tree reassign, same content")
    func selectionPassCostsLessThanWholeTree() {
        let content = body()

        let oldFlags = Flags()
        let oldArea = EditorAreaController(input: input(wholeTree(0, content: content), oldFlags))
        defer { oldArea.teardown() }
        lay(out: oldArea)

        let newFlags = Flags()
        let newArea = EditorAreaController(input: input(tableTab(0, content: content), newFlags))
        defer { newArea.teardown() }
        lay(out: newArea)

        // One of each in turn, and the lowest of each: a burst on the runner only adds, and hits both sides.
        var old = Double.infinity
        var new = Double.infinity
        for selected in 1...40 {
            old = min(old, passCost(wholeTree(selected, content: content), flags: oldFlags, area: oldArea))
            new = min(new, passCost(tableTab(selected, content: content), flags: newFlags, area: newArea))
        }

        // Measured ~0.4 ms vs ~2.0 ms on an M4 Pro with this stand-in content; the real grid is heavier, so the
        // real cut is larger. Both sides move together on a slow runner, so the bound is a ratio, not an absolute.
        if new >= old / 2 {
            Issue.record(CutTooSmall(new: new, old: old))
        }
    }
}
