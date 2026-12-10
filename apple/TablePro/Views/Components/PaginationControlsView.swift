import SwiftUI

// "1 of 3"; an estimated total is marked, so a page count nobody can trust never looks exact.
struct PageLabel: Equatable {
    let text: String
    let accessibilityValue: String

    init(pagination: PaginationState) {
        let current = pagination.currentPage
        let total = pagination.totalPages
        if pagination.hasExactRowCount {
            text = String(localized: "\(current) of \(total)")
        } else if pagination.hasRowCountTotal {
            text = String(localized: "\(current) of ~\(total)")
        } else {
            text = String(format: String(localized: "Page %d"), current)
        }
        accessibilityValue = pagination.hasRowCountTotal
            ? String(format: String(localized: "Page %d of %d"), current, total)
            : String(format: String(localized: "Page %d"), current)
    }
}

// Previous and Next around the page label, whose menu holds rows per page and Go to Page. First and Last live in Data > Page.
struct PaginationControlsView: View {
    @ObservedObject private var keyboard = AppSettingsManager.shared.keyboardSlice
    let pagination: PaginationState
    let loadedRowCount: Int
    // Not displayed: a change discards a half-typed page number so it cannot be submitted against the next tab.
    let tabId: UUID?
    var showsPageNavigation = true
    var maximumPageSize: Int?
    let callbacks: PaginationCallbacks

    @State private var showJumpPopover = false
    @State private var showCustomPopover = false
    @State private var jumpPage: Int?
    @State private var customPageSize: Int?
    @FocusState private var isJumpFocused: Bool
    @FocusState private var isCustomFocused: Bool

    private static let pageSizePresets = [5, 10, 20, 100, 500, 1_000]

    // Bounded: pasting `Int.max` as the page size trapped the next status bar render.
    static let maximumPageSize = 1_000_000

    static func pageSizePresets(upTo maximum: Int?) -> [Int] {
        guard let maximum else { return pageSizePresets }
        return pageSizePresets.filter { $0 <= maximum }
    }

    private var customPageSizeLimit: Int {
        min(maximumPageSize ?? Self.maximumPageSize, Self.maximumPageSize)
    }

    var body: some View {
        HStack(spacing: 0) {
            if showsPageNavigation {
                navButton(
                    "chevron.backward",
                    label: String(localized: "Previous page"),
                    enabled: pagination.hasPreviousPage,
                    action: callbacks.onPrevious,
                    shortcut: .previousPage
                )
                pageMenu
                navButton(
                    "chevron.forward",
                    label: String(localized: "Next page"),
                    enabled: pagination.canGoToNextPage(loadedRowCount: loadedRowCount),
                    action: callbacks.onNext,
                    shortcut: .nextPage
                )
            } else {
                pageSizeMenu
            }
        }
        .onChange(of: tabId) { _ in
            showJumpPopover = false
            showCustomPopover = false
            jumpPage = nil
            customPageSize = nil
        }
    }

    // An engine that cannot seek has no page to name, so its one control is rows per page.
    private var pageSizeMenu: some View {
        Menu {
            pageSizeMenuItems
        } label: {
            Text(pagination.pageSize.formatted())
                .monospacedDigit()
                .accessibilityLabel(String(localized: "Rows per page"))
        }
        .menuStyle(.button)
        .fixedSize()
        .controlSize(.small)
        .disabled(pagination.isLoading)
        .help(String(localized: "Rows per page"))
        .accessibilityValue(pagination.pageSize.formatted())
        .accessibilityIdentifier("pagination-page-size")
        .popover(isPresented: $showCustomPopover, arrowEdge: .top) {
            customPageSizePopover
        }
    }

    private var pageMenu: some View {
        let label = PageLabel(pagination: pagination)
        return Menu {
            Button(String(localized: "Go to Page…")) {
                jumpPage = pagination.currentPage
                showJumpPopover = true
            }
            .disabled(!pagination.hasRowCountTotal)

            Divider()

            pageSizeMenuItems
        } label: {
            Text(verbatim: label.text)
                .font(.caption)
                .monospacedDigit()
                .foregroundStyle(.secondary)
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .disabled(pagination.isLoading)
        .help(String(localized: "Rows per page and Go to Page"))
        .accessibilityValue(label.accessibilityValue)
        .accessibilityIdentifier("pagination-page-indicator")
        .menuAccessibilityLabel(String(localized: "Page"))
        .popover(isPresented: $showJumpPopover, arrowEdge: .top) {
            jumpPopover
        }
        .popover(isPresented: $showCustomPopover, arrowEdge: .top) {
            customPageSizePopover
        }
    }

    @ViewBuilder
    private var pageSizeMenuItems: some View {
        Picker(String(localized: "Rows per page"), selection: pageSizeBinding) {
            ForEach(Self.pageSizePresets(upTo: maximumPageSize), id: \.self) { size in
                Text(size.formatted()).tag(size)
            }
        }
        .pickerStyle(.inline)

        Divider()

        if showsPageNavigation {
            Button(String(localized: "All rows…")) { callbacks.onShowAll() }
                .disabled(!pagination.hasExactRowCount)
        }
        Button(String(localized: "Custom…")) {
            customPageSize = pagination.pageSize
            showCustomPopover = true
        }
    }

    private var pageSizeBinding: Binding<Int> {
        Binding(get: { pagination.pageSize }, set: { callbacks.onPageSizeChange($0) })
    }

    // No progress indicator here: it would push the buttons sideways on every page load.
    private func navButton(
        _ symbol: String,
        label: String,
        enabled: Bool,
        action: @escaping () -> Void,
        shortcut: ShortcutAction
    ) -> some View {
        Button(label, systemImage: symbol, action: action)
            .labelStyle(.iconOnly)
            .imageScale(.small)
            .frame(width: 20, height: 20)
            .buttonStyle(.borderless)
            .disabled(!enabled || pagination.isLoading)
            .help(keyboard.value.shortcutHint(label, for: shortcut))
    }

    private var jumpPopover: some View {
        NumberEntryPopover(
            caption: String(localized: "Go to page"),
            value: $jumpPage,
            minimum: 1,
            // An estimated total is not a ceiling for `PaginationState.goToPage`.
            maximum: pagination.hasExactRowCount ? pagination.totalPages : nil,
            fieldWidth: 80,
            isFocused: $isJumpFocused,
            fieldAccessibilityLabel: String(localized: "Page number"),
            buttonTitle: String(localized: "Go"),
            onSubmit: { page in
                callbacks.onGoToPage(page)
                showJumpPopover = false
            }
        )
    }

    private var customPageSizePopover: some View {
        NumberEntryPopover(
            caption: String(localized: "Rows per page"),
            value: $customPageSize,
            minimum: 1,
            maximum: customPageSizeLimit,
            fieldWidth: 90,
            isFocused: $isCustomFocused,
            fieldAccessibilityLabel: String(localized: "Rows per page"),
            buttonTitle: String(localized: "Apply"),
            onSubmit: { size in
                callbacks.onPageSizeChange(size)
                showCustomPopover = false
            }
        )
    }
}

#Preview {
    VStack(spacing: 20) {
        PaginationControlsView(
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000, currentPage: 3, currentOffset: 2_000),
            loadedRowCount: 1_000,
            tabId: nil,
            callbacks: PaginationCallbacks(
                onPrevious: {}, onNext: {}, onPageSizeChange: { _ in }, onShowAll: {}, onGoToPage: { _ in }
            )
        )

        PaginationControlsView(
            pagination: PaginationState(totalRowCount: nil, pageSize: 1_000, currentPage: 2, currentOffset: 1_000),
            loadedRowCount: 1_000,
            tabId: nil,
            callbacks: PaginationCallbacks(
                onPrevious: {}, onNext: {}, onPageSizeChange: { _ in }, onShowAll: {}, onGoToPage: { _ in }
            )
        )
    }
    .padding()
}
