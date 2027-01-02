using TablePro.Interop;

namespace TablePro.App.Model;

// The highlight rules a table tab reads and keeps, scoped to one connection and database.
public interface ITableHighlights
{
    IReadOnlyList<HighlightRule> Recall(TableName table);

    // No rules forgets the table.
    void Remember(TableName table, IReadOnlyList<HighlightRule> rules);
}

// Each table's highlight rules on this device, per connection, database, schema and table, as macOS and Linux keep
// them, in the core's file (core ADR 0094). They stay off TablePro Sync, as the Mac's catalog keeps them.
public sealed class HighlightRuleMemory : ITableMemory, IDisposable
{
    private readonly HighlightRuleFile _file;

    public HighlightRuleMemory(HighlightRuleFile file)
    {
        ArgumentNullException.ThrowIfNull(file);
        _file = file;
    }

    public ITableHighlights For(string connection, string? database) => For(() => connection, database);

    public ITableHighlights For(Func<string> connection, string? database) => new Scope(this, connection, database);

    public IReadOnlyList<HighlightRule> Recall(string connection, string? database, TableName table)
    {
        ArgumentNullException.ThrowIfNull(table);
        return _file.Rules(ScopeOf(connection, database), table.Schema, table.Name);
    }

    public void Remember(string connection, string? database, TableName table, IReadOnlyList<HighlightRule> rules)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(rules);
        Write(() => _file.SetRules(ScopeOf(connection, database), table.Schema, table.Name, rules));
    }

    // A dropped table's rules go with it, so a table made again under its name starts plain.
    public void ForgetTable(string connection, string? database, TableName table) =>
        Remember(connection, database, table, []);

    // Every table of a dropped schema, or of a dropped database where the server's databases are its schemas.
    public void ForgetSchema(string connection, string? database, string schema)
    {
        ArgumentNullException.ThrowIfNull(schema);
        Write(() => _file.ForgetSchema(ScopeOf(connection, database), schema));
    }

    // Every table of a dropped database whose schemas are its own.
    public void ForgetDatabase(string connection, string database)
    {
        ArgumentNullException.ThrowIfNull(database);
        Write(() => _file.ForgetScopes(ScopeOf(connection, database)));
    }

    public IReadOnlyList<string> Connections() => TableMemoryKey.Connections(_file.Scopes());

    // Each connection's rules in every one of its databases.
    public bool ForgetConnections(IReadOnlyCollection<string> connections)
    {
        ArgumentNullException.ThrowIfNull(connections);
        var all = true;
        foreach (var connection in connections)
        {
            all &= Write(() => _file.ForgetScopes(TableMemoryKey.Part(connection) + "."));
        }

        return all;
    }

    public void CarryConnection(string before, string after, bool keep) =>
        Write(() => _file.CarryScopes(TableMemoryKey.Part(before) + ".", TableMemoryKey.Part(after) + ".", keep));

    public IReadOnlyList<string?> SchemasWithRules(string connection, string? database) =>
        _file.Schemas(ScopeOf(connection, database));

    public void Dispose() => _file.Dispose();

    // Escaped parts and a closing dot, so one database's scope is never the start of another's.
    private static string ScopeOf(string connection, string? database) =>
        TableMemoryKey.Part(connection) + "." + TableMemoryKey.Part(database) + ".";

    // A file another program holds keeps the rules in memory until the next change writes it.
    private static bool Write(Action write)
    {
        try
        {
            write();
            return true;
        }
        catch (TableProException)
        {
            return false;
        }
    }

    private sealed class Scope(HighlightRuleMemory memory, Func<string> connection, string? database) : ITableHighlights
    {
        public IReadOnlyList<HighlightRule> Recall(TableName table) => memory.Recall(connection(), database, table);

        public void Remember(TableName table, IReadOnlyList<HighlightRule> rules) =>
            memory.Remember(connection(), database, table, rules);
    }
}
