namespace TablePro.App.Model.Tests;

public sealed class WorkspaceLayoutTests
{
    [Theory]
    [InlineData(452, true)]
    [InlineData(640, true)]
    [InlineData(641, false)]
    [InlineData(1600, false)]
    public void TheObjectPaneIsOverTheTabsOnlyInASmallWindow(double width, bool overlay)
    {
        var layout = At(width);

        Assert.Equal(overlay, layout.Objects.IsOverlay);
        Assert.Equal(!overlay, layout.Objects.IsOpen);
    }

    [Fact]
    public void AWindowMadeSmallAndWideAgainShowsThePaneAgain()
    {
        var layout = At(1200);

        layout.Resize(500);
        Assert.False(layout.Objects.IsOpen);

        layout.Resize(1200);
        Assert.True(layout.Objects.IsOpen);
    }

    [Fact]
    public void AHiddenPaneStaysHiddenAtEveryWidth()
    {
        var layout = At(1200);
        layout.ToggleObjects();

        foreach (var width in (double[])[900, 500, 900, 1200])
        {
            layout.Resize(width);
            Assert.False(layout.Objects.IsOpen);
        }
    }

    [Fact]
    public void OpeningAndClosingTheOverlayLeavesTheWideWindowAsItWas()
    {
        var layout = At(1200);
        layout.ToggleObjects();
        layout.Resize(500);

        layout.ToggleObjects();
        Assert.True(layout.Objects.IsOpen);

        layout.Resize(1200);
        Assert.False(layout.Objects.IsOpen);
    }

    [Fact]
    public void AMediumWindowCapsTheWidthAndAWideOneGivesItBack()
    {
        var layout = At(1200);
        layout.ObjectsWidth = 500;

        layout.Resize(800);
        Assert.Equal(ObjectPane.CompactMaxWidth, layout.ObjectsWidth);

        layout.Resize(1200);
        Assert.Equal(500, layout.ObjectsWidth);
    }

    [Theory]
    [InlineData(1200, true, false)]
    [InlineData(900, true, true)]
    [InlineData(900, false, false)]
    [InlineData(500, false, true)]
    public void TheSidePaneIsOverTheTabsWhenTheyWouldBeTooNarrow(double width, bool objects, bool overlay)
    {
        var layout = At(1200);
        if (!objects)
        {
            layout.ToggleObjects();
        }

        layout.Resize(width);

        Assert.Equal(overlay, layout.Side.IsOverlay);
    }

    [Fact]
    public void HidingTheObjectPaneMakesRoomForTheSidePane()
    {
        var layout = At(900);
        layout.Side.Show();

        layout.ToggleObjects();

        Assert.False(layout.Side.IsOverlay);
    }

    [Fact]
    public void OneOverlayTakesThePlaceOfTheOther()
    {
        var layout = At(1200);
        layout.ShowSide();
        layout.Resize(500);

        layout.ShowSide();
        layout.ShowObjects();
        Assert.True(layout.Objects.IsOpen);
        Assert.False(layout.Side.IsOpen);

        layout.ShowSide();
        Assert.False(layout.Objects.IsOpen);

        layout.Resize(1200);
        Assert.True(layout.Objects.IsOpen && layout.Side.IsOpen);
    }

    [Fact]
    public void ADroppedSidePaneDoesNotComeBackInAWiderWindow()
    {
        var layout = At(1200);
        layout.Side.Show();
        layout.Resize(500);
        layout.Side.Show();

        layout.Side.Drop();
        layout.Resize(1200);

        Assert.False(layout.Side.IsOpen);
    }

    private static WorkspaceLayout At(double width)
    {
        var layout = new WorkspaceLayout();
        layout.Resize(width);
        return layout;
    }
}
