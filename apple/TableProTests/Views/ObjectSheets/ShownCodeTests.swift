//
//  ShownCodeTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProUIModels
import Testing

@MainActor
struct ShownCodeTests {
    private let code = ShownCode(text: "CREATE VIEW v AS SELECT 1", fileName: "public_v.sql", queryTabTitle: "public.v")

    @Test("A tab's shown code belongs to the pane that registered it, and an empty one is nothing to export")
    func registryOwnership() {
        let registry = ShownCodeRegistry()
        let tab = UUID()
        let first = UUID()
        let second = UUID()

        registry.show(code, forTab: tab, owner: first)
        #expect(registry.code(forTab: tab) == code)

        let later = ShownCode(text: "SELECT 2", fileName: "b.sql", queryTabTitle: "b")
        registry.show(later, forTab: tab, owner: second)
        registry.clear(tabId: tab, owner: first)
        #expect(registry.code(forTab: tab) == later)

        registry.show(ShownCode(text: "", fileName: "c.sql", queryTabTitle: "c"), forTab: tab, owner: second)
        #expect(registry.code(forTab: tab) == nil)

        #expect(registry.code(forTab: nil) == nil)
    }

    @Test("Save As writes the code shown, under the name it suggests")
    func exportWritesTheText() async {
        var suggested: String?
        var written: (String, URL)?
        let url = URL(fileURLWithPath: "/tmp/out.sql")
        let result = await ShownCodeExport.export(
            code,
            window: nil,
            chooseURL: { name in
                suggested = name
                return url
            },
            write: { text, target in written = (text, target) }
        )
        #expect(result == url)
        #expect(suggested == "public_v.sql")
        #expect(written?.0 == code.text)
        #expect(written?.1 == url)
    }

    @Test("Closing the save panel writes nothing")
    func exportCancelled() async {
        var wrote = false
        let result = await ShownCodeExport.export(
            code,
            window: nil,
            chooseURL: { _ in nil },
            write: { _, _ in wrote = true }
        )
        #expect(result == nil)
        #expect(!wrote)
    }

    @Test("A failed export names the file it could not write")
    func exportFailureNamesTheFile() {
        let error = CocoaError(.fileWriteNoPermission)
        let presentation = ShownCodeExport.failure(error, fileName: "orders.sql")
        #expect(presentation.title == String(format: String(localized: "Couldn't Export “%@”"), "orders.sql"))
        #expect(!presentation.message.isEmpty)
    }
}
