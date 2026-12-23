import SwiftUI

struct GoToPageSheet: View {
    let range: PageNumberRange
    let onGo: (Int) -> Void

    @Environment(\.dismiss) private var dismiss
    @FocusState private var isPageFocused: Bool
    @ScaledMetric(relativeTo: .body) private var height: CGFloat = 220
    @State private var input = ""

    private var page: Int? { range.page(from: input) }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Page number", text: $input)
                        .keyboardType(.numberPad)
                        .focused($isPageFocused)
                        .onSubmit(go)
                } footer: {
                    if let pageCount = range.pageCount {
                        Text("Enter a page number (1–\(pageCount))")
                    } else {
                        Text("Enter a page number, 1 or higher")
                    }
                }
            }
            .navigationTitle("Go to Page")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    CancelButton { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Go", action: go)
                        .disabled(page == nil)
                }
            }
            .onAppear { isPageFocused = true }
        }
        .frame(idealHeight: height)
        // The detent sizes it on an iPhone, the fitted form on an iPad.
        .presentationDetents([.height(height)])
        .presentationSizing(.form.fitted(horizontal: false, vertical: true))
    }

    private func go() {
        guard let page else { return }
        onGo(page)
        dismiss()
    }
}
