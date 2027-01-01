namespace TablePro.App.Model;

// A window besides the tabs' own whose edits a quit would lose.
public interface IUnsavedForm
{
    bool HasUnsavedEdits { get; }

    // True once the form has closed, its edits saved or given up; false keeps it and the app open.
    Task<bool> ConfirmCloseAsync();
}

public static class UnsavedForms
{
    // Read again after each answer, since another form can be edited or opened during the question.
    public static async Task<bool> ConfirmAsync(Func<IEnumerable<IUnsavedForm>> open)
    {
        ArgumentNullException.ThrowIfNull(open);
        while (open().FirstOrDefault(form => form.HasUnsavedEdits) is { } form)
        {
            if (!await form.ConfirmCloseAsync().ConfigureAwait(true))
            {
                return false;
            }
        }

        return true;
    }
}
