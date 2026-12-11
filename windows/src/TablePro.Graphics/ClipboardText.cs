using System.Runtime.InteropServices;
using System.Text;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage.Streams;

namespace TablePro.Graphics;

// A program holding the clipboard open makes each call throw CLIPBRD_E_CANT_OPEN for a moment, so it is tried again.
internal static class ClipboardText
{
    private const int Attempts = 5;
    private static readonly TimeSpan Pause = TimeSpan.FromMilliseconds(20);

    // False when the clipboard stayed held, and the text never reached it. Text kept out of history skips Win+V's
    // list and other devices, for writes the user did not ask for as a copy.
    public static bool TrySet(string text, bool inHistory = true) => TrySet(text, null, inHistory);

    // Extra is a format of the app's own beside the text, as a grid copy's cells, which a paste prefers to the text.
    public static bool TrySet(string text, (string Format, string Data)? extra, bool inHistory = true)
    {
        ArgumentNullException.ThrowIfNull(text);
        var package = new DataPackage();
        package.SetText(text);
        if (extra is { } data)
        {
            // A format of the app's own goes as a stream, which the clipboard renders for another process.
            var bytes = Encoding.UTF8.GetBytes(data.Data);
            package.SetData(data.Format, new MemoryStream(bytes, writable: false).AsRandomAccessStream());
        }

        var options = inHistory ? null : new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false };
        // SetContentWithOptions says false where SetContent throws, so a false goes again as a throw does.
        var set = options is null
            ? Retry(() => Clipboard.SetContent(package))
            : Retry(() => Clipboard.SetContentWithOptions(package, options));
        if (!set)
        {
            return false;
        }

        // Kept once the app has closed, as a copy is expected to be; the text is on the clipboard either way.
        _ = Retry(Clipboard.Flush);
        return true;
    }

    // The data of format where the clipboard holds it, else its text; both null when it holds neither, or the clipboard
    // or the program that put them there does not answer.
    public static async Task<(string? Data, string? Text)> TryGetAsync(string format)
    {
        ArgumentNullException.ThrowIfNull(format);
        DataPackageView? content = null;
        if (!Retry(() => content = Clipboard.GetContent()) || content is null)
        {
            return (null, null);
        }

        try
        {
            if (content.Contains(format))
            {
                switch (await content.GetDataAsync(format))
                {
                    case string data:
                        return (data, null);
                    case IRandomAccessStream stream:
                        using (var reader = new StreamReader(stream.AsStreamForRead(), Encoding.UTF8))
                        {
                            return (await reader.ReadToEndAsync().ConfigureAwait(true), null);
                        }

                    default:
                        break;
                }
            }

            return (null, content.Contains(StandardDataFormats.Text) ? await content.GetTextAsync() : null);
        }
        catch (COMException)
        {
            return (null, null);
        }
    }

    // Null when there is no text, or the clipboard or the program that put the text there does not answer.
    public static async Task<string?> TryGetAsync()
    {
        DataPackageView? content = null;
        if (!Retry(() => content = Clipboard.GetContent()) || content is null)
        {
            return null;
        }

        try
        {
            return content.Contains(StandardDataFormats.Text) ? await content.GetTextAsync() : null;
        }
        catch (COMException)
        {
            return null;
        }
    }

    private static bool Retry(Action call) => Retry(() =>
    {
        call();
        return true;
    });

    private static bool Retry(Func<bool> call)
    {
        for (var attempt = 1; ; attempt++)
        {
            try
            {
                if (call())
                {
                    return true;
                }
            }
            catch (COMException) when (attempt < Attempts)
            {
                // Held by another program for a moment; the next attempt may get it.
            }
            catch (COMException)
            {
                return false;
            }
            if (attempt >= Attempts)
            {
                return false;
            }
            Thread.Sleep(Pause);
        }
    }
}
