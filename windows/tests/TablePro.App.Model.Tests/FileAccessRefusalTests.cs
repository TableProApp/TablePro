using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class FileAccessRefusalTests
{
    [Theory]
    [InlineData("driver.file_access_off", true)]
    [InlineData("driver.file_access_denied", false)]
    [InlineData("driver.query_failed", false)]
    public void OnlyAStatementKeptFromAnotherFileOffersFileAccess(string cause, bool offers)
    {
        var bare = new CoreError(cause, [cause], "refused", null, null);
        var wrapped = new CoreError("operation.driver", ["operation.driver", cause], "refused", null, null);

        Assert.Equal((offers, offers), (FileAccessRefusal.Is(bare), FileAccessRefusal.Is(wrapped)));
    }
}
