namespace TablePro.App.Model;

// Antivirus, backup and indexing tools open a file for a moment, and Windows refuses to read, write or replace it
// meanwhile. The waits are those of the core's rename_over (core/crates/core/src/rename_over.rs), about 300 ms in all.
public static class HeldFile
{
    private const int AccessDenied = 5;
    private const int SharingViolation = 32;
    // What File.Replace gives for the old file and the new one; after the second the old file is already gone.
    private const int UnableToRemoveReplaced = 1175;
    private const int UnableToMoveReplacement = 1176;

    private static readonly int[] Waits = [10, 20, 40, 80, 160];

    // The step is not tried again once goesOn says no.
    public static T Retry<T>(Func<T> step, Func<bool>? goesOn = null)
    {
        ArgumentNullException.ThrowIfNull(step);
        foreach (var wait in Waits)
        {
            try
            {
                return step();
            }
            catch (Exception exception) when (IsHeld(exception))
            {
                Thread.Sleep(wait);
                if (goesOn?.Invoke() == false)
                {
                    throw;
                }
            }
        }

        return step();
    }

    public static void Retry(Action step, Func<bool>? goesOn = null)
    {
        ArgumentNullException.ThrowIfNull(step);
        _ = Retry(() =>
        {
            step();
            return true;
        }, goesOn);
    }

    private static bool IsHeld(Exception exception) =>
        OperatingSystem.IsWindows()
        && exception is IOException or UnauthorizedAccessException
        && (exception.HResult & 0xFFFF) is AccessDenied or SharingViolation or UnableToRemoveReplaced or UnableToMoveReplacement;
}
