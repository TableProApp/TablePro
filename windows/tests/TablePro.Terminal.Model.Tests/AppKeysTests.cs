namespace TablePro.Terminal.Model.Tests;

public sealed class AppKeysTests
{
    private const ushort KeyC = 0x43;
    private const ushort KeyV = 0x56;
    private const ushort KeyW = 0x57;
    private const ushort KeyT = 0x54;
    private const ushort KeyF = 0x46;
    private const ushort KeyX = 0x58;
    private const ushort Tab = 0x09;
    private const ushort F4 = 0x73;
    private const ushort F5 = 0x74;
    private const ushort F6 = 0x75;
    private const ushort F10 = 0x79;
    private const ushort PageUp = 0x21;
    private const ushort Left = 0x25;
    private const ushort Right = 0x27;
    private const ushort Insert = 0x2D;
    private const ushort Digit3 = 0x33;
    private const ushort Oem3 = 0xC0;

    [Fact]
    public void CtrlCCopiesOnlyWithASelection()
    {
        Assert.Equal(KeyRoute.Copy, AppKeys.Route(KeyC, 0x2E, KeyModifiers.LeftControl, hasSelection: true));
        Assert.Equal(KeyRoute.Program, AppKeys.Route(KeyC, 0x2E, KeyModifiers.LeftControl, hasSelection: false));
    }

    [Theory]
    [InlineData(KeyW, KeyModifiers.LeftControl)]
    [InlineData(KeyT, KeyModifiers.LeftControl)]
    [InlineData(KeyF, KeyModifiers.LeftControl)]
    [InlineData(F5, KeyModifiers.None)]
    [InlineData(F6, KeyModifiers.None)]
    [InlineData(F6, KeyModifiers.LeftShift)]
    [InlineData(F10, KeyModifiers.None)]
    [InlineData(KeyX, KeyModifiers.LeftAlt)]
    [InlineData(PageUp, KeyModifiers.None)]
    [InlineData(KeyC, KeyModifiers.LeftControl | KeyModifiers.RightAlt)]
    public void TheShellsKeysGoToTheProgram(ushort key, KeyModifiers held) =>
        Assert.Equal(KeyRoute.Program, AppKeys.Route(key, 0, held, hasSelection: false));

    [Theory]
    [InlineData(Tab, KeyModifiers.LeftControl)]
    [InlineData(Tab, KeyModifiers.LeftControl | KeyModifiers.LeftShift)]
    [InlineData(F4, KeyModifiers.LeftControl)]
    [InlineData(F4, KeyModifiers.LeftAlt)]
    [InlineData(Digit3, KeyModifiers.LeftControl)]
    [InlineData(KeyT, KeyModifiers.LeftControl | KeyModifiers.LeftShift)]
    public void TheTabStripsAndTheWindowsKeysStayTheApps(ushort key, KeyModifiers held) =>
        Assert.Equal(KeyRoute.App, AppKeys.Route(key, 0, held, hasSelection: false));

    [Fact]
    public void TheContextMenusKeysOpenTheTerminalsMenu()
    {
        Assert.Equal(KeyRoute.App, AppKeys.Route(0x5D, 0x5D, KeyModifiers.None, false));
        Assert.Equal(KeyRoute.App, AppKeys.Route(F10, 0x44, KeyModifiers.LeftShift, false));
        Assert.Equal(KeyRoute.Program, AppKeys.Route(F10, 0x44, KeyModifiers.None, false));
    }

    [Fact]
    public void CtrlBackquoteIsTheAppsOnEveryLayout()
    {
        Assert.Equal(KeyRoute.App, AppKeys.Route(Oem3, AppKeys.BackquoteScanCode, KeyModifiers.LeftControl, false));
        Assert.Equal(KeyRoute.App, AppKeys.Route(0xDE, AppKeys.BackquoteScanCode, KeyModifiers.RightControl, false));
    }

    [Fact]
    public void CtrlShiftAndTheArrowsWalkThePrompts()
    {
        const KeyModifiers held = KeyModifiers.LeftControl | KeyModifiers.LeftShift;
        Assert.Equal(KeyRoute.PreviousPrompt, AppKeys.Route(Left, 0x4B, held, false));
        Assert.Equal(KeyRoute.NextPrompt, AppKeys.Route(Right, 0x4D, held, false));
        Assert.Equal(KeyRoute.Program, AppKeys.Route(Left, 0x4B, KeyModifiers.LeftControl, false));
        Assert.Equal(KeyRoute.Program, AppKeys.Route(Right, 0x4D, KeyModifiers.LeftShift, false));
        Assert.Equal(KeyRoute.Program, AppKeys.Route(Left, 0x4B, held | KeyModifiers.LeftAlt, false));
    }

    [Fact]
    public void ClipboardAndScrollKeys()
    {
        Assert.Equal(KeyRoute.Copy, AppKeys.Route(KeyC, 0, KeyModifiers.LeftControl | KeyModifiers.LeftShift, false));
        Assert.Equal(KeyRoute.Paste, AppKeys.Route(KeyV, 0, KeyModifiers.LeftControl | KeyModifiers.LeftShift, false));
        Assert.Equal(KeyRoute.Paste, AppKeys.Route(KeyV, 0, KeyModifiers.LeftControl, false));
        Assert.Equal(KeyRoute.Paste, AppKeys.Route(Insert, 0, KeyModifiers.LeftShift, false));
        Assert.Equal(KeyRoute.Copy, AppKeys.Route(Insert, 0, KeyModifiers.LeftControl, false));
        Assert.Equal(KeyRoute.Find, AppKeys.Route(KeyF, 0, KeyModifiers.LeftControl | KeyModifiers.LeftShift, false));
        Assert.Equal(KeyRoute.ScrollPageUp, AppKeys.Route(PageUp, 0, KeyModifiers.LeftShift, false));
    }
}
