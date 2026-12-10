import AppKit
import Foundation
@testable import TablePro
import Testing

@MainActor
struct SplitPaneHoldingPriorityTests {
    private static let dragThatCannotResizeWindow: Float = 490

    @Test("A held pane still yields to a divider drag")
    func heldPaneYieldsToDivider() {
        #expect(NSLayoutConstraint.Priority.splitPaneHolding.rawValue < Self.dragThatCannotResizeWindow)
    }

    @Test("A held pane still outranks its sibling when the container resizes")
    func heldPaneOutranksSibling() {
        #expect(
            NSLayoutConstraint.Priority.splitPaneHolding.rawValue
                > NSLayoutConstraint.Priority.defaultLow.rawValue
        )
    }

    @Test("Privilege editor keeps room to drag at the tab's minimum width")
    func privilegeEditorKeepsDragRoom() {
        let required = UsersRolesLayoutMetrics.privilegeScopeMinimumWidth
            + UsersRolesLayoutMetrics.privilegeChecklistMinimumWidth
        #expect(UsersRolesLayoutMetrics.tabMinimumWidth - required >= 50)
    }
}

@MainActor
struct MainSplitViewControllerDetailWidthTests {
    @Test("Nil tab type falls back to the default detail minimum")
    func nilTabTypeUsesDefault() {
        let resolved = MainSplitViewController.resolveDetailMinimumThickness(for: nil)
        #expect(resolved == MainSplitViewController.defaultDetailMinThickness)
    }

    @Test("Users & Roles declares the width its panes actually need, which a 900 pt window holds")
    func usersRolesDeclaresItsOwnMinimum() {
        let resolved = MainSplitViewController.resolveDetailMinimumThickness(for: .usersRoles)
        #expect(resolved == UsersRolesLayoutMetrics.tabMinimumWidth)
        #expect(
            resolved == UsersRolesLayoutMetrics.principalListMinimumWidth + 1
                + UsersRolesLayoutMetrics.privilegeScopeMinimumWidth + 1
                + UsersRolesLayoutMetrics.privilegeChecklistMinimumWidth
        )
        let window = MainSplitViewController.resolveWindowMinWidth(
            detailMinimum: resolved,
            sidebarVisible: true,
            inspectorVisible: false,
            sidebarMinimum: MainSplitViewController.resolveSidebarMinimumThickness(railAllowance: 0),
            dividerThickness: 1
        )
        #expect(window <= 900)
    }

    @Test("Table Health declares the width its pane bar needs, which holds the findings once the checks list collapses")
    func tableHealthDeclaresItsOwnMinimum() {
        let resolved = MainSplitViewController.resolveDetailMinimumThickness(for: .tableHealth)
        #expect(resolved == TableHealthLayoutMetrics.tabMinimumWidth)
        #expect(resolved >= TableHealthLayoutMetrics.findingsMinimumWidth)
        #expect(TableHealthLayoutMetrics.checksListMinimumWidth < TableHealthLayoutMetrics.checksListMaximumWidth)
    }

    // Measured: a 480pt window leaves a tab about 357pt under its toolbar, tab strip and pane bar.
    @Test("Table Health's findings and preview minimums fit the smallest window, divider included")
    func tableHealthFitsTheSmallestWindow() {
        let required = TableHealthLayoutMetrics.findingsMinimumHeight + 1 + TableHealthLayoutMetrics.previewMinimumHeight
        #expect(required <= 357)
        #expect(MainSplitViewController.baseWindowMinHeight == 480)
    }

    @Test(
        "Every other tab type keeps the default detail minimum",
        arguments: [TabType.query, .table, .createTable, .erDiagram, .serverDashboard]
    )
    func otherTabTypesUseDefault(tabType: TabType) {
        let resolved = MainSplitViewController.resolveDetailMinimumThickness(for: tabType)
        #expect(resolved == MainSplitViewController.defaultDetailMinThickness)
        #expect(resolved == 400)
    }

    @Test("Users & Roles fits its privilege editor once the principal list collapses")
    func usersRolesMinimumFitsCollapsedLayout() {
        let privilegeEditorWidth = UsersRolesLayoutMetrics.privilegeScopeMinimumWidth
            + UsersRolesLayoutMetrics.privilegeChecklistMinimumWidth
        #expect(UsersRolesLayoutMetrics.tabMinimumWidth >= privilegeEditorWidth)
    }

    @Test("Both panels hidden collapses to the base window minimum")
    func collapsedPanelsUseBaseWindowMinimum() {
        let width = MainSplitViewController.resolveWindowMinWidth(
            detailMinimum: MainSplitViewController.defaultDetailMinThickness,
            sidebarVisible: false,
            inspectorVisible: false,
            sidebarMinimum: MainSplitViewController.resolveSidebarMinimumThickness(railAllowance: 0),
            dividerThickness: 1
        )
        #expect(width == MainSplitViewController.baseWindowMinWidth)
    }

    @Test("Both panels visible sums sidebar, detail, inspector and dividers")
    func visiblePanelsSumThicknesses() {
        let width = MainSplitViewController.resolveWindowMinWidth(
            detailMinimum: MainSplitViewController.defaultDetailMinThickness,
            sidebarVisible: true,
            inspectorVisible: true,
            sidebarMinimum: MainSplitViewController.resolveSidebarMinimumThickness(railAllowance: 0),
            dividerThickness: 1
        )
        #expect(width == 952)
    }

    @Test("A Users & Roles tab widens the window minimum instead of pinning the inspector")
    func usersRolesWidensWindowMinimum() {
        let width = MainSplitViewController.resolveWindowMinWidth(
            detailMinimum: MainSplitViewController.resolveDetailMinimumThickness(for: .usersRoles),
            sidebarVisible: true,
            inspectorVisible: true,
            sidebarMinimum: MainSplitViewController.resolveSidebarMinimumThickness(railAllowance: 0),
            dividerThickness: 1
        )
        #expect(width == 1_164)
    }

    @Test("The workspace rail widens the window minimum by its own width")
    func railWidensWindowMinimum() {
        let withoutRail = MainSplitViewController.resolveWindowMinWidth(
            detailMinimum: MainSplitViewController.defaultDetailMinThickness,
            sidebarVisible: true,
            inspectorVisible: true,
            sidebarMinimum: MainSplitViewController.resolveSidebarMinimumThickness(railAllowance: 0),
            dividerThickness: 1
        )
        let withRail = MainSplitViewController.resolveWindowMinWidth(
            detailMinimum: MainSplitViewController.defaultDetailMinThickness,
            sidebarVisible: true,
            inspectorVisible: true,
            sidebarMinimum: MainSplitViewController.resolveSidebarMinimumThickness(
                railAllowance: WorkspaceRailMetrics.medium.minimumWidth + 1
            ),
            dividerThickness: 1
        )
        #expect(withRail == withoutRail + WorkspaceRailMetrics.medium.minimumWidth + 1)
    }

    @Test(
        "The object browser keeps the same width range whatever the strip's width",
        arguments: [0, WorkspaceRailMetrics.medium.minimumWidth + 1, WorkspaceRailMetrics.maximumWidth + 1]
    )
    func objectBrowserRangeIgnoresTheRail(railAllowance: CGFloat) {
        let minimum = MainSplitViewController.resolveSidebarMinimumThickness(railAllowance: railAllowance)
        let maximum = MainSplitViewController.resolveSidebarMaximumThickness(railAllowance: railAllowance)
        #expect(minimum - railAllowance == MainSplitViewController.sidebarMinThickness)
        #expect(maximum - railAllowance == MainSplitViewController.resolveSidebarMaximumThickness(railAllowance: 0))
        #expect(maximum > minimum)
    }

    @Test("A collapsed sidebar takes the rail with it, so it reserves no width")
    func railReservesNothingWhenSidebarCollapsed() {
        let collapsed = MainSplitViewController.resolveWindowMinWidth(
            detailMinimum: MainSplitViewController.defaultDetailMinThickness,
            sidebarVisible: false,
            inspectorVisible: false,
            sidebarMinimum: MainSplitViewController.resolveSidebarMinimumThickness(
                railAllowance: WorkspaceRailMetrics.medium.minimumWidth + 1
            ),
            dividerThickness: 1
        )
        #expect(collapsed == MainSplitViewController.baseWindowMinWidth)
    }
}
