import SwiftUI

private struct SampleDatabaseFailureAlert: ViewModifier {
    @Binding var failure: SampleDatabaseFailure?

    func body(content: Content) -> some View {
        content.alert(
            failure?.title ?? "",
            isPresented: Binding(get: { failure != nil }, set: { if !$0 { failure = nil } }),
            presenting: failure
        ) { _ in
            Button(String(localized: "OK")) { failure = nil }
        } message: { failure in
            Text(failure.message)
        }
    }
}

extension View {
    func sampleDatabaseFailureAlert(_ failure: Binding<SampleDatabaseFailure?>) -> some View {
        modifier(SampleDatabaseFailureAlert(failure: failure))
    }
}
