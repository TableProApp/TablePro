namespace TablePro.App.Model.Tests;

public sealed class MenuFocusTests
{
    private readonly MenuFocus<string> _focus = new();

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
    public void WhoeverWalkedToTheBarStaysThere()
    {
        _focus.Enter("Query", MenuFocusFrom.Window, "editor", isWalking: false);
        _focus.Enter("File", MenuFocusFrom.Window, "button", isWalking: true);

        Assert.Null(_focus.Enter("File", MenuFocusFrom.OpenMenu, "item", isWalking: false));
    }
}
