import SwiftUI
import TableProModels

// The first step of a new connection: each row pushes the form for its engine.
struct ConnectionEngineStep: View {
    @State private var query = ""

    private var engines: [DatabaseType] {
        let all = DatabaseType.mobileSupportedTypes
        guard !query.isEmpty else { return all }
        return all.filter { $0.mobileDisplayName.localizedStandardContains(query) }
    }

    var body: some View {
        List(engines, id: \.rawValue) { engine in
            NavigationLink(value: engine) {
                Label {
                    Text(verbatim: engine.mobileDisplayName)
                } icon: {
                    DatabaseIconView(type: engine, size: 20)
                }
            }
        }
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search Databases")
        .overlay {
            if engines.isEmpty {
                ContentUnavailableView.search(text: query)
            }
        }
    }
}
