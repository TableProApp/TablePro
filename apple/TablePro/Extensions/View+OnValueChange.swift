//
//  View+OnValueChange.swift
//  TablePro
//

import SwiftUI

internal extension View {
    /// The two-value `onChange(of:_:)` is macOS 14. This keeps the previous value in local
    /// state so the single-value form can still report what it was.
    ///
    /// Use it too when the action reads a value the view was given: the single-value form runs the
    /// closure from before the change.
    func onValueChange<Value: Equatable>(
        of value: Value,
        _ action: @escaping (Value, Value) -> Void
    ) -> some View {
        modifier(PairedValueChangeModifier(value: value, action: action))
    }

    /// The same, for a value that belongs to an object this view does not observe.
    ///
    /// A body that reads `parent.child.value` never hears the child change: `@Published` on the
    /// child publishes on the child alone, and observing the parent covers only the parent's own
    /// properties. The modifier observes the object instead of the view, so the object's other
    /// changes redraw nothing but the modifier.
    func onValueChange<Object: ObservableObject, Value: Equatable>(
        of keyPath: KeyPath<Object, Value>,
        in object: Object,
        _ action: @escaping (Value, Value) -> Void
    ) -> some View {
        modifier(ObservedValueChangeModifier(object: object, keyPath: keyPath, action: action))
    }
}

private struct ObservedValueChangeModifier<Object: ObservableObject, Value: Equatable>: ViewModifier {
    @ObservedObject var object: Object
    let keyPath: KeyPath<Object, Value>
    let action: (Value, Value) -> Void

    func body(content: Content) -> some View {
        content.onValueChange(of: object[keyPath: keyPath], action)
    }
}

private struct PairedValueChangeModifier<Value: Equatable>: ViewModifier {
    let value: Value
    let action: (Value, Value) -> Void

    /// Seeded on the first appearance only. A pane re-attached after a workspace switch runs
    /// `onAppear` before the change it missed while detached, so a reseed would swallow that change.
    @State private var previous: Value?
    @State private var latest = LatestAction<Value>()

    func body(content: Content) -> some View {
        latest.run = action
        return content
            .onAppear {
                if previous == nil { previous = value }
            }
            .onChange(of: value) { current in
                let old = previous ?? current
                previous = current
                guard old != current else { return }
                latest.run(old, current)
            }
    }
}

/// The one-parameter `onChange` runs the closure from before the change, so an action reading a value its view was given
/// sees the old one. The change is delivered after the body has run again, by when this holds the new closure.
private final class LatestAction<Value> {
    var run: (Value, Value) -> Void = { _, _ in }
}
