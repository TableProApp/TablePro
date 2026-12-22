using System.Buffers;
using System.Text;

namespace TablePro.Interop;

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

    // Every path the core reads or writes passes here first, since the name it would get is another file's.
    internal static void RequirePath(string path)
    {
        if (!CanEncode(path))
        {
            throw new TableProException(
                new CoreError("file.not_text", ["file.not_text"], "the path is not valid UTF-8", null, path));
        }
    }
}
