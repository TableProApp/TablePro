import SwiftUI

extension View {
    // The search field of the navigator on screen, which the menu bar's Find focuses.
    func navigatorSearch(text: Binding<String>, prompt: Text, isCovered: Bool = false) -> some View {
        modifier(NavigatorSearch(text: text, prompt: prompt, isCovered: isCovered))
    }
}

private struct NavigatorSearch: ViewModifier {
    @Environment(SceneMenuState.self) private var menuState: SceneMenuState?
    @Environment(ScenePresenter.self) private var presenter
    @Binding var text: String
    let prompt: Text
    // A sheet of the navigator's own is up: Find must not reach the field under it.
    let isCovered: Bool

    @FocusState private var isFocused: Bool
    @State private var isOnScreen = false
    @State private var menuOwner = UUID()

    func body(content: Content) -> some View {
        content
            .searchable(text: $text, prompt: prompt)
            .searchFocused($isFocused)
            .onChange(of: isFocused) { _, focused in
                if focused { presenter.noteUse(of: .content) }
            }
            .onAppear {
                isOnScreen = true
                publish()
            }
            .onDisappear {
                isOnScreen = false
                menuState?.withdrawNavigatorSearch(menuOwner)
            }
            .onChange(of: isCovered) { publish() }
    }

    private func publish() {
        guard isOnScreen else { return }
        menuState?.publishNavigatorSearch(
            NavigatorSearchActions(isCovered: isCovered, focus: { isFocused = true }),
            from: menuOwner
        )
    }
}
