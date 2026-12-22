using System.Buffers;
using System.Text;

namespace TablePro.App.Model;

// The core reads every string as UTF-8, where a lone surrogate, which a Windows file name can hold, becomes U+FFFD.
public static class Utf8Text
{
    public static bool CanEncode(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        var rest = text.AsSpan();
        while (!rest.IsEmpty)
        {
            if (Rune.DecodeFromUtf16(rest, out _, out var read) != OperationStatus.Done)
            {
                return false;
            }

            rest = rest[read..];
        }

        return true;
    }
}
