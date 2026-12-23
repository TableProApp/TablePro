//
//  SQLReviewSheet.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProEditorKit
import TableProGrammars
import TableProPluginKit

struct SQLReviewSheet: View {
    struct PrimaryAction {
        // A confirmation answers at once: deferred to a `Task`, the answer waits on a modal loop that waits on it.
        // Applying a plan takes as long as the server does and wants the progress the task form gives it.
        enum Work {
            case immediate(@MainActor () -> Void)
            case asynchronous(@MainActor () async -> Void)
        }

        let title: String
        let isDestructive: Bool
        // Only a review the user opened gives Return to its button: a confirmation raised for a run takes focus, and
        // a Return on its way to the editor would answer it. `AlertHelper.addConfirmAndCancel` does the same.
        let takesDefaultAction: Bool
        let work: Work

        var keys: DialogFooterKeys {
            DialogFooterKeys(primaryTakesReturn: takesDefaultAction && !isDestructive)
        }

        init(
            title: String,
            isDestructive: Bool,
            takesDefaultAction: Bool = true,
            perform: @escaping @MainActor () async -> Void
        ) {
            self.init(
                title: title,
                isDestructive: isDestructive,
                takesDefaultAction: takesDefaultAction,
                work: .asynchronous(perform)
            )
        }

        init(
            title: String,
            isDestructive: Bool,
            takesDefaultAction: Bool = true,
            work: Work
        ) {
            self.title = title
            self.isDestructive = isDestructive
            self.takesDefaultAction = takesDefaultAction
            self.work = work
        }
    }

    // `@Environment(\.dismiss)` is inert once the sheet is hosted in an `NSWindow`, as a windowless confirmation is.
    @Binding var isPresented: Bool

    let statements: [String]
    let databaseType: DatabaseType

    var title: String?
    var subtitle: String?
    // A preview may rewrite `{"$oid": "…"}` and add semicolons; a confirmation shows the text the user agrees to.
    var showsStatementsVerbatim = false
    var warning: String?
    var failure: String?
    var primaryAction: PrimaryAction?
    var onOpenInEditor: (() -> Void)?

    @State private var prepared: Prepared?
    @State private var isExecuting = false

    enum DisplayMode {
        case rich
        case plain
        case truncated
    }

    struct Prepared: Equatable {
        let display: String
        let full: String
        let mode: DisplayMode
    }

    // Past this the display is truncated; Copy All still has the whole text.
    nonisolated static let maxDisplayChars = 20_000
    nonisolated static let treeSitterCutoff = 8_000

    static let width: CGFloat = 560
    static let contentPadding: CGFloat = 16
    // The statement area grows with the text up to the top of this range, then scrolls.
    static let shownRows = 3...24

    var body: some View {
        VStack(spacing: 0) {
            header
                .padding(.horizontal, 16)
                .padding(.vertical, 12)

            Divider()

            content
                .statementPreviewHeight(
                    for: statements, width: Self.width - 2 * Self.contentPadding, padding: Self.contentPadding
                )

            Divider()

            footer
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
        }
        .frame(width: Self.width)
        .background(Color(nsColor: .windowBackgroundColor))
        // Cancel is off while the statements run, and so is Escape: what they answer shows up here.
        .onExitCommand {
            guard !isExecuting else { return }
            isPresented = false
        }
        .task { await prepare() }
    }

    @ViewBuilder
    private var content: some View {
        if statements.isEmpty {
            // A review refused for a reason has nothing to list, but the work it was made from is still staged.
            if failure == nil { emptyState } else { Color.clear }
        } else if let prepared {
            editor(for: prepared)
                .padding(Self.contentPadding)
        } else {
            ProgressView()
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func prepare() async {
        guard prepared == nil, !statements.isEmpty else { return }
        let writesShellSyntax = Self.writesShellSyntax(for: databaseType, verbatim: showsStatementsVerbatim)
        let verbatim = showsStatementsVerbatim
        let result = await Task.detached(priority: .userInitiated) { [statements, writesShellSyntax, verbatim] in
            Self.build(statements: statements, writesShellSyntax: writesShellSyntax, verbatim: verbatim)
        }.value
        prepared = result
    }

    // Measured from the statements, not the prepared text: a hosted confirmation is sized before `prepare` runs.
    static func statementHeight(for statements: [String], width: CGFloat) -> CGFloat {
        let configuration = SQLStatementPreview.makeConfiguration()
        let font = configuration.appearance.font
        let insets = configuration.layout.contentInsets ?? NSEdgeInsets()
        let lineHeight = NSLayoutManager().defaultLineHeight(for: font) * configuration.appearance.lineHeightMultiple
        let characterWidth = max(("M" as NSString).size(withAttributes: [.font: font]).width, 1)
        let columns = max(Int((width - insets.left - insets.right) / characterWidth), 1)
        let counted = shownRowCount(of: statements, columns: columns, limit: shownRows.upperBound)
        let rows = min(max(counted, shownRows.lowerBound), shownRows.upperBound)
        return (CGFloat(rows) * lineHeight + insets.top + insets.bottom).rounded(.up)
    }

    // The fewest rows a statement area gives way to on a short screen before it scrolls.
    static func minimumStatementHeight(width: CGFloat) -> CGFloat {
        statementHeight(for: [], width: width)
    }

    // Wrapped rows, with the blank line between statements; it stops counting at `limit`, so a long script costs nothing.
    nonisolated static func shownRowCount(of statements: [String], columns: Int, limit: Int) -> Int {
        var rows = 0
        for (index, statement) in statements.enumerated() {
            if index > 0 { rows += 1 }
            statement.enumerateLines { line, stop in
                rows += max((line.utf16.count + columns - 1) / columns, 1)
                stop = rows >= limit
            }
            if rows >= limit { return limit }
        }
        return rows
    }

    static func build(statements: [String], databaseType: DatabaseType, verbatim: Bool = false) -> Prepared {
        build(
            statements: statements,
            writesShellSyntax: writesShellSyntax(for: databaseType, verbatim: verbatim),
            verbatim: verbatim
        )
    }

    // `ObjectId("…")` is MongoDB shell syntax; in an Elasticsearch, Typesense or Weaviate JSON body it would not parse.
    private static func writesShellSyntax(for databaseType: DatabaseType, verbatim: Bool) -> Bool {
        !verbatim && QueryStatementModel.forDatabaseType(databaseType) == .javascript
    }

    nonisolated private static func build(statements: [String], writesShellSyntax: Bool, verbatim: Bool) -> Prepared {
        var full = verbatim
            ? statements.joined(separator: "\n\n")
            : statements.map { $0.hasSuffix(";") ? $0 : $0 + ";" }.joined(separator: "\n\n")
        if writesShellSyntax {
            full = convertExtendedJsonToShellSyntax(full)
        }

        let nsFull = full as NSString
        let fullCount = nsFull.length
        // A confirmation is never cut: the `WHERE` clause can sit past any cut. `execute_query` takes 102,400 units,
        // which the text view renders and a SwiftUI `Text` does not.
        if verbatim {
            return Prepared(
                display: full,
                full: full,
                mode: fullCount <= treeSitterCutoff ? .rich : .plain
            )
        }
        if fullCount > maxDisplayChars {
            let head = nsFull.substring(to: maxDisplayChars)
            let remaining = fullCount - maxDisplayChars
            let note = String(
                format: String(localized: "-- … %d more characters not shown; use Copy All for the full output."),
                remaining
            )
            return Prepared(
                display: head + "\n\n" + note,
                full: full,
                mode: .truncated
            )
        }

        return Prepared(
            display: full,
            full: full,
            mode: fullCount <= treeSitterCutoff ? .rich : .plain
        )
    }

    nonisolated static func convertExtendedJsonToShellSyntax(_ mql: String) -> String {
        let pattern = #"\{"\$oid":\s*"([0-9a-fA-F]{24})"\}"#
        guard let regex = try? NSRegularExpression(pattern: pattern) else { return mql }
        let nsString = mql as NSString
        return regex.stringByReplacingMatches(
            in: mql,
            range: NSRange(location: 0, length: nsString.length),
            withTemplate: #"ObjectId("$1")"#
        )
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                Text(title ?? defaultTitle)
                    .font(.body.weight(.semibold))
                if !statements.isEmpty {
                    Text("(^[\(statements.count) statement](inflect: true))")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                }
                Spacer()
                if !statements.isEmpty {
                    Button(action: copyAll) {
                        Label(String(localized: "Copy All"), systemImage: "doc.on.doc")
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .disabled(prepared == nil)
                }
            }
            if let subtitle {
                Text(subtitle)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var defaultTitle: String {
        String(
            format: String(localized: "%@ Preview"),
            PluginManager.shared.queryLanguageName(for: databaseType)
        )
    }

    private var emptyState: some View {
        VStack(spacing: 8) {
            Image(systemName: "doc.plaintext")
                .font(.title)
                .foregroundStyle(.tertiary)
            Text(String(localized: "No pending changes"))
                .font(.body)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sql-review-empty")
    }

    private func editor(for prepared: Prepared) -> some View {
        SQLStatementPreview(prepared: prepared, databaseType: databaseType)
    }

    @ViewBuilder
    private var footer: some View {
        VStack(spacing: 8) {
            if let failure {
                InlineErrorBanner(message: failure)
            }
            HStack(spacing: 12) {
                if let onOpenInEditor {
                    Button(String(localized: "Open in Query Editor"), action: onOpenInEditor)
                        .controlSize(.small)
                        .disabled(statements.isEmpty || isExecuting)
                }
                if prepared?.mode == .truncated {
                    Label(
                        String(localized: "Output truncated for display"),
                        systemImage: "info.circle"
                    )
                    .font(.caption)
                    .foregroundStyle(.secondary)
                }
                if let warning {
                    Label(warning, systemImage: "exclamationmark.triangle")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                Spacer()

                if isExecuting {
                    ProgressView().controlSize(.small)
                }
                if let primaryAction {
                    Button(String(localized: "Cancel"), role: .cancel) { isPresented = false }
                        .keyboardShortcut(for: primaryAction.keys.cancel)
                        .secondaryActionStyle()
                        .disabled(isExecuting)
                    executeButton(primaryAction)
                        .keyboardShortcut(for: primaryAction.keys.primary)
                } else {
                    Button(String(localized: "Done")) { isPresented = false }
                        .keyboardShortcut(.cancelAction)
                }
            }
        }
    }

    // Prominent without being the default button, as `DialogButtons` draws a primary; a destructive one is not filled.
    @ViewBuilder
    private func executeButton(_ action: PrimaryAction) -> some View {
        if action.isDestructive {
            Button(action.title, role: .destructive) { perform(action) }
                .secondaryActionStyle()
                .disabled(statements.isEmpty || isExecuting || prepared == nil)
                .accessibilityIdentifier("sql-review-execute")
        } else {
            Button(action.title) { perform(action) }
                .primaryActionStyle()
                .disabled(statements.isEmpty || isExecuting || prepared == nil)
                .accessibilityIdentifier("sql-review-execute")
        }
    }

    private func perform(_ action: PrimaryAction) {
        switch action.work {
        case .immediate(let perform):
            perform()
        case .asynchronous(let perform):
            isExecuting = true
            Task {
                await perform()
                isExecuting = false
            }
        }
    }

    private func copyAll() {
        guard let prepared else { return }
        ClipboardService.shared.writeText(prepared.full)
        AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
    }
}

extension View {
    // Measured from the statements, but a short screen takes rows off it rather than push the buttons out of the window.
    func statementPreviewHeight(for statements: [String], width: CGFloat, padding: CGFloat = 0) -> some View {
        let ideal = SQLReviewSheet.statementHeight(for: statements, width: width) + 2 * padding
        return frame(
            minHeight: SQLReviewSheet.minimumStatementHeight(width: width) + 2 * padding,
            idealHeight: ideal,
            maxHeight: ideal
        )
    }
}
