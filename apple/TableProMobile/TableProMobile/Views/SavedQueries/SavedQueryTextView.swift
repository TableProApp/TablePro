import SwiftUI
import TableProModels

// A saved query's whole text, read without adding it to the editor.
struct SavedQueryTextView: View {
    @Environment(\.dismiss) private var dismiss

    let query: SavedQuery

    var body: some View {
        JSONTextView(readOnlyText: query.query)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .navigationTitle(query.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    CloseButton { dismiss() }
                }
            }
    }
}
