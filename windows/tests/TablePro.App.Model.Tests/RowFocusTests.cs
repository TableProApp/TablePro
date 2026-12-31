using TablePro.App.Model;

namespace TablePro.App.Model.Tests;

public sealed class RowFocusTests
{
    [Theory]
    [InlineData("a", "a", "a", null)]
    [InlineData("a", "a", "picked", "a")]
    [InlineData("a", "b", "b", "a")]
    [InlineData("a", "b", "picked", "a")]
    [InlineData("gone", "b", "b", null)]
    [InlineData("gone", "b", "picked", "b")]
    [InlineData("gone", null, "picked", null)]
    [InlineData("a", "a", "clicked", null)]
    public void TheKeyboardGoesBackUnlessThePersonMovedIt(string row, string? beside, string on, string? expected) =>
        Assert.Equal(expected, new RowFocus(row, beside).Target(on, "picked", key => key != "gone"));

    [Fact]
    public void AMergeBeforeTheLastSettledKeepsTheRowItWaitsFor()
    {
        var pending = new RowFocus("moved", "beside");

        Assert.Equal(new RowFocus("moved", "next"), new RowFocus("beside", "next").Over(pending));
        Assert.Equal(new RowFocus("clicked", "clicked"), new RowFocus("clicked", "clicked").Over(pending));
        Assert.Equal(new RowFocus("a", "a"), new RowFocus("a", "a").Over(null));
    }
}
