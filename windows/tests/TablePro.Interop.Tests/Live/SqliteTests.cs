namespace TablePro.Interop.Tests.Live;

// In process, so it runs in every job, not only the live one.
public sealed class SqliteTests : SqlEngineTests
{
    protected override string CorpusFile => "sqlite";

    protected override Task<DatabaseSession> OpenAsync(TableProCore core, string directory, CancellationToken cancellationToken) =>
        core.OpenFileAsync(new FileOpenOptions(Path.Combine(directory, "live.sqlite"), Create: true), cancellationToken);

    protected override TableName Table(string name) => new(null, name);

    protected override string Qualified(string name) => $"\"{name}\"";

    protected override string CorpusTableSql(string table) => $"CREATE TABLE {table} (id integer PRIMARY KEY, label text NOT NULL)";

    protected override string PeopleTableSql(string table) =>
        $"CREATE TABLE {table} (id integer PRIMARY KEY, name text NOT NULL, note text)";
}
