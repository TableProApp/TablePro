import AppKit
import Combine
import SwiftUI

// The row a link or a search pick asked to land on; the page that holds it scrolls to it and marks it once.
@MainActor
final class SettingsRowReveal: ObservableObject {
    struct Request: Equatable, Sendable {
        let id: UUID
        let row: SettingsRowID
    }

    @Published private(set) var pending: Request?

    func request(_ row: SettingsRowID) {
        pending = Request(id: UUID(), row: row)
    }

    func clear() {
        if pending != nil { pending = nil }
    }

    func consume(_ request: Request) {
        if pending == request { pending = nil }
    }
}

private struct SettingsPageLocationKey: EnvironmentKey {
    static let defaultValue: SettingsLocation? = nil
}

private struct SettingsRevealedRowKey: EnvironmentKey {
    static let defaultValue: SettingsRowID? = nil
}

extension EnvironmentValues {
    // Set by the pane's stack for its root and each page, so a page knows which reveal requests are its own.
    var settingsPageLocation: SettingsLocation? {
        get { self[SettingsPageLocationKey.self] }
        set { self[SettingsPageLocationKey.self] = newValue }
    }

    fileprivate var settingsRevealedRow: SettingsRowID? {
        get { self[SettingsRevealedRowKey.self] }
        set { self[SettingsRevealedRowKey.self] = newValue }
    }
}

// Every pane and page that is a list of settings: a grouped Form that scrolls to a revealed row and marks it.
struct SettingsFormPage<Content: View>: View {
    private let identifier: String
    private let content: Content

    @Environment(\.settingsPageLocation) private var location
    @EnvironmentObject private var reveal: SettingsRowReveal
    @State private var marked: SettingsRowID?

    init(identifier: String, @ViewBuilder content: () -> Content) {
        self.identifier = identifier
        self.content = content()
    }

    var body: some View {
        ScrollViewReader { proxy in
            Form {
                content
            }
            .formStyle(.grouped)
            .environment(\.settingsRevealedRow, marked)
            .task(id: reveal.pending) {
                await land(reveal.pending, with: proxy)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }

    // Consumed only once the mark is done: consuming changes the task's id, which would cancel the landing midway.
    private func land(_ request: SettingsRowReveal.Request?, with proxy: ScrollViewProxy) async {
        guard let request, let location, SettingsRow.row(for: request.row)?.location == location else { return }
        defer { reveal.consume(request) }
        // The Form lays its rows out after its first pass, so the scroll waits one turn of the main queue.
        await Task.yield()
        withMotion(.default) { proxy.scrollTo(request.row, anchor: .center) }
        marked = request.row
        try? await Task.sleep(for: .seconds(1.5))
        guard marked == request.row else { return }
        withMotion(.easeOut(duration: 0.6)) { marked = nil }
    }
}

extension View {
    // Makes the view a row search can land on: its id for the scroll, and the found-item mark while it is revealed.
    func settingsRow(_ row: SettingsRow) -> some View {
        modifier(SettingsRowAnchor(row: row.id))
    }
}

private struct SettingsRowAnchor: ViewModifier {
    let row: SettingsRowID
    @Environment(\.settingsRevealedRow) private var revealed

    // A grouped Form on macOS draws no listRowBackground (measured), so the mark sits behind the row's content.
    func body(content: Content) -> some View {
        content
            .id(row)
            .background {
                if revealed == row {
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(Color(nsColor: .findHighlightColor).opacity(0.35))
                        .padding(-6)
                        .accessibilityHidden(true)
                }
            }
    }
}

// The label and the one-line detail a row shows, from the row's definition, so search finds exactly what is on screen.
struct SettingsRowLabel: View {
    private let row: SettingsRow

    init(_ row: SettingsRow) {
        self.row = row
    }

    var body: some View {
        Text(verbatim: row.title)
        if let detail = row.detail {
            Text(verbatim: detail)
        }
    }
}
