using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// The same cases as the macOS app's ConnectionDestinationTextTests, so both apps name a destination alike.
public sealed class DestinationTextTests
{
    [Theory]
    [InlineData("postgres://admin:s3cret@db.example.com:5432/orders", "postgres://db.example.com:5432/orders")]
    [InlineData("https://token@sr.example.com", "https://sr.example.com")]
    [InlineData("https://good.example.com@evil.example", "https://evil.example")]
    public void AUrlNamesItsServerAndPathNeverItsUserInfo(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Theory]
    [InlineData("libsql://shop-acme.turso.io?authToken=eyJhbGciOi.secret", "libsql://shop-acme.turso.io")]
    [InlineData("https://orders.firebaseio.com/#access_token=abc", "https://orders.firebaseio.com/")]
    [InlineData("md:analytics?motherduck_token=abc", "md:analytics")]
    public void TheQueryAndTheFragmentStayOffScreen(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Theory]
    [InlineData("mongodb://u:p@h1:27017,h2:27017/app?replicaSet=rs0", "mongodb://h1:27017,h2:27017/app")]
    [InlineData("https://u:p@es1:9200,https://u:p@es2:9200", "https://es1:9200,https://es2:9200")]
    public void EveryHostOfAListShowsWithoutItsUserInfo(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Theory]
    [InlineData("https://admin:pa?ss#1@db.example.com/x", "https://db.example.com/x")]
    [InlineData("postgres://u:p@ss@db.example.com/orders", "postgres://db.example.com/orders")]
    [InlineData("admin:pa?ss@db.internal:5432", "db.internal:5432")]
    public void APasswordWithABareReservedCharacterStaysOffScreen(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Theory]
    [InlineData("https://evil.example?next=@good.example", "https://evil.example")]
    [InlineData("https://evil.example:8443#@good.example", "https://evil.example:8443")]
    public void AnAtInTheQueryNeverPicksTheHostShown(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Theory]
    [InlineData("https://evil.example/\u0301user@trusted.example", "https://evil.example/\u0301user@trusted.example")]
    [InlineData("https://evil.example?\u0301x=@trusted.example", "https://evil.example")]
    [InlineData("https://evil.example#\u0301@trusted.example", "https://evil.example")]
    [InlineData("https://u:p@\u0301db.example.com", "https://\u0301db.example.com")]
    public void ACombiningMarkAfterADelimiterNeverHidesIt(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Theory]
    [InlineData(@"https://admin:pa\ss@db.example", "https://db.example")]
    [InlineData(@"https://admin:123\@db.example", "https://db.example")]
    [InlineData(@"https://[::1]\@db.example", @"https://[::1]\@db.example")]
    [InlineData(@"mssql://CORP\alice:pw@sql.example/orders", "mssql://CORP\\\u2026@sql.example/orders")]
    [InlineData(@"https://evil.example\@good.example", @"https://evil.example\@good.example")]
    [InlineData(@"https://u:p@evil.example\@good.example", @"https://evil.example\@good.example")]
    public void ABackslashHidesThePasswordAndKeepsAWhatwgHostInSight(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Theory]
    [InlineData("report#old.sqlite", "report#old.sqlite")]
    [InlineData("data@2024.duckdb", "data@2024.duckdb")]
    [InlineData("md:analytics?motherduck_token=abc", "md:analytics")]
    [InlineData("libsql://u:p@shop.turso.io?authToken=x", "libsql://shop.turso.io")]
    public void AFileEnginesPathStaysAsTypedAndARemoteDatabaseIsNamedAsAServer(string value, string shown) =>
        Assert.Equal(shown, DestinationText.ShownFile(value));

    [Theory]
    [InlineData(" /data/app.duckdb", " /data/app.duckdb")]
    [InlineData("C:\\data\\app.duckdb\u00a0", "C:\\data\\app.duckdb\u00a0")]
    [InlineData(" md:analytics?motherduck_token=abc ", "md:analytics")]
    public void AFileIsNamedWithTheSpacesAroundItsName(string value, string shown) =>
        Assert.Equal(shown, DestinationText.ShownFile(value));

    [Theory]
    [InlineData("admin:pw@db.internal:5432", "db.internal:5432")]
    [InlineData("deploy@bastion.example.com", "bastion.example.com")]
    [InlineData("//u:p@db.example.com/orders", "//db.example.com/orders")]
    public void AServerTypedWithoutASchemeLosesItsUserInfo(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Theory]
    [InlineData("db.example.com", "db.example.com")]
    [InlineData("[::1]:5432", "[::1]:5432")]
    [InlineData("my-project-123", "my-project-123")]
    [InlineData(@"sqlhost\SQLEXPRESS", @"sqlhost\SQLEXPRESS")]
    [InlineData("/Users/me/db@2024?.sqlite", "/Users/me/db@2024?.sqlite")]
    [InlineData("~/data/app#1.duckdb", "~/data/app#1.duckdb")]
    [InlineData(@"C:\data\a@b.db", @"C:\data\a@b.db")]
    [InlineData(@"\\server\share\x.db", @"\\server\share\x.db")]
    [InlineData("  db.example.com \n", "db.example.com")]
    [InlineData("", "")]
    public void ANameAHostAndALocalPathShowAsTyped(string value, string shown) =>
        Assert.Equal(shown, DestinationText.Shown(value));

    [Fact]
    public void ATeamRowsQuestionNamesTheServerAndDatabaseWithNoUserName()
    {
        var connection = Connection("admin:s3cret@pg.example.com", 5432, "orders?sslpassword=x") with { UserName = "admin" };

        Assert.Equal("pg.example.com:5432/orders", DestinationText.Connection(connection, isFileEngine: false));
        Assert.Equal("pg.example.com", DestinationText.Connection(connection with { Port = 0, Database = "" }, isFileEngine: false));
    }

    [Fact]
    public void AFileEnginesQuestionNamesTheFileAsTyped()
    {
        var connection = Connection("localhost", 0, @"C:\data\shop@2024.db");

        Assert.Equal(@"C:\data\shop@2024.db", DestinationText.Connection(connection, isFileEngine: true));
        Assert.Equal("report#old.sqlite", DestinationText.Connection(connection with { Database = "report#old.sqlite" }, isFileEngine: true));
    }

    [Fact]
    public void TwoDestinationsShownAlikeHaveKeysOfTheirOwn()
    {
        var ssh = new SshSettings("gateway", null, null, ["first"], SshAuthMethod.Agent);
        var test = Connection("pg.example.com", 5432, "orders#test") with { Ssh = ssh };

        Assert.Equal(DestinationText.Key(test), DestinationText.Key(test with { Name = "Renamed" }));
        Assert.NotEqual(DestinationText.Key(test), DestinationText.Key(test with { Database = "orders#prod" }));
        Assert.NotEqual(DestinationText.Key(test), DestinationText.Key(test with { Ssh = ssh with { JumpHosts = ["second"] } }));
    }

    [Fact]
    public void ATunnelNamesItsServerAndThePortTheConnectionSets()
    {
        var ssh = new SshSettings("ops@gateway", 2222, "ops", [], SshAuthMethod.Agent);

        Assert.Equal("gateway:2222", DestinationText.Ssh(ssh));
        Assert.Equal("gateway", DestinationText.Ssh(ssh with { Port = null }));
    }

    private static SavedConnection Connection(string host, int port, string database) =>
        new(null, "Orders", "postgres", host, port, database, string.Empty, TlsSettings.Disabled);
}
