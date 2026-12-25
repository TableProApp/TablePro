import SwiftUI
import TableProModels

// A connection carries any number of tags, as on the Mac: the row pushes a checkmark list, the way Settings lists
// choices that are not exclusive.
struct ConnectionTagsRow: View {
    let tags: [ConnectionTag]
    @Binding var selection: [UUID]

    private var summary: String {
        let names = selection.compactMap { id in tags.first { $0.id == id }?.name }
        return names.isEmpty ? String(localized: "None") : names.joined(separator: ", ")
    }

    var body: some View {
        NavigationLink {
            ConnectionTagsPicker(tags: tags, selection: $selection)
        } label: {
            LabeledContent("Tags") {
                Text(verbatim: summary)
                    .lineLimit(1)
            }
        }
    }
}

private struct ConnectionTagsPicker: View {
    let tags: [ConnectionTag]
    @Binding var selection: [UUID]

    var body: some View {
        List {
            ForEach(tags) { tag in
                let isSelected = selection.contains(tag.id)
                Button {
                    toggle(tag.id)
                } label: {
                    HStack {
                        Text(verbatim: tag.name)
                            .foregroundStyle(Color.primary)
                        Spacer()
                        if isSelected {
                            Image(systemName: "checkmark")
                                .foregroundStyle(.tint)
                                .accessibilityHidden(true)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .accessibilityAddTraits(isSelected ? .isSelected : [])
            }
        }
        .overlay {
            if tags.isEmpty {
                ContentUnavailableView("No Tags", systemImage: "tag", description: Text("Add tags with Manage Tags in the connection list."))
            }
        }
        .navigationTitle("Tags")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func toggle(_ id: UUID) {
        if let index = selection.firstIndex(of: id) {
            selection.remove(at: index)
        } else {
            selection.append(id)
        }
    }
}
