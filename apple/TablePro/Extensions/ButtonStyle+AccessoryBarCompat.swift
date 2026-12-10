//
//  ButtonStyle+AccessoryBarCompat.swift
//  TablePro
//

import SwiftUI

internal extension View {
    // `.accessoryBar` is macOS 14; `.borderless` keeps the shape: no resting chrome, the whole control as its hit area.
    @ViewBuilder
    func accessoryBarStyle() -> some View {
        if #available(macOS 14.0, *) {
            buttonStyle(.accessoryBar)
        } else {
            buttonStyle(.borderless)
        }
    }
}
