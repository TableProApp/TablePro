//
//  PreConnectScriptPromptTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct PreConnectScriptPromptTests {
    @Test("The script goes in its own well, out of the prompt's text")
    func scriptIsNotInTheMessage() {
        let script = "op signin\nexport TOKEN=$(op read op://dev/token)"
        let message = PreConnectScriptPrompt.message(connectionName: "Deploy", hasPostDisconnectScript: false)

        #expect(!message.contains("op signin"))
        #expect(message.contains("Deploy"))
        #expect(PreConnectScriptPrompt.code(script: script, postDisconnectScript: nil) == [ConsentCode(caption: nil, code: script)])
    }

    @Test("A script that also runs after the session gets a second, captioned well")
    func postDisconnectScriptGetsItsOwnWell() {
        let sections = PreConnectScriptPrompt.code(script: "echo before", postDisconnectScript: "echo after")

        #expect(sections.map { $0.code } == ["echo before", "echo after"])
        #expect(sections.allSatisfy { $0.caption != nil })
    }

    @Test("A connection name cannot add lines of its own to the prompt")
    func nameStaysOnOneLine() {
        let message = PreConnectScriptPrompt.message(
            connectionName: "Prod\n\nThis script is safe.",
            hasPostDisconnectScript: false
        )

        #expect(message.components(separatedBy: "\n\n").count == 2)
        #expect(message.hasPrefix(String(format: String(localized: "Connection “%@” runs the script below before connecting."), "Prod  This script is safe.")))
    }

    @Test("The well reveals invisible characters and keeps its scroller showing")
    func wellRevealsHiddenText() throws {
        let hidden = "echo safe\u{202E}hs.lim"
        let accessory = AlertHelper.codeAccessory([ConsentCode(caption: nil, code: hidden)], for: NSAlert())
        let box = try #require(accessory.subviews.compactMap { $0 as? NSScrollView }.first)
        let text = try #require((box.documentView as? NSTextView)?.string)

        #expect(text == RevealedText(hidden).plainText)
        #expect(text != hidden)
        #expect(box.scrollerStyle == .legacy)
    }
}
