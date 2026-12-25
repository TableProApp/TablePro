//
//  AIChatWalkthroughBlockView.swift
//  TablePro
//

import SwiftUI
import TableProTheme

// A suggested change in the transcript's own scroll: the shared diff view (no inner scroll view, HIG Scroll views),
// steps as disclosures, a question about a step asked in the one composer, and Apply to Editor that applies at once,
// since the editor's undo and the tab's version take it back (HIG Alerts: no alert for an undoable action).
struct AIChatWalkthroughBlockView: View {
    @ObservedObject var block: ChatContentBlock

    @EnvironmentObject private var viewModel: AIChatViewModel
    @Environment(\.commandActions) private var actions
    @ObservedObject private var themeEngine = ThemeEngine.shared

    @State private var expandedStepIDs: Set<UUID> = []
    @State private var presentation: SqlWalkthroughPresentation?

    private var walkthrough: SqlWalkthroughBlock? {
        if case .sqlWalkthrough(let value) = block.kind { return value }
        return nil
    }

    var body: some View {
        if let walkthrough {
            content(for: walkthrough)
                .task(id: block.id) {
                    presentation = SqlWalkthroughPresentation(block: walkthrough)
                }
        }
    }

    @ViewBuilder
    private func content(for walkthrough: SqlWalkthroughBlock) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            header(hasDiff: walkthrough.hasDiff)
            if let presentation {
                if walkthrough.hasDiff {
                    diff(for: walkthrough, presentation: presentation)
                } else {
                    AIChatCodeBlockView(
                        code: presentation.sourceLines.joined(separator: "\n"),
                        language: "sql",
                        offersInsert: false
                    )
                    truncationFooter(hidden: presentation.hiddenSourceListingLines)
                }
                if !walkthrough.envelope.steps.isEmpty {
                    stepList(walkthrough.envelope.steps, presentation: presentation)
                }
            }
            if let afterSQL = walkthrough.envelope.afterSQL, !afterSQL.isEmpty {
                applyControls(afterSQL: afterSQL, walkthrough: walkthrough)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contextMenu {
            if walkthrough.hasDiff {
                diffLayoutPicker
                    .pickerStyle(.inline)
            }
        }
        .onAppear { autoExpandFirstStep(walkthrough.envelope.steps) }
    }

    // A pop-up, since two titled segments do not fit beside the heading in a narrow pane.
    private func header(hasDiff: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(String(localized: "Suggested Change"))
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                Text(String(localized: "Review it before you apply it."))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            if hasDiff {
                Spacer(minLength: 0)
                diffLayoutPicker
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .controlSize(.small)
                    .fixedSize()
                    .help(String(localized: "Diff Layout"))
                    .accessibilityIdentifier("walkthrough-diff-layout")
            }
        }
    }

    private var diffLayoutPicker: some View {
        Picker(String(localized: "Diff Layout"), selection: diffStyleBinding) {
            Text(String(localized: "Unified")).tag(SqlWalkthroughDiffStyle.unified)
            Text(String(localized: "Side by Side")).tag(SqlWalkthroughDiffStyle.split)
        }
    }

    @ViewBuilder
    private func diff(for walkthrough: SqlWalkthroughBlock, presentation: SqlWalkthroughPresentation) -> some View {
        TextDiffView(
            pairs: presentation.splitPairs,
            beforeLabel: String(localized: "Before"),
            afterLabel: String(localized: "After"),
            layout: walkthrough.diffStyle == .split ? .split : .unified
        )
        .accessibilityLabel(String(localized: "Suggested change"))
        truncationFooter(hidden: presentation.hiddenLinesDrawnFromPairs(for: walkthrough.diffStyle))
    }

    private func stepList(_ steps: [SqlWalkthroughStep], presentation: SqlWalkthroughPresentation) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(steps.enumerated()), id: \.element.id) { index, step in
                stepRow(step, index: index, presentation: presentation)
            }
        }
    }

    private func stepRow(_ step: SqlWalkthroughStep, index: Int, presentation: SqlWalkthroughPresentation) -> some View {
        DisclosureGroup(isExpanded: stepBinding(step.id)) {
            VStack(alignment: .leading, spacing: 6) {
                if !step.why.isEmpty {
                    Text(step.why)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                if let anchor = presentation.resolvedAnchor(step.anchor),
                   let snippet = presentation.anchoredSnippet(for: anchor) {
                    Text(snippet)
                        .font(Font(themeEngine.editorFonts.font(for: .caption1)))
                        .themeForeground(.editorText, native: .primary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(6)
                        .codeWellBackground()
                        .accessibilityLabel(String(localized: "Lines this step changes"))
                }
                Button {
                    ask(about: step, index: index)
                } label: {
                    Label(String(localized: "Ask About This Step"), systemImage: Self.askSymbol)
                }
                .buttonStyle(.borderless)
                .controlSize(.small)
                .disabled(viewModel.isStreaming)
                .help(String(localized: "Attach this step to the message field"))
            }
            .padding(.top, 4)
        } label: {
            stepLabel(step, index: index)
        }
    }

    private func stepLabel(_ step: SqlWalkthroughStep, index: Int) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(String(format: String(localized: "%1$d. %2$@"), index + 1, step.title))
                .fontWeight(.medium)
                .fixedSize(horizontal: false, vertical: true)
            // Only the step that matters most carries a mark, a symbol and a word, never a color alone.
            if step.importance == .critical {
                Label(String(localized: "Important"), systemImage: "exclamationmark.triangle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private static var askSymbol: String {
        if #available(macOS 15.0, *) { return "bubble.and.pencil" }
        return "text.bubble"
    }

    private func applyControls(afterSQL: String, walkthrough: SqlWalkthroughBlock) -> some View {
        HStack {
            Spacer(minLength: 0)
            Button(String(localized: "Apply to Editor")) {
                actions?.applyAISuggestion(afterSQL, replacing: walkthrough.beforeSQL, source: walkthrough.source)
            }
            .secondaryActionStyle()
            .controlSize(.small)
            .disabled(actions == nil)
            .help(actions == nil
                ? String(localized: "Open a connection to apply")
                : String(localized: "Replaces the statement in the editor; Undo takes it back. Nothing runs until you run it."))
        }
    }

    @ViewBuilder
    private func truncationFooter(hidden: Int) -> some View {
        if hidden > 0 {
            Text(ItemCountPhrase.moreLines(hidden))
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    // MARK: - Bindings & actions

    private var diffStyleBinding: Binding<SqlWalkthroughDiffStyle> {
        Binding(
            get: { walkthrough?.diffStyle ?? .unified },
            set: { newValue in
                guard var updated = walkthrough else { return }
                updated.diffStyle = newValue
                block.setKind(.sqlWalkthrough(updated))
            }
        )
    }

    private func stepBinding(_ id: UUID) -> Binding<Bool> {
        Binding(
            get: { expandedStepIDs.contains(id) },
            set: { isOpen in
                if isOpen { expandedStepIDs.insert(id) } else { expandedStepIDs.remove(id) }
            }
        )
    }

    // The step goes into the composer as a token and the person writes the question there: one input, as Xcode's
    // annotations add a reference to its message field.
    private func ask(about step: SqlWalkthroughStep, index: Int) {
        viewModel.attach(.walkthroughStep(WalkthroughStepContext(
            walkthroughId: block.id,
            number: index + 1,
            title: step.title,
            reason: step.why
        )))
        viewModel.composerDraft.focusRequest &+= 1
    }

    private func autoExpandFirstStep(_ steps: [SqlWalkthroughStep]) {
        guard expandedStepIDs.isEmpty, let first = steps.first else { return }
        expandedStepIDs.insert(first.id)
    }
}
