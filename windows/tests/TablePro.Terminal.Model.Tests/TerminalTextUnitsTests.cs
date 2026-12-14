namespace TablePro.Terminal.Model.Tests;

public sealed class TerminalTextUnitsTests
{
    [Fact]
    public void ACharacterIsAGraphemeWhateverItsUnits()
    {
        const string text = "a😀éb";

        Assert.Equal(1, TerminalTextUnits.NextCharacter(text, 0));
        Assert.Equal(3, TerminalTextUnits.NextCharacter(text, 1));
        Assert.Equal(5, TerminalTextUnits.NextCharacter(text, 3));
        Assert.Equal(3, TerminalTextUnits.PreviousCharacter(text, 5));
        Assert.Equal(1, TerminalTextUnits.PreviousCharacter(text, 3));
        Assert.Equal(text.Length, TerminalTextUnits.NextCharacter(text, text.Length));
    }

    [Fact]
    public void AStepBackStopsAtALineBreakAndCrossesIt()
    {
        const string text = "ab\n😀c";

        Assert.Equal(2, TerminalTextUnits.PreviousCharacter(text, 3));
        Assert.Equal(3, TerminalTextUnits.PreviousCharacter(text, 5));
        Assert.Equal(5, TerminalTextUnits.PreviousCharacter(text, 6));
        Assert.Equal(0, TerminalTextUnits.PreviousCharacter(text, 0));
    }

    [Fact]
    public void AWordStartsAfterWhatIsNotOne()
    {
        const string text = "psql -h db.local";

        Assert.Equal(6, TerminalTextUnits.NextWord(text, 0));
        Assert.Equal(6, TerminalTextUnits.NextWord(text, 5));
        Assert.Equal(8, TerminalTextUnits.NextWord(text, 6));
        Assert.Equal(11, TerminalTextUnits.PreviousWord(text, 13));
        Assert.Equal(0, TerminalTextUnits.PreviousWord(text, 3));
    }
}
