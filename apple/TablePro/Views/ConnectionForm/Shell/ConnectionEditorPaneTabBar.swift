//
//  ConnectionEditorPaneTabBar.swift
//  TablePro
//

import AppKit

struct ConnectionEditorPaneTab: Equatable {
    let pane: ConnectionEditorPane
    let issueMessages: [String]

    var title: String { pane.title }

    var hasIssues: Bool { !issueMessages.isEmpty }

    // VoiceOver reads it as the tab's help, since a segment takes no accessibility value of its own.
    var toolTip: String? {
        hasIssues ? issueMessages.joined(separator: "\n") : nil
    }

    // The layout's panes only, so a pane the type has no use for never shows; none while the record is gone.
    @MainActor
    static func tabs(for store: ConnectionEditorStore) -> [ConnectionEditorPaneTab] {
        guard !store.isRecordMissing else { return [] }
        return store.layout.panes.map { pane in
            ConnectionEditorPaneTab(pane: pane, issueMessages: store.revealedErrors(in: pane).map(\.message))
        }
    }
}

// AppKit on purpose: a SwiftUI segmented picker drops each segment's image, and the issue mark is that image.
@MainActor
final class ConnectionEditorPaneTabBar: NSObject {
    static let identifier = "connection-editor-panes"

    let control = NSSegmentedControl()
    var onSelectPane: ((ConnectionEditorPane) -> Void)?

    private(set) var tabs: [ConnectionEditorPaneTab] = []
    private(set) var selectedPane: ConnectionEditorPane?

    override init() {
        super.init()
        control.trackingMode = .selectOne
        control.segmentDistribution = .fit
        control.target = self
        control.action = #selector(segmentChanged(_:))
        control.adoptTabsRole()
        control.setAccessibilityIdentifier(Self.identifier)
        control.setCellAccessibilityLabel(String(localized: "Connection Settings"))
    }

    func show(_ tabs: [ConnectionEditorPaneTab], selecting pane: ConnectionEditorPane?) {
        guard tabs != self.tabs || pane != selectedPane || control.selectedSegment != selectedIndex(of: pane, in: tabs)
        else { return }
        if tabs.map(\.pane) != self.tabs.map(\.pane) {
            control.segmentCount = tabs.count
        }
        self.tabs = tabs
        selectedPane = pane
        let selectedIndex = selectedIndex(of: pane, in: tabs)
        if control.selectedSegment != selectedIndex {
            control.selectedSegment = selectedIndex
        }
        for (index, tab) in tabs.enumerated() {
            if control.label(forSegment: index) != tab.title {
                control.setLabel(tab.title, forSegment: index)
            }
            control.setImage(tab.hasIssues ? Self.issueMark(selected: index == selectedIndex) : nil, forSegment: index)
            control.setToolTip(tab.toolTip, forSegment: index)
        }
    }

    func index(of pane: ConnectionEditorPane) -> Int? {
        tabs.firstIndex { $0.pane == pane }
    }

    private func selectedIndex(of pane: ConnectionEditorPane?, in tabs: [ConnectionEditorPaneTab]) -> Int {
        pane.flatMap { pane in tabs.firstIndex { $0.pane == pane } } ?? -1
    }

    @objc private func segmentChanged(_ sender: NSSegmentedControl) {
        let index = sender.selectedSegment
        guard tabs.indices.contains(index) else {
            show(tabs, selecting: selectedPane)
            return
        }
        selectedPane = tabs[index].pane
        onSelectPane?(tabs[index].pane)
    }

    // Red on a plain segment; on the selected one the segment's own text color, where red may not read.
    static func issueMark(selected: Bool) -> NSImage? {
        let base = NSImage(systemSymbolName: "exclamationmark.triangle.fill", accessibilityDescription: nil)
        guard !selected else { return base }
        let image = base?.withSymbolConfiguration(NSImage.SymbolConfiguration(paletteColors: [NoticeSeverity.error.nsTint]))
        image?.isTemplate = false
        return image
    }
}
