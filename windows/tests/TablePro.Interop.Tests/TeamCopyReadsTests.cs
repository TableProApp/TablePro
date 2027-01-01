namespace TablePro.Interop.Tests;

public sealed class TeamCopyReadsTests
{
    [Theory]
    [InlineData("/host", "\"db\"", true)]
    [InlineData("/sshProfileId", "\"x\"", false)]
    [InlineData("/sshConfig/privateKeyPath", "\"C:/id\"", false)]
    [InlineData("/sslConfig/mode", "\"Required\"", true)]
    [InlineData("/sslConfig/caCertificatePath", "\"C:/ca.pem\"", false)]
    [InlineData("/additionalFields/databaseUrl", "\"libsql://db.example.com\"", true)]
    [InlineData("/additionalFields/databaseUrl", "{\"value\":\"libsql://db.example.com\"}", false)]
    [InlineData("/additionalFields/zoneHint", "\"eu\"", false)]
    public void TheCoreSaysWhichMembersOfATeamsCopyAConnectionUses(string field, string json, bool uses) =>
        Assert.Equal(uses, TableProCore.TeamCopyReads(field, json));
}
