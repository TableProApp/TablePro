using TablePro.Graphics;
using TablePro.Testing;
using Windows.ApplicationModel.DataTransfer;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;

namespace TablePro.DataGrid.Tests;

public sealed class ClipboardTests
{
    [Fact]
    public Task APictureCopyWhileAnotherProgramHoldsTheClipboardFailsAndTheNextOneCopies() => WinUiHost.RunAsync(async () =>
    {
        using var stream = new InMemoryRandomAccessStream();
        var encoder = await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId, stream);
        encoder.SetPixelData(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied, 1, 1, 96, 96, [0, 0, 255, 255]);
        await encoder.FlushAsync();
        stream.Seek(0);
        var picture = RandomAccessStreamReference.CreateFromStream(stream);
        using (var held = HeldClipboard.Hold())
        {
            Assert.True(held.IsHeld);
            Assert.False(ClipboardText.TrySetPicture(picture));
        }

        Assert.True(ClipboardText.TrySetPicture(picture));
        Assert.True(Clipboard.GetContent().Contains(StandardDataFormats.Bitmap));
    });
}
