//
//  DateTimePickerContentView.swift
//  TablePro
//

import AppKit
import SwiftUI

// The date, timestamp and time popover: the system picker in the value's own zone, which the heading names.
struct DateTimePickerContentView: View {
    let heading: PopoverEditorHeading
    let components: TemporalComponents
    let timeZone: TimeZone
    let onCommit: (Date) -> Void
    let onDismiss: () -> Void
    let onDraftChange: ((Date) -> Void)?

    @State private var date: Date

    init(
        initialDate: Date,
        heading: PopoverEditorHeading,
        components: TemporalComponents,
        timeZone: TimeZone,
        onCommit: @escaping (Date) -> Void,
        onDismiss: @escaping () -> Void,
        onDraftChange: ((Date) -> Void)? = nil
    ) {
        self.heading = heading
        self.components = components
        self.timeZone = timeZone
        self.onCommit = onCommit
        self.onDismiss = onDismiss
        self.onDraftChange = onDraftChange
        self._date = State(initialValue: initialDate)
    }

    var body: some View {
        PopoverEditorShell(
            heading,
            actions: PopoverEditorActions(
                onCancel: onDismiss,
                onDone: {
                    onCommit(date)
                    onDismiss()
                }
            )
        ) {
            SystemDatePicker(date: $date, components: components, timeZone: timeZone, takesFocus: true)
                .fixedSize()
                .accessibilityIdentifier("date-editor-picker")
        }
        .fixedSize()
        .onChange(of: date) { picked in onDraftChange?(picked) }
    }
}

// AppKit's text-and-stepper picker, the one system date control that takes seconds and draws in the current style.
// No calendar overlay: on macOS 27 `presentsCalendarOverlay` still draws the pre-26 calendar, as the graphical style
// does (measured in a real window, 2026-12-10).
struct SystemDatePicker: NSViewRepresentable {
    @Binding var date: Date
    let components: TemporalComponents
    let timeZone: TimeZone
    var takesFocus = false
    var isEnabled = true

    static func elements(for components: TemporalComponents) -> NSDatePicker.ElementFlags {
        switch components {
        case .dateOnly: return .yearMonthDay
        case .timeOnly: return .hourMinuteSecond
        case .dateAndTime: return [.yearMonthDay, .hourMinuteSecond]
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(date: $date)
    }

    func makeNSView(context: Context) -> NSDatePicker {
        let picker = FocusingDatePicker()
        picker.takesFocusOnAppear = takesFocus
        picker.datePickerStyle = .textFieldAndStepper
        picker.datePickerMode = .single
        picker.presentsCalendarOverlay = false
        picker.target = context.coordinator
        picker.action = #selector(Coordinator.pickerChanged(_:))
        configure(picker)
        return picker
    }

    func updateNSView(_ picker: NSDatePicker, context: Context) {
        context.coordinator.date = $date
        configure(picker)
    }

    private func configure(_ picker: NSDatePicker) {
        let elements = Self.elements(for: components)
        if picker.datePickerElements != elements {
            picker.datePickerElements = elements
        }
        if picker.timeZone != timeZone {
            var calendar = Calendar(identifier: .gregorian)
            calendar.timeZone = timeZone
            picker.calendar = calendar
            picker.timeZone = timeZone
        }
        if picker.dateValue != date {
            picker.dateValue = date
        }
        picker.isEnabled = isEnabled
    }

    @MainActor
    final class Coordinator: NSObject {
        var date: Binding<Date>

        init(date: Binding<Date>) {
            self.date = date
        }

        @objc func pickerChanged(_ sender: NSDatePicker) {
            guard sender.dateValue != date.wrappedValue else { return }
            date.wrappedValue = sender.dateValue
        }
    }
}

// A popover opens on the picker, so the keys edit the value at once, as the field the cell was would.
private final class FocusingDatePicker: NSDatePicker {
    var takesFocusOnAppear = false

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard takesFocusOnAppear, let window else { return }
        takesFocusOnAppear = false
        DispatchQueue.main.async { [weak self, weak window] in
            guard let self, let window, self.window === window else { return }
            window.makeFirstResponder(self)
        }
    }
}
