import SwiftUI

// What the grid's screen does for a row shown beside it.
struct RowBesideGrid {
    let close: () -> Void
    // Nil for a query's result, whose row names no referenced table.
    let previewReference: ((ForeignKeyReference) -> Void)?
    let editJSON: (IndexedRow<String>) -> Void
}

// Shows the open row in a trailing column where there is room for both. A screen that loses the room, to a narrower
// window, a rotation, the lists beside it or larger text, pushes the same row, edit included, and brings it back beside
// the grid once there is room again.
//
// A plain column, not `.inspector`: on iOS 27.1 an inspector takes over the title and toolbar of the grid beside it,
// and comes back empty when a window narrows and widens again.
struct RowInspector: ViewModifier {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @State private var width: CGFloat = 0
    // A resize can take the push back before it happened, and that is not the person going back.
    @State private var isPushedRowShown = false
    let model: RowInspectorModel
    let coordinator: ConnectionCoordinator
    var pushesWhenNarrow = true
    var previewReference: ((ForeignKeyReference) -> Void)?
    let discardAndOpen: () -> Void

    private var hasRoom: Bool {
        RowInspectorModel.hasRoom(width: width, widthClass: horizontalSizeClass, textSize: dynamicTypeSize)
    }

    private var isBeside: Bool { model.isOpen && hasRoom && !model.staysPushed }

    // The setter closes the row only where it has a screen of its own: a resize takes the row out of one place to put it
    // in the other, and that is not a close.
    private var isPushed: Binding<Bool> {
        Binding(
            get: { model.isOpen && pushesWhenNarrow && (!hasRoom || model.staysPushed) },
            set: { if !$0, !hasRoom, isPushedRowShown { model.close() } }
        )
    }

    func body(content: Content) -> some View {
        @Bindable var model = model
        return HStack(spacing: 0) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            if isBeside, let detail = model.detail {
                // Not under the bar, whose centered title can reach over both columns.
                Divider()
                    .ignoresSafeArea(edges: .bottom)
                RowDetailView(
                    viewModel: detail,
                    coordinator: coordinator,
                    hold: model.hold,
                    beside: RowBesideGrid(
                        close: { model.close() },
                        previewReference: previewReference,
                        editJSON: { model.jsonEditorOverGrid = $0 }
                    )
                )
                .frame(
                    minWidth: RowInspectorModel.rowWidth.lowerBound, maxWidth: RowInspectorModel.rowWidth.upperBound
                )
                .discardChangesDialog(
                    isPresented: $model.isAskingToDiscard, titleVisibility: .visible, discard: discardAndOpen
                )
                .onDisappear { model.forgetClosedRow() }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .onChange(of: hasRoom, initial: true) { _, hasRoom in model.noteRoom(hasRoom) }
        .onAppear { model.noteRows(onScreen: true) }
        .onDisappear { model.noteRows(onScreen: false) }
        .navigationDestination(isPresented: isPushed) {
            if let detail = model.detail {
                RowDetailView(
                    viewModel: detail, coordinator: coordinator, hold: model.hold,
                    sharedJSONEditor: $model.jsonEditorOverRow
                )
                // The rows under it are not laid out again until they come back.
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                .onAppear { isPushedRowShown = true }
                .onDisappear {
                    isPushedRowShown = false
                    model.forgetClosedRow()
                }
            }
        }
        .sheet(item: $model.jsonEditorOverGrid) { field in
            if let detail = model.detail {
                JSONValueEditorSheet(field: field, of: detail)
                    .environment(coordinator)
            }
        }
    }
}

// A row in the grid or the cards, opened beside them or on a screen of its own.
struct RowOpener<Destination: View, Label: View>: View {
    let isOpen: Bool
    // Nil where there is no room for both.
    let openBeside: (() -> Void)?
    @ViewBuilder let destination: () -> Destination
    @ViewBuilder let label: () -> Label

    var body: some View {
        if let openBeside {
            Button(action: openBeside) {
                label()
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(isOpen ? .isSelected : [])
        } else {
            NavigationLink(destination: destination, label: label)
        }
    }
}

// Owns the row it shows: a link makes its destination again each time the grid draws the row.
struct PushedRowDetail: View {
    @State private var viewModel: RowDetailViewModel
    // Passed in, not read from the environment: on iPhone the collapsed split view pushes this screen without the
    // objects set on the detail column's stack (scripts/probes/check-collapsed-split-environment.sh).
    private let coordinator: ConnectionCoordinator

    init(viewModel: RowDetailViewModel, coordinator: ConnectionCoordinator) {
        _viewModel = State(wrappedValue: viewModel)
        self.coordinator = coordinator
    }

    var body: some View {
        RowDetailView(viewModel: viewModel, coordinator: coordinator)
    }
}
