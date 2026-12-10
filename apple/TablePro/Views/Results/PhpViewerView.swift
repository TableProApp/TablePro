//
//  PhpViewerView.swift
//  TablePro
//

import SwiftUI
import TableProTheme

internal enum PhpViewMode: String, CaseIterable {
    case tree
    case raw
}

internal enum PhpParseResult: Equatable {
    case idle
    case parsing
    case parsed(PhpTreeNode)
    case tooLarge
    case failed

    static func == (lhs: PhpParseResult, rhs: PhpParseResult) -> Bool {
        switch (lhs, rhs) {
        case (.idle, .idle), (.parsing, .parsing), (.tooLarge, .tooLarge), (.failed, .failed):
            return true
        case (.parsed(let a), .parsed(let b)):
            return a.id == b.id
        default:
            return false
        }
    }
}

@MainActor
internal struct PhpViewerView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let rawValue: String
    let chrome: ValueViewChrome

    @State private var viewMode: PhpViewMode = .tree
    @State private var parseResult: PhpParseResult = .idle
    @State private var searchText: String = ""

    init(
        rawValue: String,
        chrome: ValueViewChrome = .bare,
        initialViewMode: PhpViewMode = .tree,
        initialParseResult: PhpParseResult = .idle
    ) {
        self.rawValue = rawValue
        self.chrome = chrome
        _viewMode = State(initialValue: initialViewMode)
        _parseResult = State(initialValue: initialParseResult)
    }

    var body: some View {
        chromed
            .task(id: rawValue) {
                await loadParse()
            }
    }

    static var modeTitles: [String] {
        [String(localized: "Tree"), String(localized: "Raw")]
    }

    @ViewBuilder
    private var chromed: some View {
        switch chrome {
        case .bare:
            VStack(spacing: 0) {
                HStack {
                    modePicker
                    Spacer()
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                viewerContent
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        case let .popover(heading, onOpenInWindow):
            PopoverEditorShell(heading, onOpenInWindow: onOpenInWindow.map { open in { open(rawValue) } }) {
                modePicker
            } content: {
                viewerContent
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        case .window(let modes):
            viewerContent
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .onReceive(modes) { index in
                    let mode = PhpViewMode.allCases.indices.contains(index) ? PhpViewMode.allCases[index] : .tree
                    if mode != viewMode { viewMode = mode }
                }
        }
    }

    private var modePicker: some View {
        Picker("View Mode", selection: $viewMode) {
            Text(String(localized: "Tree")).tag(PhpViewMode.tree)
            Text(String(localized: "Raw")).tag(PhpViewMode.raw)
        }
        .viewSwitcherStyle()
        .labelsHidden()
        .fixedSize()
        .accessibilityIdentifier("php-viewer-mode-picker")
    }

    // MARK: - Content

    @ViewBuilder
    private var viewerContent: some View {
        switch viewMode {
        case .tree:
            treeBody
        case .raw:
            rawBody
        }
    }

    @ViewBuilder
    private var treeBody: some View {
        switch parseResult {
        case .idle, .parsing:
            ProgressView()
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .valueStandInBackground()
        case .parsed(let node):
            PhpTreeView(rootNode: node, searchText: $searchText)
        case .tooLarge:
            errorPlaceholder(
                title: String(localized: "Value Too Large"),
                detail: String(localized: "This value is too large to parse. Use raw mode to inspect it as text."),
                systemImage: "doc.text"
            )
            .valueStandInBackground()
        case .failed:
            errorPlaceholder(
                title: String(localized: "Invalid PHP Serialized Value"),
                detail: String(localized: "The value could not be parsed. Use raw mode to inspect it as text."),
                systemImage: "exclamationmark.triangle"
            )
            .valueStandInBackground()
        }
    }

    private var rawBody: some View {
        ScrollView {
            Text(rawValue)
                .font(themeEngine.valueFontSwiftUI)
                .themeForeground(.editorText, native: .primary)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(10)
        }
        .themeBackground(.editorBackground, native: Color.clear)
    }

    private func errorPlaceholder(title: String, detail: String, systemImage: String) -> some View {
        UnavailableStateView {
            Label(title, systemImage: systemImage)
        } description: {
            Text(detail)
        }
    }

    // MARK: - Parse

    private func loadParse() async {
        parseResult = .parsing
        let raw = rawValue
        let work = Task.detached(priority: .userInitiated) { () -> PhpParseResult in
            if (raw as NSString).length > PhpSerializeParser.sizeCapBytes {
                return .tooLarge
            }
            guard let value = PhpSerializeParser.parse(raw), !Task.isCancelled else { return .failed }
            let tree = PhpTreeBuilder.build(from: value)
            return .parsed(tree)
        }
        let parsed = await withTaskCancellationHandler {
            await work.value
        } onCancel: {
            work.cancel()
        }
        // A parse cancelled with its view leaves no result, so the view parses again when it returns.
        guard !Task.isCancelled else { return }
        parseResult = parsed
    }
}
