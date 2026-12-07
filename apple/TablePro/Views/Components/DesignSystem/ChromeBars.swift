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

    // Hard, since on macOS 27 the automatic edge style draws nothing under a custom bar and the soft one lets text
    // read through a translucent control.
    @ViewBuilder
    func floatingBar<Bar: View>(edge: VerticalEdge, @ViewBuilder _ bar: () -> Bar) -> some View {
        if #available(macOS 26.0, *) {
            scrollEdgeEffectStyle(.hard, for: edge == .top ? .top : .bottom)
                .safeAreaBar(edge: edge) { bar() }
        } else {
            safeAreaInset(edge: edge, spacing: 0) {
                bar()
                    .frame(maxWidth: .infinity)
                    .background(.bar)
            }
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
