//
//  DialogScaffoldLayoutTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import Testing

@MainActor
struct DialogScaffoldLayoutTests {
    // macOS 13 gives a sheet at least the height its content takes at no width.
    @Test("A long lead doesn't raise a dialog's least height")
    func leadKeepsTheLeastHeightLow() {
        #expect(leastHeight(lead: "Music Store (Sample) / Chinook.sqlite, the database this copy reads from") < leastHeight(lead: "a") + 80)
    }

    private func leastHeight(lead: String) -> CGFloat {
        let dialog = DialogScaffold("Copy To", lead: lead) {
            Color.clear.frame(minWidth: 400, minHeight: 100)
        } actions: {
            Button("Copy") {}
        }
        return NSHostingController(rootView: dialog).sizeThatFits(in: .zero).height
    }
}
