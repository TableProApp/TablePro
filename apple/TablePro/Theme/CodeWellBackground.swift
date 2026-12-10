//
//  CodeWellBackground.swift
//  TablePro
//

import SwiftUI
import TableProTheme

// The shape a well of content takes inside the transcript: concentric with what holds it from macOS 26, a continuous
// rounded rectangle before, the closest system shape there.
enum ContentWell {
    static var shape: AnyShape {
        if #available(macOS 26.0, *) {
            AnyShape(ConcentricRectangle(corners: .concentric(minimum: .fixed(6)), isUniform: true))
        } else {
            AnyShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        }
    }
}

extension View {
    // Code in a reply is content: the editor's color in the well's shape, with no card or stroke.
    func codeWellBackground() -> some View {
        themeBackground(.editorBackground, native: Color(nsColor: .textBackgroundColor), in: ContentWell.shape)
    }
}
