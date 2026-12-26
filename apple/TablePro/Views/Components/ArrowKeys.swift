import SwiftUI

// Arrow keys that move between the buttons of one choice. macOS 13 has no key press handler, so there Tab is the only
// way between them.
internal struct ArrowKeys: ViewModifier {
    enum Direction {
        case up
        case down
        case left
        case right
    }

    let move: @MainActor (Direction) -> Bool

    func body(content: Content) -> some View {
        if #available(macOS 14.0, *) {
            content.onKeyPress(keys: [.upArrow, .downArrow, .leftArrow, .rightArrow]) { press in
                let direction: Direction? = switch press.key {
                case .upArrow: .up
                case .downArrow: .down
                case .leftArrow: .left
                case .rightArrow: .right
                default: nil
                }
                guard let direction, move(direction) else { return .ignored }
                return .handled
            }
        } else {
            content
        }
    }
}
