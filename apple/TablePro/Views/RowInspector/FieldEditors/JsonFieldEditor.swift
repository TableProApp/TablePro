import Combine
import Foundation

// A `@StateObject` so the model is built once per field: a `@State` seed reindents the value on every parent body.
@MainActor
internal final class JsonFieldEditor: ObservableObject {
    @Published private(set) var model: JsonFieldEditingModel
    // Moves each time the text is replaced from outside, which gives the editor a new history.
    @Published private(set) var replacements = 0
    private var openedDocument: UUID?

    internal init(storedValue: String, documentID: UUID?) {
        model = JsonFieldEditingModel(storedValue: storedValue)
        openedDocument = documentID
    }

    // Typed text that does not parse, kept in the field and not staged, as the cell popover and the value window do.
    @Published private(set) var heldText: String?

    internal enum Entry: Equatable {
        case unchanged
        case stage(String)
        case held
    }

    internal func typed(_ text: String) -> String? {
        model.typed(text)
    }

    internal func enter(_ text: String) -> Entry {
        guard let value = model.typed(text) else { return .unchanged }
        guard Self.parses(value) else {
            heldText = value
            return .held
        }
        heldText = nil
        return .stage(value)
    }

    // Keep as Text: the person's choice to stage what does not parse.
    internal func keepHeldText() -> String? {
        defer { heldText = nil }
        return heldText
    }

    // A blank value clears the field, which is not broken JSON.
    internal static func parses(_ text: String) -> Bool {
        text.allSatisfy(\.isWhitespace) || text.isValidJson
    }

    internal func sync(documentID: UUID?, value: String) {
        if documentID != openedDocument {
            openedDocument = documentID
            model = JsonFieldEditingModel(storedValue: value)
            heldText = nil
            replacements &+= 1
        } else if model.received(value) {
            heldText = nil
            replacements &+= 1
        }
    }
}
