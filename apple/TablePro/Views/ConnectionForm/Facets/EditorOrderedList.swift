//
//  EditorOrderedList.swift
//  TablePro
//

import AppKit
import SwiftUI

// An ordered list as System Settings shows one in a form: a bordered list sized to its rows, drag to reorder,
// Delete or − to remove, + to add, and the row's commands in its context menu and in Actions. Double-click runs the
// row's primary action, which renames where an entry has a name.
struct EditorOrderedList<Entry: Identifiable, Row: View, Menu: View>: View where Entry.ID == UUID {
    let entries: [Entry]
    @Binding var selection: Set<UUID>
    let identifier: String
    let accessibilityLabel: String
    let addHelp: String
    let removeHelp: String
    let onAdd: () -> Void
    let onRemove: (Set<UUID>) -> Void
    let onMove: (IndexSet, Int) -> Void
    var onPrimaryAction: (UUID) -> Void = { _ in }
    // Lines a row takes: its name and folder, and a third when it carries a notice.
    var lines: (Entry) -> Int = { _ in 2 }
    @ViewBuilder let row: (Entry, Int) -> Row
    @ViewBuilder let menu: (Set<UUID>) -> Menu

    // The list grows with its rows and scrolls past about six.
    private var listHeight: CGFloat {
        let lineHeight = NSFont.preferredFont(forTextStyle: .body).boundingRectForFont.height
        let rowPadding: CGFloat = 14
        let content = entries.reduce(CGFloat(0)) { $0 + CGFloat(lines($1)) * lineHeight + rowPadding }
        let floor = (lineHeight * 2 + rowPadding) * 2
        let cap = (lineHeight * 2 + rowPadding) * 6
        return min(max(content, floor), cap)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            List(selection: $selection) {
                ForEach(Array(entries.enumerated()), id: \.element.id) { index, entry in
                    row(entry, index)
                        .accessibilityElement(children: .contain)
                        .accessibilityActions {
                            if index > 0 {
                                Button(String(localized: "Move Up")) { onMove(IndexSet(integer: index), index - 1) }
                            }
                            if index < entries.count - 1 {
                                Button(String(localized: "Move Down")) { onMove(IndexSet(integer: index), index + 2) }
                            }
                        }
                }
                .onMove(perform: onMove)
            }
            .listStyle(.bordered(alternatesRowBackgrounds: false))
            .accessibilityLabel(accessibilityLabel)
            .frame(height: listHeight)
            .contextMenu(forSelectionType: UUID.self) { ids in
                menu(ids)
            } primaryAction: { ids in
                guard ids.count == 1, let id = ids.first else { return }
                onPrimaryAction(id)
            }
            .onDeleteCommand {
                guard !selection.isEmpty else { return }
                onRemove(selection)
            }
            .accessibilityIdentifier("\(identifier)-list")

            HStack(spacing: 0) {
                Button(action: onAdd) {
                    Image(systemName: "plus")
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .help(addHelp)
                .accessibilityLabel(addHelp)
                .accessibilityIdentifier("\(identifier)-add")
                Divider()
                    .frame(height: 14)
                Button {
                    onRemove(selection)
                } label: {
                    Image(systemName: "minus")
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .disabled(selection.isEmpty)
                .help(removeHelp)
                .accessibilityLabel(removeHelp)
                .accessibilityIdentifier("\(identifier)-remove")
                Divider()
                    .frame(height: 14)
                // Qualified: `Menu` here is the generic parameter.
                SwiftUI.Menu {
                    menu(selection)
                } label: {
                    Image(systemName: "ellipsis.circle")
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .menuStyle(.button)
                .buttonStyle(.plain)
                .menuIndicator(.hidden)
                .fixedSize()
                .disabled(selection.isEmpty)
                .help(String(localized: "Actions"))
                .accessibilityLabel(String(localized: "Actions"))
                .accessibilityIdentifier("\(identifier)-actions")
                Spacer()
            }
            .buttonStyle(.borderless)
            .padding(.top, 4)
        }
    }
}

// A file's name over its folder, and what is wrong with it, for a row of an ordered file list.
struct EditorFileRowLabel<Title: View>: View {
    let path: String
    let notice: String?
    @ViewBuilder let title: () -> Title

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            title()
            Text(verbatim: (path as NSString).abbreviatingWithTildeInPath)
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .help(path)
            if let notice {
                NoticeLabel(notice)
                    .font(.callout)
            }
        }
    }
}
