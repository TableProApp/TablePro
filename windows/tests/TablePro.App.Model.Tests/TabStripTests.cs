namespace TablePro.App.Model.Tests;

public sealed class TabStripTests
{
    [Theory]
    [InlineData(0, 3, 1, 1)]
    [InlineData(2, 3, 1, 0)]
    [InlineData(0, 3, -1, 2)]
    [InlineData(0, 1, 1, 0)]
    [InlineData(-1, 3, 1, 0)]
    [InlineData(-1, 3, -1, 2)]
    [InlineData(-1, 0, 1, -1)]
    public void AStepGoesAroundTheStripAndEntersItWhenNoTabIsSelected(int selected, int count, int step, int expected) =>
        Assert.Equal(expected, TabStrip.Step(selected, count, step));

    [Theory]
    [InlineData("b", "b", "c")]
    [InlineData("c", "c", "b")]
    [InlineData("b", "b c", "a")]
    [InlineData("a", "a b", "c")]
    [InlineData("a", "a b c", null)]
    public void ATabThatLeavesHandsOverToTheNextOneThatStaysOrTheOneBefore(string leaving, string removed, string? expected)
    {
        string[] own = ["a", "b", "c"];
        string Own(string name) => own.Single(item => item == name);

        Assert.Equal(expected, TabStrip.Neighbour(own, Own(leaving), [.. removed.Split(' ').Select(Own)]));
    }
}
