import SwiftUI

// A searchable checklist where a check always means "included": the value filter, Filter Databases and
// Filter Schemas, and later Export and Copy To. Select All sits over the list and a summary line under it.
struct CheckableObjectList<Item: Identifiable, Label: View>: View {
    @Binding var searchText: String
    let searchPrompt: String
    // The items the search leaves, in order.
    let items: [Item]
    let isChecked: (Item) -> Bool
    let setChecked: (Item, Bool) -> Void
    // Nil when the visible items mix checked and unchecked.
    let allChecked: Bool?
    let toggleAll: () -> Void
    var count: ((Item) -> Int)?
    var summary: String?
    var visibleRows = 8
    var focusesSearchOnAppear = false
    var onSubmit: (() -> Void)?
    var identifierPrefix = "checkable-list"
    @ViewBuilder let label: (Item) -> Label

    private var isSearching: Bool {
        !searchText.trimmingCharacters(in: .whitespaces).isEmpty
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            NativeSearchField(
                text: $searchText,
                placeholder: searchPrompt,
                onSubmit: onSubmit,
                focusOnAppear: focusesSearchOnAppear,
                accessibilityIdentifier: "\(identifierPrefix)-search"
            )

            TristateCheckbox(
                state: TristateCheckbox.State(allEnabled: allChecked),
                title: isSearching ? String(localized: "Select All Results") : String(localized: "Select All")
            ) {
                toggleAll()
            }
            .disabled(items.isEmpty)
            .accessibilityIdentifier("\(identifierPrefix)-select-all")

            list

            if let summary {
                Text(summary)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                    .accessibilityIdentifier("\(identifierPrefix)-summary")
            }
        }
    }

    @ViewBuilder
    private var list: some View {
        if items.isEmpty, isSearching {
            UnavailableStateView.search(text: searchText)
                .frame(height: ChooserMetrics.height(rows: visibleRows, headers: 0, visibleRows: visibleRows))
        } else {
            List {
                ForEach(items) { item in
                    Toggle(isOn: Binding(get: { isChecked(item) }, set: { setChecked(item, $0) })) {
                        HStack(spacing: 8) {
                            label(item)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            if let count {
                                Spacer(minLength: 8)
                                Text(count(item), format: .number)
                                    .monospacedDigit()
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    .toggleStyle(.checkbox)
                    .listRowSeparator(.hidden)
                    .accessibilityIdentifier("\(identifierPrefix)-value")
                }
            }
            .listStyle(.bordered(alternatesRowBackgrounds: false))
            .frame(height: ChooserMetrics.height(rows: max(items.count, 3), headers: 0, visibleRows: visibleRows))
        }
    }
}
