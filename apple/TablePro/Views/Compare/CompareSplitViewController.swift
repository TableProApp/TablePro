//
//  CompareSplitViewController.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProTheme

// The results beside the detail on the window's own split view, so the divider, its autosave and the content item's top
// accessory are AppKit's. The results stay a content item rather than a glass sidebar: they are a sortable table of
// differences, not a list that navigates.
@MainActor
internal final class CompareSplitViewController: NSSplitViewController {
    private static let resultsThickness: ClosedRange<CGFloat> = 260...576
    private static let detailMinimumThickness: CGFloat = 360

    private let session: CompareSyncSession
    private let actions: CompareResultsActions
    private var topBar: SplitItemTopBar?

    internal init(session: CompareSyncSession, actions: CompareResultsActions) {
        self.session = session
        self.actions = actions
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    internal required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    override internal func viewDidLoad() {
        super.viewDidLoad()
        splitView.isVertical = true
        splitView.dividerStyle = .thin

        let results = NSHostingController(rootView: CompareResultsPane(session: session, actions: actions)
            .environment(\.appServices, .live))
        results.sizingOptions = []
        results.view.frame.size.width = 360
        let resultsItem = NSSplitViewItem(viewController: results)
        resultsItem.minimumThickness = Self.resultsThickness.lowerBound
        resultsItem.maximumThickness = Self.resultsThickness.upperBound
        resultsItem.holdingPriority = .splitPaneHolding
        addSplitViewItem(resultsItem)

        let detail = NSHostingController(rootView: CompareDetailColumn(
            session: session,
            onCompare: actions.compare,
            onGenerateScript: actions.generateScript
        )
        .environment(\.appServices, .live))
        detail.sizingOptions = []
        let strip = HostedBarController(rootView: CompareStatusStrip(session: session))
        let topBar = SplitItemTopBar(content: detail, bar: strip) { NSSplitViewItem(viewController: $0) }
        topBar.item.minimumThickness = Self.detailMinimumThickness
        topBar.item.holdingPriority = .defaultLow
        addSplitViewItem(topBar.item)
        self.topBar = topBar

        splitView.autosaveName = SplitViewAutosaveName.current("com.TablePro.CompareSync.split")
    }
}

// What the results pane asks its window to do.
internal struct CompareResultsActions {
    internal var compare: () -> Void = {}
    internal var generateScript: () -> Void = {}
    internal var showOptions: () -> Void = {}
    internal var chooseEndpoint: (DatabaseEndpointSide) -> Void = { _ in }
}

internal struct CompareResultsPane: View {
    @ObservedObject internal var session: CompareSyncSession
    internal var actions: CompareResultsActions

    internal var body: some View {
        Group {
            switch session.mode {
            case .structure:
                CompareResultsView(session: session, actions: actions)
            case .data:
                CompareDataPlansView(session: session, actions: actions)
            }
        }
        .themeBackground(.windowBackdrop, native: Color.clear)
    }
}

// The detail over the window's status bar: counts only, as Finder's is (HIG Windows: a small amount of information).
internal struct CompareDetailColumn: View {
    @ObservedObject internal var session: CompareSyncSession
    internal var onCompare: () -> Void
    internal var onGenerateScript: () -> Void

    internal var body: some View {
        CompareDetailView(session: session, onCompare: onCompare, onGenerateScript: onGenerateScript)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                CompareStatusBar(session: session)
            }
            .themeBackground(.windowBackdrop, native: Color.clear)
    }
}

// A SwiftUI bar in a split item's accessory: no sizing of its own, so the item's width never follows the bar, and the
// height its content takes.
@MainActor
internal final class HostedBarController<Content: View>: NSViewController {
    private let rootView: Content
    private var heightConstraint: NSLayoutConstraint?

    internal init(rootView: Content) {
        self.rootView = rootView
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    internal required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    override internal func loadView() {
        let host = NSHostingView(rootView: rootView
            .frame(maxWidth: .infinity)
            .fixedSize(horizontal: false, vertical: true)
            .onGeometryChange(for: CGFloat.self) { proxy in
                proxy.size.height
            } action: { [weak self] height in
                self?.apply(height: height)
            })
        host.sizingOptions = []
        let height = host.heightAnchor.constraint(equalToConstant: 0)
        height.isActive = true
        heightConstraint = height
        view = host
    }

    private func apply(height: CGFloat) {
        guard let heightConstraint, heightConstraint.constant != height else { return }
        heightConstraint.constant = height
    }
}

// What the comparison's toolbar offers as its one prominent action: Compare until there are differences to write, then
// Apply… (design.md: one prominent action per view). The other commands live in Database > Compare.
internal enum CompareSyncPrimaryAction: Equatable {
    case compare
    case apply

    internal static func resolve(lastAction: CompareSyncLastAction, canApply: Bool) -> CompareSyncPrimaryAction {
        guard case .compared(_, let differences) = lastAction, differences > 0, canApply else { return .compare }
        return .apply
    }

    internal var title: String {
        switch self {
        case .compare: String(localized: "Compare")
        case .apply: String(localized: "Apply…")
        }
    }

    internal var symbol: String {
        switch self {
        case .compare: "arrow.triangle.2.circlepath"
        case .apply: "square.and.arrow.down.on.square"
        }
    }
}

internal struct CompareOptionsSheet: View {
    @ObservedObject internal var session: CompareSyncSession
    internal let onDone: () -> Void

    internal var body: some View {
        DialogScaffold(
            String(localized: "Comparison Options"),
            content: {
                CompareOptionsView(session: session)
            },
            actions: {
                Button(String(localized: "Done")) { onDone() }
                    .keyboardShortcut(.defaultAction)
                    .primaryActionStyle()
                    .accessibilityIdentifier("compare.options.done")
            }
        )
        .frame(minWidth: 440, idealWidth: 480, minHeight: 420, idealHeight: 560)
        // The options apply as they change, so Escape closes the sheet as Done does.
        .onExitCommand { onDone() }
    }
}

internal struct CompareSaveComparisonSheet: View {
    internal let onSave: (String) -> Void
    internal let onCancel: () -> Void

    @State private var name = ""

    private var trimmed: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    internal var body: some View {
        DialogScaffold(
            String(localized: "Save Comparison"),
            lead: String(localized: "The source, the target, the mode and the options come back when you load it."),
            primary: DialogAction(String(localized: "Save"), isEnabled: !trimmed.isEmpty, identifier: "compare.save.confirm") {
                guard !trimmed.isEmpty else { return }
                onSave(trimmed)
            },
            cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
        ) {
            Form {
                TextField(String(localized: "Name:"), text: $name, prompt: Text(String(localized: "Required")))
                    .accessibilityIdentifier("compare.save.name")
            }
            .formStyle(.columns)
        }
        .frame(minWidth: 380, idealWidth: 420)
    }
}
