import AppKit

@MainActor
enum EnumMenuPicker {
    static func presentEnum(
        relativeTo rect: NSRect,
        in view: NSView,
        allowedValues: [String],
        currentValue: String?,
        isNullable: Bool,
        defaultValue: String?,
        onCommit: @escaping (String?) -> Void
    ) {
        let menu = makeEnumMenu(
            allowedValues: allowedValues,
            currentValue: currentValue,
            isNullable: isNullable,
            defaultValue: defaultValue,
            onCommit: onCommit
        )
        let anchor = NSPoint(x: rect.minX, y: rect.maxY)
        menu.popUp(positioning: nil, at: anchor, in: view)
    }

    // The values in their declared order, a value outside the declaration, then NULL last with a checkmark when it is
    // the value, as the boolean menu and the inspector's pickers order it.
    static func makeEnumMenu(
        allowedValues: [String],
        currentValue: String?,
        isNullable: Bool,
        defaultValue: String?,
        onCommit: @escaping (String?) -> Void
    ) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false

        for value in allowedValues {
            let item = NSMenuItem(title: value, action: nil, keyEquivalent: "")
            item.target = ItemTarget.shared
            item.action = #selector(ItemTarget.invoke(_:))
            item.representedObject = ItemPayload(value: value, onCommit: onCommit)
            if currentValue == value { item.state = .on }
            menu.addItem(item)
        }

        if let current = currentValue,
           !current.isEmpty,
           !allowedValues.contains(current) {
            menu.addItem(.separator())
            let driftItem = NSMenuItem(title: current, action: nil, keyEquivalent: "")
            driftItem.target = ItemTarget.shared
            driftItem.action = #selector(ItemTarget.invoke(_:))
            driftItem.representedObject = ItemPayload(value: current, onCommit: onCommit)
            driftItem.setInformativeImage(NSImage(systemSymbolName: "exclamationmark.triangle.fill",
                                                  accessibilityDescription: nil))
            driftItem.toolTip = String(localized: "Value is not in the declared enum.")
            driftItem.state = .on
            menu.addItem(driftItem)
        }

        if currentValue == nil || (currentValue?.isEmpty ?? true),
           let defaultValue,
           allowedValues.contains(defaultValue) {
            menu.items.first(where: { $0.title == defaultValue })?.image = NSImage(
                systemSymbolName: "arrow.uturn.left.circle", accessibilityDescription: nil
            )
        }

        if isNullable {
            menu.addItem(.separator())
            let nullItem = NSMenuItem(title: String(localized: "NULL"), action: nil, keyEquivalent: "")
            nullItem.target = ItemTarget.shared
            nullItem.action = #selector(ItemTarget.invoke(_:))
            nullItem.representedObject = ItemPayload(value: nil, onCommit: onCommit)
            if currentValue == nil { nullItem.state = .on }
            menu.addItem(nullItem)
        }
        return menu
    }
}

private struct ItemPayload {
    let value: String?
    let onCommit: (String?) -> Void
}

@MainActor
private final class ItemTarget: NSObject {
    static let shared = ItemTarget()

    @objc func invoke(_ sender: NSMenuItem) {
        guard let payload = sender.representedObject as? ItemPayload else { return }
        payload.onCommit(payload.value)
    }
}
