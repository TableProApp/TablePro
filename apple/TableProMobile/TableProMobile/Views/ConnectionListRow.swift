import SwiftUI
import TableProConnectionLibrary
import TableProModels

struct ConnectionListRow: View {
    @Environment(\.editMode) private var editMode
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    let model: ConnectionListRowModel
    let isRenaming: Bool
    let onCommitRename: (String) -> Void
    let onCancelRename: () -> Void

    @State private var draftName = ""
    @FocusState private var isNameFieldFocused: Bool

    private var isEditing: Bool {
        editMode?.wrappedValue.isEditing == true
    }

    // The list's selection opens the row, so the split view marks the open connection and a collapsed one pushes it.
    var body: some View {
        if isRenaming {
            content
        } else if isEditing {
            content
                .accessibilityElement(children: .combine)
                .accessibilityLabel(model.accessibilityLabel)
        } else {
            content
                .contentShape(Rectangle())
                .accessibilityElement(children: .combine)
                .accessibilityLabel(model.accessibilityLabel)
                .accessibilityHint(accessibilityHint)
                .accessibilityAddTraits(.isButton)
        }
    }

    private var accessibilityHint: Text {
        model.isMacOnly ? Text("Explains why it can't open here.") : Text("Opens this connection")
    }

    private var lineLimit: Int? {
        dynamicTypeSize.isAccessibilitySize ? nil : 1
    }

    private var contentLayout: AnyLayout {
        dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(spacing: 12))
    }

    private var content: some View {
        contentLayout {
            ConnectionTile(type: model.type, iconName: model.iconName, color: model.color)
                .opacity(model.isMacOnly ? 0.5 : 1)

            VStack(alignment: .leading, spacing: 3) {
                title
                Text(model.presentation.detailLine)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(lineLimit)
                if model.isMacOnly {
                    Label(MacOnlyConnection.status, systemImage: "laptopcomputer")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(lineLimit)
                }
                if !model.captionText.isEmpty {
                    Text(verbatim: model.captionText)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(lineLimit)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            ConnectionRowAccessories(model: model)
        }
    }

    @ViewBuilder
    private var title: some View {
        if isRenaming {
            TextField("Name", text: $draftName)
                .font(.body)
                .focused($isNameFieldFocused)
                .submitLabel(.done)
                .textInputAutocapitalization(.words)
                .onSubmit { onCommitRename(draftName) }
                .onKeyPress(.escape) {
                    onCancelRename()
                    return .handled
                }
                .onAppear {
                    draftName = model.title
                    isNameFieldFocused = true
                }
                .onChange(of: isNameFieldFocused) { _, focused in
                    guard !focused else { return }
                    onCommitRename(draftName)
                }
        } else {
            Text(model.title)
                .font(.body)
                .foregroundStyle(model.isMacOnly ? .secondary : .primary)
                .lineLimit(lineLimit)
        }
    }
}

// The identity color tints the engine glyph only; the tile stays a system fill so no row reads as an alarm.
struct ConnectionTile: View {
    let type: DatabaseType
    let iconName: String?
    let color: ConnectionColor

    @ScaledMetric(relativeTo: .body) private var side: CGFloat = 32
    @ScaledMetric(relativeTo: .body) private var iconSize: CGFloat = 18

    var body: some View {
        DatabaseIconView(
            type: type,
            iconName: iconName,
            size: iconSize,
            tint: color == .none ? nil : ConnectionColorPicker.swiftUIColor(for: color)
        )
        .frame(width: side, height: side)
        .background(.quaternary, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
        .accessibilityHidden(true)
    }
}

// Trailing marks, each spoken through the row's label: the live state, Safe Mode, an open transaction, a favorite.
private struct ConnectionRowAccessories: View {
    let model: ConnectionListRowModel

    var body: some View {
        let status = ConnectionStatusPresentation(model.status)
        HStack(spacing: 6) {
            if let symbol = status.symbol {
                if symbol == .progress {
                    ProgressView()
                        .controlSize(.small)
                } else if let name = symbol.systemName {
                    Image(systemName: name)
                        .foregroundStyle(status.tint.color)
                }
            } else if model.status == .connected, let text = model.presentation.statusText {
                Text(text)
                    .foregroundStyle(.secondary)
            }
            if let safeModeSymbol = model.safeModeSymbol {
                Image(systemName: safeModeSymbol)
                    .foregroundStyle(.secondary)
            }
            if model.holdsTransaction {
                Image(systemName: TransactionIndicatorContent.openSymbolName)
                    .foregroundStyle(.orange)
            }
            if model.showsFavoriteMark {
                Image(systemName: "star.fill")
                    .foregroundStyle(.yellow)
            }
        }
        .font(.caption)
        .accessibilityHidden(true)
    }
}

struct ConnectionGroupRowLabel: View {
    let group: ConnectionGroup
    let connectionCount: Int

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: LibraryGlyph.groupSymbol(group.iconName))
                .foregroundStyle(group.color == .none ? Color.secondary : ConnectionColorPicker.swiftUIColor(for: group.color))
                .accessibilityHidden(true)
            Text(verbatim: group.name)
                .lineLimit(1)
            Spacer()
            Text("\(connectionCount)")
                .foregroundStyle(.secondary)
                .monospacedDigit()
        }
        .accessibilityElement(children: .combine)
    }
}

struct ConnectionTreeGroup: Identifiable {
    let id: UUID
    let children: [LibraryNode]
    let connectionCount: Int
}

struct ConnectionTreeLevel<ConnectionRow: View, GroupLabel: View>: View {
    let nodes: [LibraryNode]
    let canReorder: Bool
    let isExpanded: (UUID) -> Binding<Bool>
    let connectionRow: (UUID) -> ConnectionRow
    let groupLabel: (UUID, Int) -> GroupLabel
    let reorderGroups: ([UUID]) -> Void
    let reorderConnections: ([UUID]) -> Void

    var body: some View {
        let groups = nodes.compactMap { node -> ConnectionTreeGroup? in
            guard case .group(let id, let children, let count) = node else { return nil }
            return ConnectionTreeGroup(id: id, children: children, connectionCount: count)
        }
        let connectionIds = nodes.compactMap { node -> UUID? in
            guard case .connection(let id) = node else { return nil }
            return id
        }

        ForEach(groups) { group in
            DisclosureGroup(isExpanded: isExpanded(group.id)) {
                ConnectionTreeLevel(
                    nodes: group.children,
                    canReorder: canReorder,
                    isExpanded: isExpanded,
                    connectionRow: connectionRow,
                    groupLabel: groupLabel,
                    reorderGroups: reorderGroups,
                    reorderConnections: reorderConnections
                )
            } label: {
                groupLabel(group.id, group.connectionCount)
            }
        }
        .onMove(perform: canReorder ? reorder(groups.map(\.id), with: reorderGroups) : nil)

        ForEach(connectionIds, id: \.self) { id in
            connectionRow(id)
        }
        .onMove(perform: canReorder ? reorder(connectionIds, with: reorderConnections) : nil)
    }

    private func reorder(_ ids: [UUID], with commit: @escaping ([UUID]) -> Void) -> (IndexSet, Int) -> Void {
        { source, destination in
            var ordered = ids
            ordered.move(fromOffsets: source, toOffset: destination)
            commit(ordered)
        }
    }
}
