import SwiftUI

// A searchable checklist where a check always means "included": the value filter, Filter Databases and
// Filter Schemas, and later Export and Copy To. Select All sits over the list and a summary line under it.
struct CheckableObjectList<Item: Identifiable, Label: View, Accessory: View>: View {
    @Binding var searchText: String
    let searchPrompt: String
    let listLabel: String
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
    // Beside the checkbox, never in its label: a button there would flip the check on the way.
    @ViewBuilder var accessory: (Item) -> Accessory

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
                    .accessibilityIdentifier("\(identifierPrefix)-value")
                    .modifier(CheckableRowAccessory(accessory: accessory(item)))
                    .listRowSeparator(.hidden)
                }
            }
            .listStyle(.bordered(alternatesRowBackgrounds: false))
            .accessibilityLabel(listLabel)
            .frame(height: ChooserMetrics.height(rows: max(items.count, 3), headers: 0, visibleRows: visibleRows))
        }
    }
}

extension CheckableObjectList where Accessory == EmptyView {
    init(
        searchText: Binding<String>,
        searchPrompt: String,
        listLabel: String,
        items: [Item],
        isChecked: @escaping (Item) -> Bool,
        setChecked: @escaping (Item, Bool) -> Void,
        allChecked: Bool?,
        toggleAll: @escaping () -> Void,
        count: ((Item) -> Int)? = nil,
        summary: String? = nil,
        visibleRows: Int = 8,
        focusesSearchOnAppear: Bool = false,
        onSubmit: (() -> Void)? = nil,
        identifierPrefix: String = "checkable-list",
        @ViewBuilder label: @escaping (Item) -> Label
    ) {
        self.init(
            searchText: searchText,
            searchPrompt: searchPrompt,
            listLabel: listLabel,
            items: items,
            isChecked: isChecked,
            setChecked: setChecked,
            allChecked: allChecked,
            toggleAll: toggleAll,
            count: count,
            summary: summary,
            visibleRows: visibleRows,
            focusesSearchOnAppear: focusesSearchOnAppear,
            onSubmit: onSubmit,
            identifierPrefix: identifierPrefix,
            label: label,
            accessory: { _ in EmptyView() }
        )
    }
}

private struct CheckableRowAccessory<Accessory: View>: ViewModifier {
    let accessory: Accessory

    func body(content: Content) -> some View {
        if Accessory.self == EmptyView.self {
            content
        } else {
            HStack(spacing: 6) {
                content
                Spacer(minLength: 8)
                accessory
            }
        }
    }
}
