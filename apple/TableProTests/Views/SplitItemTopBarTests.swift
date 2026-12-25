//
//  SplitItemTopBarTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct SplitItemTopBarTests {
    private static func plainController() -> NSViewController {
        let controller = NSViewController()
        controller.view = NSView()
        return controller
    }

    // The automatic edge drew the inspector's header as a white band across its gray material.
    @Test("A bar that blends into its item asks for the soft scroll edge, and any other keeps the automatic one")
    func softEdgeOnlyWhereAsked() throws {
        guard #available(macOS 26.1, *) else { return }
        for blends in [true, false] {
            let host = SplitItemTopBar(
                content: Self.plainController(), bar: Self.plainController(), blendsIntoItem: blends
            ) { NSSplitViewItem(inspectorWithViewController: $0) }
            let accessory = try #require(host.item.topAlignedAccessoryViewControllers.first)
            #expect((accessory.preferredScrollEdgeEffectStyle == .soft) == blends)
        }
    }
}
