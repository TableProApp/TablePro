using System.Runtime.InteropServices;
using System.Text;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage.Streams;

namespace TablePro.Graphics;

internal enum ClipboardReadKind
{
    Data,
    Text,
    Empty,
    TooLarge,
    Failed,
}

// What a paste found on the clipboard: the app's own format's data, else the text, or why there is neither.
internal sealed record ClipboardRead(ClipboardReadKind Kind, string? Value = null)
{
    public static ClipboardRead Empty { get; } = new(ClipboardReadKind.Empty);

    public static ClipboardRead TooLarge { get; } = new(ClipboardReadKind.TooLarge);

    public static ClipboardRead Failed { get; } = new(ClipboardReadKind.Failed);
}

// A program holding the clipboard open makes each call throw CLIPBRD_E_CANT_OPEN for a moment, so it is tried again.
public static class ClipboardText
{
    private const int Attempts = 5;
    private static readonly TimeSpan Pause = TimeSpan.FromMilliseconds(20);

    // False when the clipboard stayed held, and the text never reached it. Text kept out of history skips Win+V's
    // list and other devices, for writes the user did not ask for as a copy. Text not kept goes when the app closes.
    public static bool TrySet(string text, bool inHistory = true, bool keep = true) =>
        TrySet(text, null, inHistory, keep);

    // Extra is a format of the app's own beside the text, as a grid copy's cells, which a paste prefers to the text.
    public static bool TrySet(string text, (string Format, string Data)? extra, bool inHistory = true, bool keep = true)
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
        if (keep)
        {
            _ = Retry(Clipboard.Flush);
        }

        return true;
    }

    // The clipboard reads a picture's stream only at the flush, so a picture whose flush failed was not copied.
    public static bool TrySetPicture(RandomAccessStreamReference picture)
    {
        ArgumentNullException.ThrowIfNull(picture);
        var package = new DataPackage();
        package.SetBitmap(picture);
        return Retry(() => Clipboard.SetContent(package)) && Retry(Clipboard.Flush);
    }

    // The data of format where the clipboard holds it, else its text, each refused past maxBytes of UTF-8 before more is
    // held: any program can put anything there. Failed when the clipboard or the program that filled it does not answer.
    internal static async Task<ClipboardRead> TryGetAsync(string format, long maxBytes)
    {
        ArgumentNullException.ThrowIfNull(format);
        DataPackageView? content = null;
        if (!Retry(() => content = Clipboard.GetContent()) || content is null)
        {
            return ClipboardRead.Failed;
        }

        try
        {
            if (content.Contains(format))
            {
                switch (await content.GetDataAsync(format))
                {
                    case string data:
                        return Bounded(data, maxBytes) ?? new ClipboardRead(ClipboardReadKind.Data, data);
                    case IRandomAccessStream stream:
                        return await ReadAsync(stream, maxBytes).ConfigureAwait(true);
                    default:
                        break;
                }
            }

            if (!content.Contains(StandardDataFormats.Text))
            {
                return ClipboardRead.Empty;
            }

            var text = await content.GetTextAsync();
            return Bounded(text, maxBytes) ?? new ClipboardRead(ClipboardReadKind.Text, text);
        }
        catch (COMException)
        {
            return ClipboardRead.Failed;
        }
        catch (IOException)
        {
            return ClipboardRead.Failed;
        }
    }

    // A UTF-16 unit is at least one byte of UTF-8, so a string longer than the bound is past it.
    private static ClipboardRead? Bounded(string text, long maxBytes) =>
        text.Length > maxBytes || Encoding.UTF8.GetByteCount(text) > maxBytes ? ClipboardRead.TooLarge : null;

    private static async Task<ClipboardRead> ReadAsync(IRandomAccessStream stream, long maxBytes)
    {
        using (stream)
        {
            if (stream.Size > (ulong)maxBytes)
            {
                return ClipboardRead.TooLarge;
            }

            using var input = stream.AsStreamForRead();
            using var bytes = new MemoryStream();
            var chunk = new byte[81_920];
            int read;
            while ((read = await input.ReadAsync(chunk).ConfigureAwait(true)) > 0)
            {
                if (bytes.Length + read > maxBytes)
                {
                    return ClipboardRead.TooLarge;
                }

                bytes.Write(chunk, 0, read);
            }

            return new ClipboardRead(
                ClipboardReadKind.Data,
                Encoding.UTF8.GetString(bytes.GetBuffer(), 0, checked((int)bytes.Length)));
        }
    }

    // Null when there is no text, or the clipboard or the program that put the text there does not answer.
    internal static async Task<string?> TryGetAsync()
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
