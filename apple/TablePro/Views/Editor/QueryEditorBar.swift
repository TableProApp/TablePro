//
//  QueryEditorBar.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// The query tab's own bar: what the editor runs against, and what it can do to the query. Run and Stop are the
// window's, in the toolbar.
struct QueryEditorBar: View {
    let scope: QueryScopeBarModel
    let commands: QueryCommandAvailability
    let isExecuting: Bool
    let vimMode: VimMode?
    // The first-run tip pointing at query history, on the trailing control where Run used to stand.
    let showsHistoryTip: Bool

    let hasParameters: Bool
    let parametersVisible: Bool

    let onAIAction: (AIQueryAction) -> Void
    let onToggleParameters: () -> Void
    let onExplain: (ExplainVariant?) -> Void
    let onFormat: () -> Void
    let onSaveAsFavorite: () -> Void
    let onContainerChanged: (String) -> Void

    var body: some View {
        HStack(spacing: 8) {
            QueryContainerPicker(
                containers: scope.containers,
                selectedName: scope.selectedName,
                entityName: scope.entityName,
                isReadOnly: scope.isReadOnly,
                schemaName: scope.schemaName,
                onChange: onContainerChanged
            )
            // A run moved to another database mid-flight would either land its rows there or lose what it committed.
            .disabled(isExecuting)

            if let vimMode {
                VimModeIndicatorView(mode: vimMode)
            }

            Spacer(minLength: 8)

            if hasParameters {
                parametersToggle
            }

            editingCommands

            if commands.aiActions.isVisible {
                aiControl
            }

            explainControl
                .historyTipAnchor(isEnabled: showsHistoryTip)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .paneBarBackground()
        .accessibilityIdentifier("query-editor-bar")
    }

    // Adjacent related commands read as one control rather than as scattered singletons.
    private var editingCommands: some View {
        ControlGroup {
            Button(String(localized: "Format"), systemImage: "text.alignleft", action: onFormat)
                .disabled(!commands.canFormat)
                .help(commands.formatHint)

            Button(String(localized: "Save as Favorite"), systemImage: "star", action: onSaveAsFavorite)
                .disabled(!commands.canSaveAsFavorite)
                .help(commands.favoriteHint)
        }
        .labelStyle(.iconOnly)
        .controlSize(.small)
        .fixedSize()
    }

    // The panel stays open once shown, so Run runs; this is the way back to it after it is closed.
    private var parametersToggle: some View {
        Toggle(isOn: Binding(get: { parametersVisible }, set: { _ in onToggleParameters() })) {
            Label(String(localized: "Parameters"), systemImage: "curlybraces")
        }
        .toggleStyle(.button)
        .labelStyle(.iconOnly)
        .controlSize(.small)
        .fixedSize()
        .help(String(localized: "Show or hide the query's parameters"))
        .accessibilityIdentifier("query-parameters-toggle")
    }

    private var aiControl: some View {
        ControlGroup {
            Button(String(localized: "Review"), systemImage: "sparkles") { onAIAction(.review) }
                .labelStyle(.titleAndIcon)
                .help(commands.aiReviewHint)
                .accessibilityLabel(AIQueryAction.review.menuTitle)
                .accessibilityIdentifier("query-ai-review")

            Menu {
                ForEach(AIQueryAction.editorActions, id: \.self) { action in
                    Button(action.menuTitle, systemImage: action.systemImage) { onAIAction(action) }
                }
            } label: {
                Label { Text("AI Actions") } icon: { EmptyView() }
            }
            .labelStyle(.iconOnly)
            .menuIndicator(.visible)
            .help(String(localized: "AI Actions"))
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "AI Actions"))
            .accessibilityIdentifier("query-ai-menu")
        }
        .controlSize(.small)
        .fixedSize()
        .disabled(!commands.aiActions.isEnabled)
    }

    // A pull-down only when the engine has several plans to offer.
    @ViewBuilder
    private var explainControl: some View {
        if commands.explainVariants.count <= 1 {
            Button(String(localized: "Explain")) {
                onExplain(commands.explainVariants.first)
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .disabled(!commands.canExplain)
            .help(commands.explainHint)
            .accessibilityIdentifier("query-explain")
        } else {
            Menu(String(localized: "Explain")) {
                ForEach(commands.explainVariants) { variant in
                    Button(variant.label) { onExplain(variant) }
                }
            }
            .menuStyle(.button)
            .buttonStyle(.bordered)
            .controlSize(.small)
            .fixedSize()
            .disabled(!commands.canExplain)
            .help(commands.explainHint)
            .accessibilityIdentifier("query-explain")
        }
    }
}
