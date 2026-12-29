namespace TablePro.App.Model;

// Of several asked at once, only the first is; the others take no for an answer.
public sealed class OneQuestion
{
    private bool _asking;

    public async Task<bool> AskAsync(Func<Task<bool>> ask)
    {
        ArgumentNullException.ThrowIfNull(ask);
        if (_asking)
        {
            return false;
        }

        _asking = true;
        try
        {
            return await ask().ConfigureAwait(true);
        }
        finally
        {
            _asking = false;
        }
    }
}
