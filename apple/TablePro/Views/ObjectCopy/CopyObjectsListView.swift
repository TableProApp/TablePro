//
//  CopyObjectsListView.swift
//  TablePro
//
//  The objects the source has, with the ones taking part ticked.
//

import SwiftUI
import TableProPluginKit

internal struct CopyObjectsListView: View {
    @ObservedObject internal var session: ObjectCopySession

    internal var body: some View {
        list
            .padding([.leading, .top])
            .frame(maxHeight: .infinity, alignment: .top)
    }

    // Nil while the shown objects mix checked and unchecked, so Select All reads as mixed.
    private var allShownChecked: Bool? {
        if !session.canDeselectAllFiltered { return false }
        return session.canSelectAllFiltered ? nil : true
    }

    @ViewBuilder
    private var list: some View {
        if session.isLoadingObjects {
            CopySourceStates.loading
        } else if let message = session.catalogError {
            CopySourceStates.failed(message) { Task { await session.loadObjects() } }
        } else if session.availableObjects.isEmpty {
            CopySourceStates.empty(String(localized: "This database reports no objects."))
        } else {
            // The shared checklist: a check always means the object takes part, and the count covers the whole
            // selection, so a search never hides how much is ticked outside it.
            CheckableObjectList(
                searchText: $session.searchText,
                searchPrompt: String(localized: "Search"),
                listLabel: String(localized: "Objects"),
                items: session.filteredObjects,
                isChecked: { session.selectedObjectIds.contains($0.id) },
                setChecked: { session.setSelected($0, $1) },
                allChecked: allShownChecked,
                toggleAll: {
                    if session.canSelectAllFiltered {
                        session.selectAll()
                    } else {
                        session.selectNone()
                    }
                },
                summary: session.selectionSummary,
                visibleRows: 12,
                identifierPrefix: "copy-objects"
            ) { object in
                Label {
                    // The signature or the owning table, not just the name: two overloads and two same-named
                    // triggers are two rows and have to read as two.
                    Text(object.displayName)
                } icon: {
                    Image(systemName: ObjectKind(object.kind).symbolName)
                        .foregroundStyle(.secondary)
                        .accessibilityLabel(object.kind.displayName)
                }
            } accessory: { object in
                HStack(spacing: 6) {
                    scopeSummary(object)
                    if session.allowsRowFilter(for: object) {
                        filterButton(object)
                    }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("copy-objects-list")
        }
    }

    /// Shown only where the filter would act. A copy switched to structure only carries no rows for
    /// a `WHERE` to narrow, and a row still advertising one would misreport what is about to happen.
    @ViewBuilder
    private func scopeSummary(_ object: ObjectCopySelection) -> some View {
        let scope = session.rowScope(for: object)
        if session.allowsRowFilter(for: object), !scope.isUnrestricted, !scope.summary.isEmpty {
            Text(scope.summary)
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .accessibilityIdentifier("copy-objects-row-scope-\(object.qualifiedName)")
        }
    }

    /// The same editor the export tree narrows a table with, minus its column list: a copy that
    /// also writes the structure would otherwise build a table whose columns and whose `INSERT`
    /// disagree.
    private func filterButton(_ object: ObjectCopySelection) -> some View {
        /// Filled for a refused filter as well as a working one. A filter the sanitizer threw out
        /// is the one the user most needs to find again, and it is also the one holding Continue.
        let isFiltered = session.hasRowFilter(for: object)
        return Button {
            session.rowFilterObjectId = object.id
        } label: {
            Image(systemName: isFiltered
                ? "line.3.horizontal.decrease.circle.fill"
                : "line.3.horizontal.decrease.circle")
                .iconControlArea()
        }
        .buttonStyle(.borderless)
        .foregroundStyle(isFiltered ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.secondary))
        .help(String(localized: "Choose which rows of this table are copied"))
        .accessibilityLabel(String(localized: "Filter rows"))
        .accessibilityIdentifier("copy-objects-row-filter-\(object.qualifiedName)")
        .popover(
            isPresented: Binding(
                get: { session.rowFilterObjectId == object.id },
                set: { if !$0, session.rowFilterObjectId == object.id { session.rowFilterObjectId = nil } }
            ),
            arrowEdge: .trailing
        ) {
            ExportRowScopeEditor(
                objectName: object.displayName,
                availableColumns: [],
                scope: Binding(
                    get: { session.rowScope(for: object) },
                    set: { session.setRowScope($0, for: object) }
                ),
                dismiss: { session.rowFilterObjectId = nil }
            )
        }
    }
}

// What the source list shows before there is a list, the same for objects and for rows only.
@MainActor
internal enum CopySourceStates {
    static var loading: some View {
        StatePane(.loading(.init(title: String(localized: "Reading the source…"))))
    }

    // A server's message can hold characters that do not show, so they are named.
    static func failed(_ message: String, retry: @escaping @MainActor () -> Void) -> some View {
        StatePane(.failed(.init(
            title: String(localized: "Couldn't Read the Source"),
            message: RevealedText(message).plainText,
            primary: PaneAction(String(localized: "Try Again"), identifier: "copy-source-retry", perform: retry),
            messageIdentifier: "copy-source-error"
        )))
    }

    static func empty(_ message: String) -> some View {
        StatePane(.empty(.init(title: String(localized: "Nothing to Copy"), message: message, systemImage: "tray")))
    }
}

extension ObjectKind {
    init(_ kind: CompareObjectKind) {
        switch kind {
        case .table: self = .table
        case .view: self = .view
        case .materializedView: self = .materializedView
        case .procedure: self = .procedure
        case .function: self = .function
        case .trigger: self = .trigger
        case .sequence: self = .sequence
        }
    }
}
