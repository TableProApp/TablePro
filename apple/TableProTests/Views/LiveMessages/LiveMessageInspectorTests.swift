import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct LiveMessageInspectorTests {
    @Test("A JSON payload reads indented in the inspector; any other text as it arrived")
    func readablePayload() {
        #expect(LiveMessagePayloadText.readable(#"{"b":1,"a":"x"}"#) == "{\n  \"a\" : \"x\",\n  \"b\" : 1\n}")
        #expect(LiveMessagePayloadText.readable("order 42 shipped") == "order 42 shipped")
        #expect(LiveMessagePayloadText.readable("42") == "42")
    }

    @Test("Listening starts as Console's Start does")
    func startTitles() {
        #expect(LiveMessageKindText.startTitle(.notifications) == String(localized: "Start Listening"))
        #expect(LiveMessageKindText.startTitle(.topics) == String(localized: "Start Following"))
    }
}
