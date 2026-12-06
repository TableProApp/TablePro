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
