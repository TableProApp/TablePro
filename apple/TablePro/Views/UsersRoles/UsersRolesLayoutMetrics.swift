import CoreGraphics

internal enum UsersRolesLayoutMetrics {
    static let principalListMinimumWidth: CGFloat = 160
    static let principalListMaximumWidth: CGFloat = 520

    static let privilegeScopeMinimumWidth: CGFloat = 180
    static let privilegeScopeMaximumWidth: CGFloat = 640
    static let privilegeChecklistMinimumWidth: CGFloat = 260

    private static let dividerThickness: CGFloat = 1

    // Sums of the panes, not a guess: a 560 pt detail beside a 200 pt list ran 141 pt past a 900 pt window.
    static var principalDetailMinimumWidth: CGFloat {
        privilegeScopeMinimumWidth + dividerThickness + privilegeChecklistMinimumWidth
    }

    static var tabMinimumWidth: CGFloat {
        principalListMinimumWidth + dividerThickness + principalDetailMinimumWidth
    }
}
