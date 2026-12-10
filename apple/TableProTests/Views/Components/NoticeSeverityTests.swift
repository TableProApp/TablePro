//
//  NoticeSeverityTests.swift
//  TableProTests
//

@testable import TablePro
import Testing

@MainActor
struct NoticeSeverityTests {
    // Nothing is told by color alone: an error and a warning differ by shape too.
    @Test("Every severity draws its own symbol")
    func distinctSymbols() {
        let symbols = [NoticeSeverity.warning, .error, .success, .info].map(\.symbolName)
        #expect(Set(symbols).count == symbols.count)
        #expect(NoticeSeverity.error.symbolName == "xmark.octagon.fill")
        #expect(NoticeSeverity.warning.symbolName == "exclamationmark.triangle.fill")
    }

    @Test("A notice says its severity in words and keeps at most two actions")
    func noticeContent() {
        let actions = (0..<4).map { index in PaneAction("Action \(index)") {} }
        let content = NoticeBarContent(severity: .error, message: "Syntax Error", detail: "near FORM", actions: actions)
        #expect(content.actions.count == NoticeBarContent.maximumActions)
        #expect(content.accessibilityLabel == "Error, Syntax Error, near FORM")
        #expect(NoticeBarContent(severity: .info, message: "Transaction Open", detail: "").detail == nil)
    }
}
