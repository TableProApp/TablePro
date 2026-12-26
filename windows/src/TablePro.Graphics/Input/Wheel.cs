using TerraFX.Interop.Windows;
using static TerraFX.Interop.Windows.Windows;

namespace TablePro.Graphics.Input;

internal static class Wheel
{
    // What a notch scrolls when Windows does not say.
    public const uint DefaultLines = 3;

    // What Windows answers for "One screen at a time".
    public const uint OneScreen = uint.MaxValue;

    // The Windows setting: lines a notch, 0 with the wheel turned off, or OneScreen.
    public static unsafe uint LinesPerNotch()
    {
        var lines = DefaultLines;
        return SystemParametersInfoW(SPI.SPI_GETWHEELSCROLLLINES, 0, &lines, 0) ? lines : DefaultLines;
    }
}
