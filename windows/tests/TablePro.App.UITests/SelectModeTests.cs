using FlaUI.Core.AutomationElements;
using FlaUI.Core.Definitions;
using FlaUI.Core.Tools;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void RowsFoldedWhileSelectingComeBackWithoutTheirBoxes(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.FindByName("Track", app.Find("ObjectTree"));
        app.Find("HomeItem").AsListBoxItem().Select();
        var tree = app.Find("ConnectionTree");
        app.FindByName("Recent", tree);
        var plain = Indent();

        app.Find("SelectButton").AsToggleButton().Toggle();
        Assert.True(Settles(() => Indent() > plain), $"{plain} {Indent()}");
        Fold(ExpandCollapseState.Collapsed);
        app.Find("SelectButton").AsToggleButton().Toggle();
        Fold(ExpandCollapseState.Expanded);

        Assert.True(Settles(() => Indent() == plain), $"{plain} {Indent()}");
        app.Screenshot("30-home-select-off");

        // UI Automation has no element for a row's box, which moves the name to the right.
        int Indent()
        {
            var row = app.FindByNamePrefix("Chinook (Sample),", tree);
            return app.FindByName("Chinook (Sample)", row).BoundingRectangle.Left - row.BoundingRectangle.Left;
        }

        void Fold(ExpandCollapseState state)
        {
            var section = app.FindByName("Recent", tree).Patterns.ExpandCollapse.Pattern;
            if (state == ExpandCollapseState.Expanded)
            {
                section.Expand();
            }
            else
            {
                section.Collapse();
            }

            Assert.True(Settles(() => section.ExpandCollapseState.Value == state));
        }

        static bool Settles(Func<bool> check) => Retry.WhileFalse(check, AppSession.Wait, throwOnTimeout: false).Success;
    }
}
