namespace TablePro.Interop.Tests;

public sealed class TeamCopyServerTests
{
    [Fact]
    public void ABlankHostIsLocalhost()
    {
        var server = TableProCore.TeamCopyServer(
            """{"name":"Shop","type":"PostgreSQL","host":"","port":5433,"username":"app"}""");

        Assert.Equal(new TeamCopyServer("localhost", 5433, TlsMode.Disable, "app"), server);
    }

    [Theory]
    [InlineData("http://shop.example.com", TlsMode.Disable)]
    [InlineData("libsql://shop.example.com", TlsMode.VerifyFull)]
    public void ALibSqlUrlDecidesTheServerAndTheEncryption(string url, TlsMode expected)
    {
        var server = TableProCore.TeamCopyServer(
            $$$"""{"name":"Shop","type":"libSQL","host":"a","additionalFields":{"databaseUrl":"{{{url}}}"}}""");

        Assert.Equal(("shop.example.com", expected), (server!.Host, server.Tls));
    }

    [Theory]
    [InlineData("PostgreSQL", TlsMode.Prefer)]
    [InlineData("SQL Server", TlsMode.Require)]
    [InlineData("Oracle", TlsMode.Disable)]
    public void AMacsPreferredComesAsTheModeTheEngineOpens(string type, TlsMode expected)
    {
        var server = TableProCore.TeamCopyServer(
            $$$"""{"name":"Shop","type":"{{{type}}}","host":"a","sslConfig":{"mode":"Preferred"}}""");

        Assert.Equal(expected, server!.Tls);
    }

    [Fact]
    public void ASignInNoDriverHasComesWithItsCode()
    {
        var server = TableProCore.TeamCopyServer("""
            {"name":"Shop","type":"Kafka","host":"a","username":"app",
             "additionalFields":{"kafkaSecurityProtocol":"SASL_SSL","kafkaSaslMechanism":"SCRAM-SHA-512"}}
            """);

        Assert.Equal("config.kafka_scram_unsupported", server!.RefusedSignIn);
    }

    [Fact]
    public void FieldsTheCoreCannotReadOpenNothing() => Assert.Null(TableProCore.TeamCopyServer("[]"));
}
