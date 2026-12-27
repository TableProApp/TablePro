using Microsoft.UI.Xaml.Controls;

namespace TablePro.DataGrid.Tests;

public sealed class WinUiAppTests
{
    [Fact]
    public async Task EveryExceptionXamlRaisesIsInTheTestsFailure()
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
    }
}
