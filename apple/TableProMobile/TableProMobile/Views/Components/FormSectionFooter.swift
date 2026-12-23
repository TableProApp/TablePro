import SwiftUI

// What failed stands under the section it is about, above the section's own note.
struct FormSectionFooter: View {
    let failure: String?
    var note: Text?

    var body: some View {
        if failure != nil || note != nil {
            VStack(alignment: .leading, spacing: 4) {
                if let failure {
                    Text(verbatim: failure)
                        .foregroundStyle(.red)
                }
                if let note {
                    note
                }
            }
        }
    }
}
