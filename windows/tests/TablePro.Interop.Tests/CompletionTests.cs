namespace TablePro.Interop.Tests;

public sealed class CompletionTests
{
    [Fact]
    public async Task ATablePlaceOffersTheFilesTablesQuotedWhereABareNameWouldNotRead()
    {
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE \"Order Items\" (id INTEGER, quantity INTEGER)");
        var cancellationToken = TestContext.Current.CancellationToken;
        // The catalog was read when the file opened, before the table was made.
        await database.Session.RefreshObjectsAsync(ObjectScope.DefaultSchema, cancellationToken);
        const string Text = "SELECT * FROM pe";

        using var completion = await database.Session.CompleteAsync(
            Text, Text.Length, asked: false, cancellationToken: cancellationToken);

        Assert.NotNull(completion);
        Assert.Equal((14, "pe"), (completion.WordStart, completion.Word));
        var first = completion.Rank("pe", 10).Items[0];
        Assert.Equal(("people", CompletionKind.Table), (first.Label, first.Kind));
        Assert.Equal<MatchedSpan>([new MatchedSpan(0, 2)], first.Matched);
        var quoted = Assert.Single(completion.Rank("ord", 10).Items, item => item.Label == "Order Items");
        Assert.Equal("\"Order Items\"", quoted.InsertText);
    }

    [Fact]
    public async Task AnAliasDotOffersItsTablesColumnsInTheTablesOrder()
    {
        await using var database = await SqliteDatabase.CreateAsync();
        var cancellationToken = TestContext.Current.CancellationToken;
        await database.Session.RefreshObjectsAsync(ObjectScope.DefaultSchema, cancellationToken);

        using var completion = await database.Session.CompleteAsync(
            "SELECT p. FROM people p", "SELECT p.".Length, asked: false, cancellationToken: cancellationToken);

        Assert.NotNull(completion);
        var page = completion.Rank(string.Empty, 50);
        Assert.Equal<string>(["id", "name", "note"], page.Items.Select(item => item.Label));
        Assert.All(page.Items, item => Assert.Equal(CompletionKind.Column, item.Kind));
        Assert.Equal("people", page.Items[0].Table?.Name);
        Assert.False(string.IsNullOrEmpty(page.Items[0].DataType));
    }

    [Fact]
    public async Task AKeywordFollowsTheCaseTypedAndOpensOnlyWhenAskedWithNothingTyped()
    {
        await using var database = await SqliteDatabase.CreateAsync();
        var cancellationToken = TestContext.Current.CancellationToken;
        await database.Session.RefreshObjectsAsync(ObjectScope.DefaultSchema, cancellationToken);

        var unasked = await database.Session.CompleteAsync(
            "SELECT ", 7, asked: false, cancellationToken: cancellationToken);
        using var asked = await database.Session.CompleteAsync(
            "SELECT ", 7, asked: true, cancellationToken: cancellationToken);
        var inString = await database.Session.CompleteAsync(
            "SELECT 'pe", 10, asked: true, cancellationToken: cancellationToken);

        Assert.Null(unasked);
        Assert.Null(inString);
        Assert.NotNull(asked);
        Assert.Equal("select", asked.Rank("sele", 1).Items[0].InsertText);
        Assert.Equal("SELECT", asked.Rank("SELE", 1).Items[0].InsertText);
        var page = asked.Rank(string.Empty, 1000);
        Assert.Contains(page.Items, item => item.Label == "people" && item.Kind == CompletionKind.Table);
        Assert.True(page.Total >= page.Items.Count);
    }

    [Fact]
    public async Task ADecomposedNameReplacesItsWholePrefix()
    {
        await using var database = await SqliteDatabase.CreateAsync();
        await database.ExecuteAsync("CREATE TABLE \"cafés\" (id INTEGER)");
        var cancellationToken = TestContext.Current.CancellationToken;
        await database.Session.RefreshObjectsAsync(ObjectScope.DefaultSchema, cancellationToken);
        const string Text = "SELECT * FROM café";

        using var completion = await database.Session.CompleteAsync(
            Text, Text.Length, asked: true, cancellationToken: cancellationToken);

        Assert.NotNull(completion);
        Assert.Equal((14, "café"), (completion.WordStart, completion.Word));
        Assert.Equal("cafés", Assert.Single(completion.Rank(completion.Word, 10).Items).Label);
    }

    [Fact]
    public async Task AKeywordAndTheBuiltInsAreOfferedWhereAStatementCanGoAndNowhereElse()
    {
        var directory = Directory.CreateTempSubdirectory("tablepro-snippets-").FullName;
        var cancellationToken = TestContext.Current.CancellationToken;
        using var core = TableProCore.Create(new HostConfiguration("test", directory), new MemorySecretStore());
        await using var session = await core.OpenFileAsync(
            new FileOpenOptions(Path.Combine(directory, "app.sqlite"), Create: true), cancellationToken);
        using var database = await core.OpenSavedQueryDatabaseAsync(cancellationToken);
        using var queries = database.OpenSavedQueries();
        const string Template = "SELECT COUNT(*) FROM ${1:people};";
        var own = await queries.SaveAsync(session.Id, "app", "Count rows", Template, replace: false);
        var other = await queries.SaveAsync(Guid.NewGuid(), "other", "Elsewhere", "SELECT 2", replace: false);
        await queries.SetKeywordAsync(own!.Value, "cnt");
        await queries.SetKeywordAsync(other!.Value, "oth");

        using var statement = await session.CompleteAsync(
            "SELECT 1; cnt", "SELECT 1; cnt".Length, asked: false, savedQueries: queries, cancellationToken: cancellationToken);
        using var table = await session.CompleteAsync(
            "SELECT * FROM cnt", "SELECT * FROM cnt".Length, asked: false, savedQueries: queries, cancellationToken: cancellationToken);

        Assert.NotNull(statement);
        Assert.NotNull(table);
        var keyword = statement.Rank("cnt", 1).Items[0];
        Assert.Equal(("cnt", CompletionKind.Snippet, Template), (keyword.Label, keyword.Kind, keyword.InsertText));
        Assert.Equal("Count rows", keyword.SnippetName);
        Assert.DoesNotContain(statement.Rank("oth", 10).Items, item => item.Label == "oth");
        var insert = statement.Rank("ins", 1).Items[0];
        Assert.Equal(("ins", CompletionKind.Snippet), (insert.Label, insert.Kind));
        Assert.Equal("INSERT INTO … VALUES", insert.SnippetName);
        Assert.StartsWith("INSERT INTO ${1:table_name}", insert.InsertText, StringComparison.Ordinal);
        Assert.DoesNotContain(table.Rank(string.Empty, 1000).Items, item => item.Kind == CompletionKind.Snippet);
    }

    [Fact]
    public void ASnippetReadsItsFieldsMirrorsAndFinalStopInUtf16Units()
    {
        var read = SqlSnippet.Read("SELECT '😀', ${1:id} FROM t WHERE ${1} > 0 ORDER BY 1 ${2|ASC,DESC|}${0}");

        Assert.Equal("SELECT '😀', id FROM t WHERE id > 0 ORDER BY 1 ASC", read.Text);
        Assert.Equal(2, read.Fields.Count);
        Assert.Equal<Range>([new Range(13, 15), new Range(29, 31)], read.Fields[0].Ranges);
        Assert.Equal<string>(["ASC", "DESC"], read.Fields[1].Choices);
        Assert.Equal(new Range(read.Text.Length, read.Text.Length), read.Final);
    }

    [Theory]
    [InlineData("SELECT * FROM ;; WHERE 1", "SELECT * FROM  WHERE 1", 14)]
    [InlineData("SELECT NOW()", "SELECT NOW()", 11)]
    [InlineData("SELECT $1, $$x$$", "SELECT $1, $$x$$", 16)]
    public void TextWithNoFieldGoesInAsWrittenWithItsCaret(string template, string text, int caret)
    {
        var read = SqlSnippet.Read(template);

        Assert.Equal(text, read.Text);
        Assert.Empty(read.Fields);
        Assert.Equal(new Range(caret, caret), read.Final);
    }

    [Fact]
    public void AFormatReflowsAStatementAndKeepsTheCaretInUtf16Units()
    {
        const string Text = "select '😀' as a, b from t where a = 1";

        var formatted = SqlFormatter.Format(SqlGrammar.Sqlite, Text, Text.IndexOf("b from", StringComparison.Ordinal));

        Assert.Contains('\n', formatted.Text);
        Assert.StartsWith("b", formatted.Text[formatted.Caret..], StringComparison.Ordinal);
        Assert.Equal(Text.Where(c => !char.IsWhiteSpace(c)), formatted.Text.Where(c => !char.IsWhiteSpace(c)));
    }

    [Fact]
    public void AStatementTheFormatterWouldChangeIsKeptAsTyped()
    {
        const string Text = "SET @x += 1";

        Assert.Equal(new FormattedSql(Text, 3), SqlFormatter.Format(SqlGrammar.MsSql, Text, 3));
    }

    [Theory]
    [InlineData("-- select a,b from t", 3)]
    [InlineData("select 'select a,b from t'", 8)]
    [InlineData("/* select a,b from t */", 3)]
    public void ASelectionInsideACommentOrStringKeepsItsMeaning(string text, int start)
    {
        const string Selected = "select a,b from t";

        Assert.Equal(Selected, SqlFormatter.FormatSelection(SqlGrammar.Sqlite, text, start, start + Selected.Length));
    }

    [Fact]
    public void ASelectedStatementIsReflowedWithoutItsNeighbours()
    {
        const string Selected = "select a,b from t";
        const string Before = "select '😀'; ";

        var result = SqlFormatter.FormatSelection(
            SqlGrammar.Sqlite, Before + Selected + "; select 2", Before.Length, Before.Length + Selected.Length);

        Assert.Contains('\n', result);
        Assert.Equal(Selected.Where(c => !char.IsWhiteSpace(c)), result.Where(c => !char.IsWhiteSpace(c)));
    }
}
