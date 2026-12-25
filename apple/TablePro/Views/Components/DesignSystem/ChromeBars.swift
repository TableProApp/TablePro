//
//  ChromeBars.swift
//  TablePro
//

import SwiftUI

extension View {
    // macOS 26 puts glass controls straight on the window; earlier versions mark the bar with its material.
    @ViewBuilder
    func floatingBarBackground() -> some View {
        if #available(macOS 26.0, *) {
            self
        } else {
            background(.bar)
        }
    }

    // For a row of controls over content. Glass draws its own edge and follows Reduce Transparency and Increase
    // Contrast by itself, so the hairline and the solid fallback belong to the material only.
    @ViewBuilder
    func floatingControlsSurface() -> some View {
        if #available(macOS 26.0, *) {
            glassEffect(.regular, in: Capsule())
        } else {
            themeMaterial(.toolbar, .thinMaterial, in: Capsule())
                .overlay(Capsule().strokeBorder(.quaternary, lineWidth: 0.5))
        }
    }

    // Before macOS 26 nothing fades content under a transparent title bar, so a scroll view stops below it.
    @ViewBuilder
    func titlebarScrollClip() -> some View {
        if #available(macOS 26.0, *) {
            self
        } else {
            clipped()
        }
    }
}
