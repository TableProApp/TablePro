import Foundation
import SwiftUI

@MainActor
final class SceneEditorHold {
    private weak var presenter: ScenePresenter?
    private let token = UUID()

    func update(isHolding: Bool, in presenter: ScenePresenter) {
        self.presenter = presenter
        presenter.setEditorHold(token, isHolding: isHolding)
    }

    deinit {
        guard let presenter else { return }
        let token = token
        Task { @MainActor in
            presenter.setEditorHold(token, isHolding: false)
        }
    }
}

extension View {
    // A screen that hands its unsaved changes to another one passes the hold on with them.
    func holdsScene(withUnsavedChanges isHolding: Bool, using hold: SceneEditorHold? = nil) -> some View {
        modifier(SceneEditorHoldModifier(isHolding: isHolding, sharedHold: hold))
    }
}

private struct SceneEditorHoldModifier: ViewModifier {
    let isHolding: Bool
    let sharedHold: SceneEditorHold?

    @Environment(ScenePresenter.self) private var presenter: ScenePresenter?
    @State private var ownHold = SceneEditorHold()

    func body(content: Content) -> some View {
        content.onChange(of: isHolding, initial: true) { _, holding in
            guard let presenter else { return }
            (sharedHold ?? ownHold).update(isHolding: holding, in: presenter)
        }
    }
}
