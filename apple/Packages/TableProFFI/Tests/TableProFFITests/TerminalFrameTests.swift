import TableProFFI
import TableProFFIC
import Testing

// terminal_abi.h as Swift reads it. build-core.sh builds the core without its terminal feature, so the same exports
// answer null and terminal.unavailable here; the layout does not depend on the feature.
struct TerminalFrameTests {
    @Test func theHeaderKeepsTheLayoutOfTheRustStructs() {
        #expect(MemoryLayout<TpTermFrame>.size == 112)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.foreground) == 32)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.text_len) == 84)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.row_data) == 88)
        #expect(MemoryLayout<TpTermFrame>.offset(of: \.text) == 104)
        #expect(MemoryLayout<TpTermRow>.size == 32)
        #expect(MemoryLayout<TpTermRow>.offset(of: \.y) == 16)
        #expect(MemoryLayout<TpTermCell>.size == 20)
        #expect(MemoryLayout<TpTermCell>.offset(of: \.flags) == 16)
        #expect(MemoryLayout<TpTermCell>.offset(of: \.width) == 18)
    }

    @Test func aCoreWithoutTheTerminalAnswersNullAndUnavailable() {
        var length: UInt64 = 7

        #expect(tablepro_terminal_view_fetch(nil) == nil)
        #expect(tablepro_terminal_view_announcement(nil, &length) == nil)
        #expect(length == 0)
        tablepro_terminal_view_free(nil)
        do {
            _ = try terminalCliGate(level: .silent)
            Issue.record("a core without the terminal answered a gate")
        } catch CoreError.Failed(let info) {
            #expect(info.code == "terminal.unavailable")
        } catch {
            Issue.record("unexpected error \(error)")
        }
    }
}
