namespace TablePro.App.Model;

// Statements as a script the user reads and copies, as the core writes its own previews.
public static class StatementScript
{
    public static string Of(IEnumerable<string> statements) => string.Join("\n\n", statements.Select(Ended));

    // A PL/SQL block ends with its own semicolon, and only a line with a slash ends it in a script.
    public static string Ended(string statement)
    {
        ArgumentNullException.ThrowIfNull(statement);
        return statement.EndsWith(';') ? statement + "\n/" : statement + ";";
    }
}
