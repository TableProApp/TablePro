namespace TablePro.App.Model.Tests;

public sealed class TerminalTitlesTests
{
    [Fact]
    public void AnSshShellKeepsItsServerAheadOfAnyTitleItSets()
    {
        Assert.Equal("deploy@bastion", TerminalTitles.Of("", "", "deploy@bastion", "Terminal", "{0}: {1}"));
        Assert.Equal(
            "deploy@bastion: Terminal",
            TerminalTitles.Of("Terminal", "", "deploy@bastion", "Terminal", "{0}: {1}"));
    }

    [Fact]
    public void AnotherTerminalTakesItsProgramsTitleThenItsClientsName()
    {
        Assert.Equal("vim", TerminalTitles.Of("vim", "psql", null, "Terminal", "{0}: {1}"));
        Assert.Equal("psql", TerminalTitles.Of("", "psql", null, "Terminal", "{0}: {1}"));
        Assert.Equal("Terminal", TerminalTitles.Of("", "", null, "Terminal", "{0}: {1}"));
    }
}
