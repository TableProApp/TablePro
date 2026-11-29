namespace TablePro.App.Model.Tests;

public sealed class CompanyServerAddressTests
{
    [Theory]
    [InlineData("TablePro.Example.com", "https://tablepro.example.com")]
    [InlineData("  https://tablepro.example.com/ \n", "https://tablepro.example.com")]
    [InlineData("https://tablepro.example.com:8443", "https://tablepro.example.com:8443")]
    public void AHostAloneBecomesItsHttpsOriginInLowerCase(string typed, string origin)
    {
        Assert.Equal(new Uri(origin), CompanyServerAddress.Parse(typed));
    }

    [Theory]
    [InlineData("http://localhost:8080", "http://localhost:8080")]
    [InlineData("http://127.0.0.1:8080", "http://127.0.0.1:8080")]
    [InlineData("http://api.localhost:8080", "http://api.localhost:8080")]
    [InlineData("http://API.Localhost:8080/", "http://api.localhost:8080")]
    [InlineData("http://127.0.0.2:8080", "http://127.0.0.2:8080")]
    [InlineData("http://[::1]:8080", "http://[::1]:8080")]
    public void PlainHttpReachesEveryHostTheCoreCountsAsThisComputer(string typed, string origin)
    {
        Assert.Equal(new Uri(origin), CompanyServerAddress.Parse(typed));
    }

    [Theory]
    [InlineData("http://tablepro.example.com")]
    [InlineData("http://localhost.example.com")]
    [InlineData("http://127.0.0.1.example.com")]
    [InlineData("http://128.0.0.1")]
    public void PlainHttpToAnotherComputerIsRefused(string typed)
    {
        Assert.Null(CompanyServerAddress.Parse(typed));
    }

    [Theory]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("ftp://tablepro.example.com")]
    [InlineData("https://")]
    [InlineData("https://admin:secret@tablepro.example.com")]
    [InlineData("https://tablepro.example.com/v2")]
    [InlineData("https://tablepro.example.com?server=1")]
    [InlineData("https://tablepro.example.com#top")]
    [InlineData("tablepro example.com")]
    public void AnythingThatIsNotAnOriginIsRefused(string typed)
    {
        Assert.Null(CompanyServerAddress.Parse(typed));
    }
}
