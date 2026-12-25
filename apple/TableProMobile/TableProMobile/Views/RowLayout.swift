import SwiftUI

nonisolated enum RowLayout: String, CaseIterable, Identifiable, Sendable {
    case cards
    case grid

    var id: String { rawValue }

    static func resolved(preferred: RowLayout?, widthClass: UserInterfaceSizeClass?) -> RowLayout {
        if let preferred { return preferred }
        return widthClass == .regular ? .grid : .cards
    }

    var title: String {
        switch self {
        case .cards: return String(localized: "Cards")
        case .grid: return String(localized: "Grid")
        }
    }

    var systemImage: String {
        switch self {
        case .cards: return "rectangle.grid.1x2"
        case .grid: return "tablecells"
        }
    }
}

struct RowLayoutPicker: View {
    let widthClass: UserInterfaceSizeClass?
    @AppStorage(AppPreferences.rowLayoutKey) private var preferredLayout: RowLayout?

    var body: some View {
        let current = RowLayout.resolved(preferred: preferredLayout, widthClass: widthClass)
        Picker(selection: Binding(get: { current }, set: { preferredLayout = $0 })) {
            ForEach(RowLayout.allCases) { layout in
                Label(layout.title, systemImage: layout.systemImage).tag(layout)
            }
        } label: {
            Label("Layout", systemImage: current.systemImage)
        }
        .pickerStyle(.inline)
    }
}
