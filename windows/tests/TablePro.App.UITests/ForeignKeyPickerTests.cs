using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    [Theory]
    [MemberData(nameof(Themes))]
    public void AForeignKeyCellTakesItsValueFromASearchableList(string theme)
    {
        using var app = AppSession.Launch(theme);
        app.OpenSampleFromHelp();
        app.Click(app.FindByName("Track", app.Find("ObjectTree")), () => app.TryFind("TableStatus") is not null);
        var tracks = app.Find("ResultsGrid");
        Assert.Equal("1", app.WaitForCell(tracks, 0, 2, value => value == "1"));
        app.Click(CellOf(tracks, 0, 2));

        // The tab reads its keys once its first page shows; until then F2 opens the text editor.
        Assert.True(Retry.WhileFalse(
            () =>
            {
                app.Chord(() => app.TryFind("CellFkSearch") is not null || GridEditor(tracks) is not null, VirtualKeyShort.F2);
                if (app.TryFind("CellFkSearch") is not null)
                {
                    return true;
                }

                app.Chord(() => GridEditor(tracks) is null, VirtualKeyShort.ESCAPE);
                return false;
            },
            AppSession.Wait,
            throwOnTimeout: false).Success);
        app.FindByNamePrefix("1, For Those About To Rock", app.Find("CellFkRows"));
        app.Screenshot("153-foreign-key-picker");

        // Found by its title in another case, and written with Enter as a pending change.
        app.Find("CellFkSearch").AsTextBox().Text = "let there";
        app.FindByName("4, Let There Be Rock", app.Find("CellFkRows"));
        app.Screenshot("154-foreign-key-picker-search");
        app.Find("CellFkSearch").Focus();
        app.Chord(() => app.TryFind("CellFkSearch") is null, VirtualKeyShort.RETURN);
        Assert.Equal("4", app.WaitForCell(tracks, 0, 2, value => value == "4"));
        Assert.Equal("edited", ItemStatusOf(tracks, 0, 2));
    }
}
