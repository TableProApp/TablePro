using TablePro.Editor;
using TablePro.Interop;

namespace TablePro.App.Services;

// A query tab completes from its connection's catalog, the reads the object tree shares, in the database it runs in,
// and offers the built-in snippets and the saved queries' keywords where a statement can go.
internal sealed class SessionCompletion(
    DatabaseSession session,
    Func<string?> database,
    Func<Task<SavedQueries?>> savedQueries) : ICompletionSource
{
    public async Task<SqlCompletion?> CompleteAsync(string text, int caret, bool asked, CancellationToken cancellationToken)
    {
        var inDatabase = database();
        var queries = await savedQueries().ConfigureAwait(true);
        return await session.CompleteAsync(text, caret, asked, inDatabase, queries, cancellationToken).ConfigureAwait(true);
    }
}
