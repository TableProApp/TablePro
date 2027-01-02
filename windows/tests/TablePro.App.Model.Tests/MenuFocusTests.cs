using System.Runtime.CompilerServices;

namespace TablePro.App.Model.Tests;

public sealed class MenuFocusTests
{
    private readonly MenuFocus<string> _focus = new(place => place != "closed tab");

    [Fact]
    public void AMenuThatClosesGivesTheKeyboardBackOnce()
    {
        Assert.Null(_focus.Enter("Query", MenuFocusFrom.Window, "editor", isWalking: false));
        Assert.Equal("editor", _focus.Enter("Query", MenuFocusFrom.OpenMenu, "item", isWalking: false));
        Assert.Null(_focus.Enter("Query", MenuFocusFrom.OpenMenu, "item", isWalking: false));
    }

    [Fact]
    public void GoingOnToTheNextMenuKeepsThePlace()
    {
        _focus.Enter("Query", MenuFocusFrom.Window, "editor", isWalking: false);

        // With Right: its own title, and then the next one.
        Assert.Null(_focus.Enter("Query", MenuFocusFrom.OpenMenu, "item", isWalking: true));
        Assert.Null(_focus.Enter("Help", MenuFocusFrom.MenuBar, "Query", isWalking: true));
        // With the pointer.
        Assert.Null(_focus.Enter("File", MenuFocusFrom.OpenMenu, "item", isWalking: false));

        Assert.Equal("editor", _focus.Enter("File", MenuFocusFrom.OpenMenu, "item", isWalking: false));
    }

    [Fact]
    public void APlaceTheCommandTookAwayLeavesTheKeyboardOnTheTitle()
    {
        _focus.Enter("Database", MenuFocusFrom.Window, "closed tab", isWalking: false);

        Assert.Null(_focus.Enter("Database", MenuFocusFrom.OpenMenu, "item", isWalking: false));
    }

    [Fact]
    public void APlaceTheKeyboardNeverCameBackToIsLetGo()
    {
        var focus = new MenuFocus<object>(_ => true);
        var place = OpenAMenuFromAPlaceOfItsOwn(focus);

        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();

        Assert.False(place.IsAlive);
        Assert.Null(focus.Place);
    }

    // On its own, since a debug build keeps a method's locals to its end.
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static WeakReference OpenAMenuFromAPlaceOfItsOwn(MenuFocus<object> focus)
    {
        var place = new object();
        focus.Enter("Query", MenuFocusFrom.Window, place, isWalking: false);
        return new WeakReference(place);
    }

    [Fact]
    public void WhoeverWalkedToTheBarStaysThere()
    {
        _focus.Enter("Query", MenuFocusFrom.Window, "editor", isWalking: false);
        _focus.Enter("File", MenuFocusFrom.Window, "button", isWalking: true);

        Assert.Null(_focus.Enter("File", MenuFocusFrom.OpenMenu, "item", isWalking: false));
    }
}
