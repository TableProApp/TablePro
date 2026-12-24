//
//  SettingsListBarTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import Testing

@MainActor
struct SettingsListBarTests {
    @Test("A bar whose controls fit stays on one row")
    func shortControlsShareARow() {
        #expect(size(leading: "All", trailing: "Restore").height <= ListBarMetrics.contentHeight + 1)
    }

    @Test("A bar whose controls are too wide for one row takes two, and is never wider than its list")
    func wideControlsTakeTwoRows() {
        let size = size(
            leading: "Tous les raccourcis personnalisés",
            trailing: "Restaurer les valeurs par défaut de tous les raccourcis…"
        )
        #expect(size.width <= Self.width)
        #expect(size.height >= ListBarMetrics.contentHeight * 2)
    }

    private static let width: CGFloat = 420

    private func size(leading: String, trailing: String) -> CGSize {
        let bar = SettingsListBar {
            Text(verbatim: leading).fixedSize()
        } trailing: {
            Button(action: {}) { Text(verbatim: trailing) }
        }
        return NSHostingController(rootView: bar).sizeThatFits(in: CGSize(width: Self.width, height: 1_000))
    }
}
