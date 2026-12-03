namespace TablePro.Interop.Tests;

public sealed class FieldTrustTests
{
    [Theory]
    [InlineData("mongoHosts", true)]
    [InlineData("databaseUrl", true)]
    [InlineData("duckdbFilePath", true)]
    [InlineData("libsqlMode", false)]
    [InlineData("entraAccount", false)]
    [InlineData("duckdbToken", false)]
    [InlineData("zoneHint", false)]
    public void TheCoreSaysWhichDriverFieldsNameWhereAConnectionGoes(string key, bool names) =>
        Assert.Equal(names, TableProCore.FieldNamesDestination(key));
}
