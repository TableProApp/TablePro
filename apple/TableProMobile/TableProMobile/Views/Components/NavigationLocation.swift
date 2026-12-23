import SwiftUI

extension View {
    // A line under the navigation title. Before iOS 26 a bar has no subtitle, and a view in its title's place would take
    // the title menu with it, so the line heads the content instead.
    func navigationLocation(_ location: String?, status: String? = nil) -> some View {
        modifier(NavigationLocation(location: location, status: status))
    }
}

private struct NavigationLocation: ViewModifier {
    let location: String?
    // Takes the location's place while something is in progress or wrong. Older bars show it in a status item.
    let status: String?

    func body(content: Content) -> some View {
        if #available(iOS 26.0, *) {
            content.navigationSubtitle(Text(verbatim: status ?? location ?? ""))
        } else {
            content.safeAreaInset(edge: .top, spacing: 0) {
                if let location {
                    Text(verbatim: location)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: .infinity)
                        .padding(.horizontal, 16)
                        .padding(.bottom, 6)
                        .background(.bar)
                }
            }
        }
    }
}
