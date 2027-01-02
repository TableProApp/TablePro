namespace TablePro.App.Model.Tests;

public sealed class AdaptiveLayoutTests
{
    [Theory]
    [InlineData(500, false)]
    [InlineData(641, true)]
    public void ANarrowTitleBarLeavesItsRoomToTheTabs(double width, bool named) =>
        Assert.Equal(named, AdaptiveLayout.TitleBarNames(width));

    [Theory]
    [InlineData(452, false)]
    [InlineData(679, false)]
    [InlineData(680, true)]
    [InlineData(1600, true)]
    public void TheRowDetailsSitBesideTheGridOnlyInAWideTab(double width, bool beside)
    {
        Assert.Equal(beside, AdaptiveLayout.DetailsBeside(width));
        Assert.True(!beside || width - AdaptiveLayout.DetailsWidth > AdaptiveLayout.DetailsWidth);
    }

    [Theory]
    [InlineData(452, false)]
    [InlineData(1000, true)]
    public void AFilterRuleTakesTwoLinesInANarrowTab(double width, bool oneLine) =>
        Assert.Equal(oneLine, AdaptiveLayout.FilterRuleOnOneLine(width));

    [Theory]
    [InlineData(120, 72)]
    [InlineData(600, 200)]
    public void TheFilterRulesKeepToAThirdOfTheTab(double height, double most) =>
        Assert.Equal(most, AdaptiveLayout.FilterRulesHeight(height));

    [Theory]
    [InlineData(452, false)]
    [InlineData(500, false)]
    [InlineData(976, true)]
    public void TheSettingsListSitsBesideItsPageOnlyInAWideWindow(double width, bool beside) =>
        Assert.Equal(beside, AdaptiveLayout.SettingsListBeside(width));

    [Theory]
    [InlineData(544, false)]
    [InlineData(744, true)]
    public void TheFormStatusTakesItsOwnRowInANarrowForm(double width, bool beside) =>
        Assert.Equal(beside, AdaptiveLayout.FormStatusBeside(width));

    [Theory]
    [InlineData(444, true)]
    [InlineData(443, false)]
    public void TheFilterCommandsTakeTheirOwnLineWhereTheyDoNotFit(double width, bool beside) =>
        Assert.Equal(beside, AdaptiveLayout.FilterCommandsBeside(width, 8, [120, 100, 110, 90]));

    [Theory]
    [InlineData(600, 100, 200, 60, 100, 200, 60)]
    [InlineData(330, 50, 400, 60, 50, 220, 60)]
    [InlineData(330, 400, 400, 60, 135, 135, 60)]
    [InlineData(330, 400, 400, 400, 110, 110, 110)]
    [InlineData(330, 400, 0, 0, 330, 0, 0)]
    [InlineData(-20, 50, 50, 50, 0, 0, 0)]
    [InlineData(double.PositiveInfinity, 400, 400, 60, 400, 400, 60)]
    public void ALongNameOrDetailGivesWayBeforeTheRestLeavesTheRow(
        double available, double name, double detail, double tags, double nameGets, double detailGets, double tagsGet) =>
        Assert.Equal<double>(
            [nameGets, detailGets, tagsGet], AdaptiveLayout.ShareWidth(available, [name, detail, tags]));

    [Theory]
    [InlineData(500, 480)]
    [InlineData(700, 480)]
    [InlineData(1920, 1080)]
    [InlineData(20, 20)]
    public void ThePaletteStaysInsideItsWindow(double width, double height)
    {
        var place = AdaptiveLayout.Palette(width, height);

        Assert.True(place.Left >= 0 && place.Width >= 0 && place.MaxHeight >= 0);
        Assert.True(place.Left + place.Width <= width);
        Assert.True(place.MaxHeight == 0 || place.Top + place.MaxHeight <= height);
    }

    [Fact]
    public void ThePaletteKeepsItsFullSizeWhereItFits() =>
        Assert.Equal(new PalettePlace(180, 180, 640, 460), AdaptiveLayout.Palette(1000, 1000));
}
