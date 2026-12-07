import SwiftUI

// A Settings page that is one list: notices above it, the bordered list with its empty state and +, - bar, and the
// note that explains the list below it, as System Settings sets text under a table.
struct SettingsListPage<Header: View, Content: View, EmptyState: View, Bar: View>: View {
    private let identifier: String
    private let note: String?
    private let header: Header
    private let content: Content
    private let emptyState: EmptyState
    private let bar: Bar

    init(
        identifier: String,
        note: String? = nil,
        @ViewBuilder header: () -> Header,
        @ViewBuilder content: () -> Content,
        @ViewBuilder emptyState: () -> EmptyState,
        @ViewBuilder bar: () -> Bar
    ) {
        self.identifier = identifier
        self.note = note
        self.header = header()
        self.content = content()
        self.emptyState = emptyState()
        self.bar = bar()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            header
            BorderedList {
                content
            } emptyState: {
                emptyState
            } bar: {
                bar
            }
            .frame(maxHeight: .infinity)
            if let note {
                Text(verbatim: note)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(20)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }
}

extension SettingsListPage where Header == EmptyView {
    init(
        identifier: String,
        note: String? = nil,
        @ViewBuilder content: () -> Content,
        @ViewBuilder emptyState: () -> EmptyState,
        @ViewBuilder bar: () -> Bar
    ) {
        self.init(identifier: identifier, note: note, header: { EmptyView() }, content: content, emptyState: emptyState, bar: bar)
    }
}

// What a Settings list asks before it removes an item. Delete, the minus button and the context menu all ask this.
struct SettingsRemoval: Identifiable {
    let id = UUID()
    let title: String
    let message: String
    let actionTitle: String
    let perform: @MainActor () -> Void

    init(title: String, message: String, actionTitle: String = String(localized: "Delete"), perform: @escaping @MainActor () -> Void) {
        self.title = title
        self.message = message
        self.actionTitle = actionTitle
        self.perform = perform
    }
}

extension View {
    func settingsRemovalPrompt(_ removal: Binding<SettingsRemoval?>) -> some View {
        alert(
            removal.wrappedValue?.title ?? "",
            isPresented: Binding(
                get: { removal.wrappedValue != nil },
                set: { if !$0 { removal.wrappedValue = nil } }
            ),
            presenting: removal.wrappedValue
        ) { item in
            Button(item.actionTitle, role: .destructive) { item.perform() }
            Button(String(localized: "Cancel"), role: .cancel) {}
        } message: { item in
            Text(verbatim: item.message)
        }
    }

    // Double-click or Return edits the row, Delete removes the selection, and the context menu offers each.
    func settingsListCommands<ID: Hashable>(
        selection: ID?,
        onEdit: @escaping (ID) -> Void,
        onDuplicate: ((ID) -> Void)? = nil,
        removeTitle: String,
        onRemove: ((ID) -> Void)?
    ) -> some View {
        contextMenu(forSelectionType: ID.self) { ids in
            if ids.count == 1, let id = ids.first {
                Button(String(localized: "Edit…")) { onEdit(id) }
                if let onDuplicate {
                    Button(String(localized: "Duplicate")) { onDuplicate(id) }
                }
                if let onRemove {
                    Divider()
                    Button(removeTitle, role: .destructive) { onRemove(id) }
                }
            }
        } primaryAction: { ids in
            if ids.count == 1, let id = ids.first { onEdit(id) }
        }
        .onDeleteCommand(perform: selection.flatMap { id in onRemove.map { remove in { remove(id) } } })
    }
}

// A list row's name and the one line under it.
struct SettingsListRowLabel: View {
    let title: String
    let detail: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: title)
            if let detail, !detail.isEmpty {
                Text(verbatim: detail)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
        .lineLimit(1)
        .truncationMode(.middle)
    }
}
