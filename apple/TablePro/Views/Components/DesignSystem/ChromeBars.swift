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
