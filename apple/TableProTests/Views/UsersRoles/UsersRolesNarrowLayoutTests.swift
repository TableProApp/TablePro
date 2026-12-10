//
//  UsersRolesNarrowLayoutTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
import TableProPluginKit
import TableProTestSupport
import Testing

@testable import TablePro

// A 900 by 640 window leaves the tab a 620 pt detail column beside the 280 pt sidebar.
@MainActor
struct UsersRolesNarrowLayoutTests {
    private static let detailColumn = NSSize(width: 620, height: 560)

    private func makeViewModel() -> UsersRolesViewModel {
        let alice = PluginPrincipalRef(name: "analyst")
        let viewModel = UsersRolesViewModel(connectionId: UUID(), databaseType: .postgresql)
        viewModel.changeManager.load(
            principals: [PluginPrincipalInfo(ref: alice)],
            catalog: PluginPrivilegeCatalog(
                databasePrivileges: [PluginPrivilegeDescriptor(name: "CONNECT", label: "Connect")]
            )
        )
        viewModel.selection = alice
        viewModel.selectedRefs = [alice]
        return viewModel
    }

    private func splitViews(in view: NSView) -> [NSSplitView] {
        var found: [NSSplitView] = []
        if let split = view as? NSSplitView { found.append(split) }
        for subview in view.subviews {
            found += splitViews(in: subview)
        }
        return found
    }

    private func describe(_ splits: [NSSplitView], in window: NSWindow) -> String {
        splits.map { split in
            let frame = split.convert(split.bounds, to: nil)
            let panes = split.arrangedSubviews.map { pane in
                let rect = pane.convert(pane.bounds, to: nil)
                return "\(Int(rect.minX))-\(Int(rect.maxX))\(pane.isHidden ? " hidden" : "")"
            }
            var chain: [String] = []
            var host = split.superview
            while let view = host, chain.count < 4 {
                chain.append("\(type(of: view)) \(Int(view.frame.width))")
                host = view.superview
            }
            return "split \(Int(frame.minX))-\(Int(frame.maxX)) [\(panes.joined(separator: ", "))] in \(chain.joined(separator: " < "))"
        }
        .joined(separator: "; ") + " window \(Int(window.frame.width)) content \(Int(window.contentView?.frame.width ?? 0))"
    }

    @Test("Every pane of the privilege editor fits the detail column of a 900 by 640 window")
    func privilegeEditorFitsANarrowWindow() async throws {
        let viewModel = makeViewModel()
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: Self.detailColumn),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        // As the window's detail split item hosts a tab: the column decides the width, never the content.
        let host = NSHostingView(rootView: UsersRolesTabView(viewModel: viewModel, coordinator: nil, tabID: UUID()))
        host.sizingOptions = []
        window.contentView = host
        defer { window.orderOut(nil) }

        var splits: [NSSplitView] = []
        try await waitUntil {
            window.layoutIfNeeded()
            splits = window.contentView.map { splitViews(in: $0) } ?? []
            return splits.count >= 2
        }
        let width = Self.detailColumn.width
        let fits: () -> Bool = {
            window.layoutIfNeeded()
            return splits.allSatisfy { split in
                split.arrangedSubviews.allSatisfy { pane in
                    pane.isHidden || pane.convert(pane.bounds, to: nil).maxX <= width + 0.5
                }
            }
        }
        let settled: Void? = try? await waitUntil { fits() }
        #expect(settled != nil, "\(describe(splits, in: window))")
        let list = try #require(splits.first?.arrangedSubviews.first)
        #expect(!list.isHidden && list.frame.width > 0, "the principal list collapsed: \(describe(splits, in: window))")
    }
}
