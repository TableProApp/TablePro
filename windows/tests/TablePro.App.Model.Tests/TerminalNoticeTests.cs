namespace TablePro.App.Model.Tests;

public sealed class TerminalNoticeTests
{
    [Fact]
    public void AMessageKeepsItsTitleAboveItsText()
    {
        Assert.Equal(["Build", "done"], TerminalNotice.Lines("Build", "done"));
        Assert.Equal(["done"], TerminalNotice.Lines(string.Empty, "done"));
        Assert.Equal(["Build"], TerminalNotice.Lines("Build", " "));
    }

    // Windows refuses a notification past 5,120 characters of XML, and an apostrophe takes six.
    [Fact]
    public void ALongMessageStillFitsTheNotification()
    {
        var apostrophes = new string('\'', 4_000);
        var written = TerminalNotice.Lines(apostrophes, apostrophes).Append(TerminalNotice.Heading(apostrophes));

        Assert.True(written.Sum(line => line.Length * 6) < 4_000);
    }

    // A server sets its shell's title, however long, and never takes its own name off the message.
    [Fact]
    public void AMessageFromAnSshShellIsHeadedByItsServer()
    {
        var title = TerminalTitles.Of(new string('x', 500), "deploy@db.example.com", "deploy@db.example.com", "Terminal", "{0}: {1}");

        Assert.StartsWith("deploy@db.example.com: x", TerminalNotice.Heading(title), StringComparison.Ordinal);
    }

    [Fact]
    public void ACutKeepsWholeCharacters()
    {
        var heading = TerminalNotice.Heading(new string('a', 99) + "😀 and more");

        Assert.Equal(new string('a', 99) + "…", heading);
        Assert.Equal("make", TerminalNotice.Heading(" make "));
    }
}
