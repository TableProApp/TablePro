namespace TablePro.App.Model.Tests;

public sealed class StatementScriptTests
{
    [Fact]
    public void AStatementEndsWithASemicolonAndABlockWithASlashOnItsOwnLine() =>
        Assert.Equal(
            "ALTER TABLE t ADD (a NUMBER);\n\nBEGIN\n  NULL;\nEND;\n/",
            StatementScript.Of(["ALTER TABLE t ADD (a NUMBER)", "BEGIN\n  NULL;\nEND;"]));
}
