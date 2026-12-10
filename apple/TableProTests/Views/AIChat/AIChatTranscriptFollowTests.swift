//
//  AIChatTranscriptFollowTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProTestSupport
import Testing

// The transcript on screen, in a window: a reply streaming while the reader sits at the end stays in view.
@MainActor
struct AIChatTranscriptFollowTests {
    private func scrollView(in view: NSView) -> NSScrollView? {
        if let scroll = view as? NSScrollView, scroll.hasVerticalScroller || scroll.documentView != nil {
            return scroll
        }
        for subview in view.subviews {
            if let found = scrollView(in: subview) { return found }
        }
        return nil
    }

    private func distanceFromEnd(_ scroll: NSScrollView) -> CGFloat {
        let document = scroll.documentView?.frame.height ?? 0
        let visible = scroll.contentView.bounds
        return document - visible.maxY
    }

    @Test("A reply that starts shorter than the pane and grows past it is followed to its end")
    func streamingReplyIsFollowed() async throws {
        let viewModel = AIChatViewModel()
        let reply = ChatContentBlock.text("Here is what I found.", isStreaming: true)
        viewModel.messages = [
            ChatTurn(role: .user, blocks: [.text("Describe the orders table")]),
            ChatTurn(role: .assistant, blocks: [reply])
        ]
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 400),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: AIChatTranscriptView(viewModel: viewModel))
        defer { window.orderOut(nil) }

        var found: NSScrollView?
        try await waitUntil {
            window.layoutIfNeeded()
            found = window.contentView.flatMap { scrollView(in: $0) }
            return found != nil
        }
        let scroll = try #require(found)

        // At this width 40 of these lines measured 749 pt, under twice the pane.
        for line in 1...60 {
            reply.appendText("\nLine \(line) of a reply that keeps streaming in.")
            window.layoutIfNeeded()
        }

        try await waitUntil {
            window.layoutIfNeeded()
            return (scroll.documentView?.frame.height ?? 0) > scroll.contentView.bounds.height * 2
        }
        try await waitUntil {
            window.layoutIfNeeded()
            return distanceFromEnd(scroll) < 30
        }
    }
}
