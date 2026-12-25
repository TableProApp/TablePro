//
//  ActionButtonStyles.swift
//  TablePro
//

import SwiftUI

extension View {
    @ViewBuilder
    func primaryActionStyle() -> some View {
        if #available(macOS 26.0, *) {
            buttonStyle(.glassProminent)
        } else {
            buttonStyle(.borderedProminent)
        }
    }

    @ViewBuilder
    func secondaryActionStyle() -> some View {
        if #available(macOS 26.0, *) {
            buttonStyle(.glass)
        } else {
            buttonStyle(.bordered)
        }
    }

    @ViewBuilder
    func heroControlSize() -> some View {
        if #available(macOS 26.0, *) {
            controlSize(.extraLarge)
        } else {
            controlSize(.large)
        }
    }

    // Before macOS 26 the bezel already follows a label set to `.frame(maxWidth: .infinity)`, which callers keep, and
    // a menu pop-up already fills the width its row reserves.
    @ViewBuilder
    func flexibleButtonSizing() -> some View {
        if #available(macOS 26.0, *) {
            buttonSizing(.flexible)
        } else {
            self
        }
    }

    // A button floating over content has to read over anything under it, so before glass it keeps
    // a bordered button's opaque fill. The circle border shape arrived in macOS 14.
    @ViewBuilder
    func floatingControlStyle() -> some View {
        if #available(macOS 26.0, *) {
            buttonStyle(.glass).buttonBorderShape(.circle)
        } else if #available(macOS 14.0, *) {
            buttonStyle(.bordered).buttonBorderShape(.circle)
        } else {
            buttonStyle(.bordered)
        }
    }
}
