import AppKit
import Combine
import SwiftUI
import TableProEditorKit

// Nil rather than an empty view: a hosting view with nothing to size reports a 10-point height.
struct QueryEditorPaneInput {
    // Above the editor: notices about the file behind the tab.
    var header: AnyView?
    // Below it: the parameters pane.
    var footer: AnyView?
    var editor: SQLEditorInput
}

struct QueryEditorHeader: View {
    let content: AnyView?

    var body: some View {
        if let content {
            content
        } else {
            Color.clear.frame(height: 0)
        }
    }
}

@MainActor
final class QueryEditorPaneModel: ObservableObject {
    @Published var vimMode: VimMode = .normal
}

struct QueryEditorFooter: View {
    @ObservedObject private var editorSettings = AppSettingsManager.shared.editorSlice
    @ObservedObject var model: QueryEditorPaneModel
    let content: AnyView?

    var body: some View {
        let showsVimMode = editorSettings.value.keyBindings == .vim
        if showsVimMode || content != nil {
            VStack(spacing: 0) {
                // Vim reports its mode at the editor's bottom edge.
                if showsVimMode {
                    Divider()
                    VimModeIndicatorView(mode: model.vimMode)
                }
                content
            }
        } else {
            Color.clear.frame(height: 0)
        }
    }
}

// No editor minimum: the pane bottoms out at the query split's top minimum, and a second one overflowed it.
@MainActor
final class QueryEditorPaneController: NSViewController {
    let editor: SQLEditorController
    private let model = QueryEditorPaneModel()
    let header: NSHostingView<QueryEditorHeader>
    let footer: NSHostingView<QueryEditorFooter>

    init(input: QueryEditorPaneInput) {
        editor = SQLEditorController(input: input.editor)
        header = NSHostingView(rootView: QueryEditorHeader(content: input.header))
        footer = NSHostingView(rootView: QueryEditorFooter(model: model, content: input.footer))
        super.init(nibName: nil, bundle: nil)
        editor.onVimModeChange = { [weak self] mode in self?.model.vimMode = mode }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() {
        let root = NSView()
        header.sizingOptions = [.intrinsicContentSize]
        footer.sizingOptions = [.intrinsicContentSize]
        for bar in [header, footer] as [NSView] {
            bar.translatesAutoresizingMaskIntoConstraints = false
            bar.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            bar.setContentHuggingPriority(.defaultLow, for: .horizontal)
            bar.setContentHuggingPriority(.required, for: .vertical)
            root.addSubview(bar)
        }

        let textController = editor.textViewController
        addChild(textController)
        let editorView = textController.view
        editorView.translatesAutoresizingMaskIntoConstraints = false
        if #available(macOS 14.0, *) {
            editorView.clipsToBounds = true
        }
        root.addSubview(editorView)

        NSLayoutConstraint.activate([
            header.topAnchor.constraint(equalTo: root.topAnchor),
            header.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            header.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            editorView.topAnchor.constraint(equalTo: header.bottomAnchor),
            editorView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            editorView.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            footer.topAnchor.constraint(equalTo: editorView.bottomAnchor),
            footer.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            footer.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            footer.bottomAnchor.constraint(equalTo: root.bottomAnchor)
        ])
        view = root
    }

    func apply(_ input: QueryEditorPaneInput) {
        header.rootView = QueryEditorHeader(content: input.header)
        footer.rootView = QueryEditorFooter(model: model, content: input.footer)
        editor.apply(input.editor)
    }

    func teardown() {
        editor.teardown()
    }
}
