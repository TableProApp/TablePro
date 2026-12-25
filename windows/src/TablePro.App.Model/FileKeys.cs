using TablePro.Interop;

namespace TablePro.App.Model;

// Only opening a file tells that it is encrypted, so the error of a refused open is what asks for its key.
public static class FileKeys
{
    // Null for an error no key helps with.
    public static PromptPurpose.FileKey? Question(CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Code switch
        {
            "driver.file_key_required" => new PromptPurpose.FileKey(error.Path ?? string.Empty, PromptReason.NotStored),
            "driver.file_key_refused" => new PromptPurpose.FileKey(error.Path ?? string.Empty, PromptReason.Rejected),
            _ => null,
        };
    }
}
