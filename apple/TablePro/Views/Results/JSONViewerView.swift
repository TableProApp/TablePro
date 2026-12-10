//
//  JSONViewerView.swift
//  TablePro
//

import Combine
import SwiftUI

internal enum JSONTreeDocument {
    case emptyValue
    case tree(JSONTreeNode)
    case unavailable(JSONTreeParseError)

    /// A blank value holds nothing, which is not broken JSON, so it never reaches the parser. The
    /// cap comes first because the blank check reads every character.
    init(displayText: String) {
        let document = JsonReindenter.normalize(displayText)
        guard JSONTreeParser.fitsSizeCap(document) else {
            self = .unavailable(.tooLarge)
            return
        }
        if document.unicodeScalars.allSatisfy(\.properties.isWhitespace) {
            self = .emptyValue
            return
        }
        switch JSONTreeParser.parse(document) {
        case .success(let root):
            self = .tree(root)
        case .failure(let error):
            self = .unavailable(error)
        }
    }

    /// The size cap counts the document, not the indentation a viewer added to show it.
    static func parse(_ displayText: String) -> Result<JSONTreeNode, JSONTreeParseError> {
        JSONTreeParser.parse(JsonReindenter.normalize(displayText))
    }
}

// Where a value is shown decides its chrome: a value popover's shell, a value window whose toolbar holds the mode, or
// a bare mode switcher over the content where the view is part of a larger one.
internal enum ValueViewChrome {
    case bare
    case popover(PopoverEditorHeading, onOpenInWindow: ((String) -> Void)?)
    case window(modes: CurrentValueSubject<Int, Never>)
}

internal struct JSONViewerView: View {
    private struct ParsedTree {
        let source: String
        let document: JSONTreeDocument
    }

    @Binding var text: String
    let isEditable: Bool
    var onDismiss: (() -> Void)?
    var onCommit: ((String) -> Void)?
    var onDraftChange: ((String) -> Void)?
    var footerNotice: String?
    let chrome: ValueViewChrome

    @State private var viewMode: JSONViewMode
    @State private var treeSearchText = ""
    @State private var parsedTree: ParsedTree?
    @State private var displayText: String
    @State private var invalidJSONQuestion: MessageAlertRequest?

    init(
        text: Binding<String>,
        isEditable: Bool,
        chrome: ValueViewChrome = .bare,
        onDismiss: (() -> Void)? = nil,
        onCommit: ((String) -> Void)? = nil,
        onDraftChange: ((String) -> Void)? = nil,
        footerNotice: String? = nil,
        initialViewMode: JSONViewMode? = nil
    ) {
        self._text = text
        self.isEditable = isEditable
        self.chrome = chrome
        self.onDismiss = onDismiss
        self.onCommit = onCommit
        self.onDraftChange = onDraftChange
        self.footerNotice = footerNotice
        self._displayText = State(wrappedValue: JsonReindenter.reindent(text.wrappedValue))
        self._viewMode = State(
            initialValue: initialViewMode ?? AppSettingsManager.shared.editor.jsonViewerPreferredMode
        )
    }

    private var isLiveBinding: Bool {
        isEditable && onCommit == nil
    }

    /// The tree is parsed only while it is on screen, so typing in Text mode never pays for it.
    /// Entering Tree mode parses in the same update that shows it, or the last tree would draw first.
    private var viewModeSelection: Binding<JSONViewMode> {
        Binding(
            get: { viewMode },
            set: { mode in
                if mode == .tree { parseTree(from: displayText) }
                viewMode = mode
            }
        )
    }

    var body: some View {
        chromed
            .onAppear { initializeView() }
            .onChange(of: text) { _ in syncFromExternal() }
            .onChange(of: displayText) { _ in handleDisplayTextChange() }
            .onChange(of: viewMode) { _ in
                AppSettingsManager.shared.editor.jsonViewerPreferredMode = viewMode
            }
            .messageAlert($invalidJSONQuestion)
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
            PopoverEditorShell(
                heading,
                notice: footerNotice,
                actions: editorActions,
                onOpenInWindow: onOpenInWindow.map { open in { open(displayText) } }
            ) {
                modePicker
            } content: {
                viewerContent
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        case .window(let modes):
            viewerContent
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .onAppear { modes.send(Self.modeIndex(viewMode)) }
                .onReceive(modes) { index in
                    let mode = JSONViewMode.allCases.indices.contains(index) ? JSONViewMode.allCases[index] : .text
                    if mode != viewMode { viewModeSelection.wrappedValue = mode }
                }
        }
    }

    static func modeIndex(_ mode: JSONViewMode) -> Int {
        JSONViewMode.allCases.firstIndex(of: mode) ?? 0
    }

    static var modeTitles: [String] {
        [String(localized: "Text"), String(localized: "Tree")]
    }

    private var editorActions: PopoverEditorActions? {
        guard isEditable, onCommit != nil, onDismiss != nil else { return nil }
        return PopoverEditorActions(onCancel: { onDismiss?() }, onDone: saveJSON)
    }

    private var modePicker: some View {
        Picker("View Mode", selection: viewModeSelection) {
            Text("Text").tag(JSONViewMode.text)
            Text("Tree").tag(JSONViewMode.tree)
        }
        .viewSwitcherStyle()
        .labelsHidden()
        .fixedSize()
        .accessibilityIdentifier("json-viewer-mode-picker")
    }

    // MARK: - Content

    @ViewBuilder
    private var viewerContent: some View {
        switch viewMode {
        case .text:
            JSONCodeEditor(text: $displayText, isEditable: isEditable)
        case .tree:
            switch parsedTree?.document {
            case .emptyValue?:
                emptyValueView
                    .valueStandInBackground()
            case .tree(let tree)?:
                JSONTreeView(rootNode: tree, searchText: $treeSearchText)
            case .unavailable(let error)?:
                treeErrorView(error)
                    .valueStandInBackground()
            case nil:
                Color.clear
                    .valueStandInBackground()
            }
        }
    }

    private var emptyValueView: some View {
        UnavailableStateView {
            Label(String(localized: "Empty Value"), systemImage: "curlybraces")
        } description: {
            if isEditable {
                Text(String(localized: "Use text mode to enter JSON."))
            }
        }
    }

    private func treeErrorView(_ error: JSONTreeParseError) -> some View {
        UnavailableStateView {
            Label(
                error == .tooLarge
                    ? String(localized: "JSON Too Large")
                    : String(localized: "Invalid JSON"),
                systemImage: error == .tooLarge ? "doc.text" : "exclamationmark.triangle"
            )
        } description: {
            Text(
                error == .tooLarge
                    ? String(localized: "This JSON document is too large for tree view. Use text mode instead.")
                    : String(localized: "The text could not be parsed as JSON. Use text mode to view or edit.")
            )
        }
    }

    // MARK: - Logic

    private func initializeView() {
        let pretty = JsonReindenter.reindent(text)
        displayText = pretty
        if viewMode == .tree { parseTree(from: pretty) }
    }

    private func syncFromExternal() {
        guard JsonReindenter.normalize(text) != JsonReindenter.normalize(displayText) else { return }
        displayText = JsonReindenter.reindent(text)
    }

    private func handleDisplayTextChange() {
        if viewMode == .tree { parseTree(from: displayText) }
        onDraftChange?(displayText)
        guard isLiveBinding,
              JsonReindenter.normalize(displayText) != JsonReindenter.normalize(text) else { return }
        text = displayText
    }

    /// A pane that is added back runs `onAppear` again over the same text. Parsing it a second time
    /// would hand the tree a new root, which drops its selection.
    private func parseTree(from displayText: String) {
        guard parsedTree?.source != displayText else { return }
        parsedTree = ParsedTree(source: displayText, document: JSONTreeDocument(displayText: displayText))
    }

    private func saveJSON() {
        guard !displayText.isEmpty else {
            commitAndClose("")
            return
        }
        guard displayText.isValidJson else {
            let content = InvalidJSONAlert.content(closing: false)
            let text = displayText
            invalidJSONQuestion = MessageAlertRequest(
                id: "invalid-json\n\(text)",
                content: content,
                failure: nil,
                respond: { result in
                    guard InvalidJSONAlert.answer(to: result) == .keepAsText else { return }
                    commitAndClose(text)
                },
                perform: { _ in }
            )
            return
        }
        commitAndClose(displayText)
    }

    // Committed as shown: the caller knows the stored value, whose layout decides what is staged.
    private func commitAndClose(_ value: String) {
        onCommit?(value)
        onDismiss?()
    }
}
