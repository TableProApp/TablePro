//
//  ConnectionEditorPaneTabBar.swift
//  TablePro
//

import AppKit
import SwiftUI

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
    private var keyboardFocusMoves = false

    override init() {
        super.init()
        control.trackingMode = .selectOne
        control.segmentDistribution = .fit
        control.target = self
        control.action = #selector(segmentChanged(_:))
        control.adoptTabsRole()
        control.setAccessibilityIdentifier(Self.identifier)
        control.setAccessibilityLabel(String(localized: "Connection Settings"))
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
        control.superview?.invalidateIntrinsicContentSize()
    }

    fileprivate func slotWillLeaveWindow(_ slot: NSView) {
        guard control.superview === slot else { return }
        keyboardFocusMoves = control.window?.firstResponder === control
    }

    fileprivate func place(in slot: NSView) {
        guard control.superview !== slot else { return }
        control.removeFromSuperview()
        control.translatesAutoresizingMaskIntoConstraints = false
        slot.addSubview(control)
        NSLayoutConstraint.activate([
            control.leadingAnchor.constraint(equalTo: slot.leadingAnchor),
            control.trailingAnchor.constraint(equalTo: slot.trailingAnchor),
            control.topAnchor.constraint(equalTo: slot.topAnchor),
            control.bottomAnchor.constraint(equalTo: slot.bottomAnchor),
        ])
        slot.invalidateIntrinsicContentSize()
        if keyboardFocusMoves {
            keyboardFocusMoves = false
            slot.window?.makeFirstResponder(control)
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
        let image = base?.withSymbolConfiguration(NSImage.SymbolConfiguration(paletteColors: [.systemRed]))
        image?.isTemplate = false
        return image
    }
}

// The tabs float over the shown pane's scroll view, so they sit in that pane's top bar. Every pane has a slot and one
// control serves them all: the slot in the window holds it, and keyboard focus goes with it to the next pane.
struct ConnectionEditorPaneTabSlot: NSViewRepresentable {
    let tabBar: ConnectionEditorPaneTabBar

    func makeNSView(context: Context) -> ConnectionEditorPaneTabSlotView {
        ConnectionEditorPaneTabSlotView(tabBar: tabBar)
    }

    func updateNSView(_ nsView: ConnectionEditorPaneTabSlotView, context: Context) {}
}

@MainActor
final class ConnectionEditorPaneTabSlotView: NSView {
    private let tabBar: ConnectionEditorPaneTabBar

    init(tabBar: ConnectionEditorPaneTabBar) {
        self.tabBar = tabBar
        super.init(frame: .zero)
        setContentHuggingPriority(.required, for: .vertical)
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("ConnectionEditorPaneTabSlotView does not support NSCoder init")
    }

    override var intrinsicContentSize: NSSize {
        tabBar.control.intrinsicContentSize
    }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil {
            tabBar.slotWillLeaveWindow(self)
        }
        super.viewWillMove(toWindow: newWindow)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil {
            tabBar.place(in: self)
        }
    }
}
