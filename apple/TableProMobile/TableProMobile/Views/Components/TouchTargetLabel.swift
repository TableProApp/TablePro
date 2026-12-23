import SwiftUI

extension View {
    // Goes on the label of a bordered control at regular size, which pads it past 44 by 44 pt. A frame around the
    // control would only add empty space that takes no taps.
    func touchTargetLabel() -> some View {
        frame(minWidth: 32, minHeight: 32)
    }
}
