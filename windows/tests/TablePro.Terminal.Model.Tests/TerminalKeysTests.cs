using System.Reflection;
using System.Text.RegularExpressions;

namespace TablePro.Terminal.Model.Tests;

public sealed partial class TerminalKeysTests
{
    private static readonly string Sources = typeof(TerminalKeysTests).Assembly
        .GetCustomAttributes<AssemblyMetadataAttribute>()
        .Single(attribute => attribute.Key == "Sources").Value!;

    [Theory]
    [InlineData(0x1E, false, GhosttyKey.A)]
    [InlineData(0x10, false, GhosttyKey.Q)]
    [InlineData(0x29, false, GhosttyKey.Backquote)]
    [InlineData(0x28, false, GhosttyKey.Quote)]
    [InlineData(0x2B, false, GhosttyKey.Backslash)]
    [InlineData(0x56, false, GhosttyKey.IntlBackslash)]
    [InlineData(0x73, false, GhosttyKey.IntlRo)]
    [InlineData(0x7D, false, GhosttyKey.IntlYen)]
    [InlineData(0x0B, false, GhosttyKey.Digit0)]
    [InlineData(0x1C, false, GhosttyKey.Enter)]
    [InlineData(0x1C, true, GhosttyKey.NumpadEnter)]
    [InlineData(0x48, true, GhosttyKey.ArrowUp)]
    [InlineData(0x48, false, GhosttyKey.Numpad8)]
    [InlineData(0x53, true, GhosttyKey.Delete)]
    [InlineData(0x38, true, GhosttyKey.AltRight)]
    [InlineData(0x5B, true, GhosttyKey.MetaLeft)]
    [InlineData(0x58, false, GhosttyKey.F12)]
    [InlineData(0x7F, false, GhosttyKey.Unidentified)]
    public void AScanCodeNamesTheKeyAtItsPlaceWhateverTheLayout(int scanCode, bool extended, GhosttyKey key) =>
        Assert.Equal(key, TerminalKeys.KeyOf((ushort)scanCode, extended));

    [Fact]
    public void NumLockAndPauseComeFromTheirVirtualKeys()
    {
        Assert.Equal(GhosttyKey.NumLock, TerminalKeys.KeyOf(0x45, extended: true, virtualKey: 0x90));
        Assert.Equal(GhosttyKey.Pause, TerminalKeys.KeyOf(0x45, extended: false, virtualKey: 0x13));
    }

    [Fact]
    public void ModifierBitsMarkTheRightHandSide()
    {
        Assert.Equal(1, TerminalKeys.Bits(KeyModifiers.LeftShift));
        Assert.Equal(1 | 64, TerminalKeys.Bits(KeyModifiers.RightShift));
        Assert.Equal(2 | 128 | 4, TerminalKeys.Bits(KeyModifiers.RightControl | KeyModifiers.LeftAlt));
        Assert.Equal(4 | 256, TerminalKeys.Bits(KeyModifiers.RightAlt));
        Assert.Equal(8 | 512, TerminalKeys.Bits(KeyModifiers.RightWindows));
        Assert.Equal(16 | 32, TerminalKeys.Bits(KeyModifiers.CapsLock | KeyModifiers.NumLock));
    }

    [Fact]
    public void EveryKeyValueIsTheCores()
    {
        var source = File.ReadAllText(Path.Combine(Sources, "..", "..", "core", "crates", "terminal", "src", "vt", "key_code.rs"));
        var core = KeyValue().Matches(source).ToDictionary(match => match.Groups[1].Value, match => int.Parse(match.Groups[2].Value, System.Globalization.CultureInfo.InvariantCulture));

        Assert.NotEmpty(core);
        Assert.Equal(core, Enum.GetValues<GhosttyKey>().ToDictionary(key => key.ToString(), key => (int)key));
    }

    [Theory]
    [InlineData("a", false, KeyModifiers.None, KeyTiming.WithCharacter)]
    [InlineData("A", false, KeyModifiers.LeftShift, KeyTiming.WithCharacter)]
    [InlineData("@", false, KeyModifiers.LeftControl | KeyModifiers.RightAlt, KeyTiming.WithCharacter)]
    [InlineData("\u0003", false, KeyModifiers.LeftControl, KeyTiming.Now)]
    [InlineData("x", false, KeyModifiers.LeftAlt, KeyTiming.Now)]
    [InlineData("\r", false, KeyModifiers.None, KeyTiming.Now)]
    [InlineData(null, false, KeyModifiers.None, KeyTiming.Now)]
    [InlineData("´", true, KeyModifiers.None, KeyTiming.Composing)]
    public void ATextKeyWaitsForTheCharacterWindowsMakes(string? text, bool dead, KeyModifiers held, KeyTiming timing) =>
        Assert.Equal(timing, KeyText.When(text, dead, held));

    [Fact]
    public void ALayoutSpendsShiftOnAChangedCharacterAndAltGrOnItsOwn()
    {
        Assert.Equal(1, KeyText.Consumed(KeyModifiers.LeftShift, "A", "a"));
        Assert.Equal(0, KeyText.Consumed(KeyModifiers.LeftShift, null, "a"));
        Assert.Equal(2 | 4 | 256, KeyText.Consumed(KeyModifiers.LeftControl | KeyModifiers.RightAlt, "@", "q"));
        Assert.Equal(0, KeyText.Consumed(KeyModifiers.LeftControl, "\u0003", "c"));
    }

    [Fact]
    public void TheUnshiftedValueIsTheFirstScalar()
    {
        Assert.Equal('a', KeyText.Scalar("a"));
        Assert.Equal(0x1F600, KeyText.Scalar("😀"));
        Assert.Null(KeyText.Scalar("\r"));
        Assert.Null(KeyText.Scalar(null));
    }

    [GeneratedRegex(@"^\s*(\w+)\s*=\s*(\d+),", RegexOptions.Multiline)]
    private static partial Regex KeyValue();
}
