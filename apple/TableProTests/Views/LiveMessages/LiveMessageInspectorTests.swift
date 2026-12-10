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

    @Test("The inspector shows the time in this Mac's format; Copy and Export keep ISO 8601")
    func inspectorTimeIsLocal() {
        let date = Date(timeIntervalSince1970: 1_800_000_000.725)
        #expect(LiveMessagePayloadText.timeText(date) != LiveMessageExport.timeText(date))
        #expect(LiveMessagePayloadText.timeText(date).contains(date.formatted(.dateTime.year())))
    }

    @Test("Listening starts as Console's Start does")
    func startTitles() {
        #expect(LiveMessageKindText.startTitle(.notifications) == String(localized: "Start Listening"))
        #expect(LiveMessageKindText.startTitle(.topics) == String(localized: "Start Following"))
    }
}
