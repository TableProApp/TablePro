using Microsoft.UI.Xaml.Controls;
using TablePro.Testing;

namespace TablePro.DataGrid.Tests;

public sealed class WinUiAppTests
{
    [Fact]
    public async Task EveryExceptionXamlRaisesIsInTheTestsFailureAndTheFirstLeavesADump()
    {
        var folder = Directory.CreateTempSubdirectory("tablepro-dumps-").FullName;
        var configured = WinUiApp.DumpFolder;
        WinUiApp.DumpFolder = folder;
        try
        {
            var error = await Assert.ThrowsAsync<InvalidOperationException>(() => WinUiHost.RunAsync(async () =>
            {
                List<string> messages = ["the first one", "the second one"];
                foreach (var message in messages)
                {
                    var box = new Border();
                    box.Loaded += (_, _) => throw new InvalidOperationException(message);
                    WinUiHost.Window.Content = box;
                    await WinUiHost.NextFrameAsync();
                    await WinUiHost.NextFrameAsync();
                }
            }));

            Assert.Contains("the first one", error.Message, StringComparison.Ordinal);
            Assert.Contains("the second one", error.Message, StringComparison.Ordinal);
            Assert.Contains("0x80131509", error.Message, StringComparison.Ordinal);
            var dump = new FileInfo(Assert.Single(Directory.GetFiles(folder)));
            Assert.Contains(dump.FullName, error.Message, StringComparison.Ordinal);
            Assert.True(dump.Length > 0);
        }
        finally
        {
            WinUiApp.DumpFolder = configured;
            Directory.Delete(folder, recursive: true);
        }
    }
}
