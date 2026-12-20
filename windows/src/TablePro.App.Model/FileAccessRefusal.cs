using TablePro.Interop;

namespace TablePro.App.Model;

public static class FileAccessRefusal
{
    private const string Code = "driver.file_access_off";

    // The connection kept the statement from a file outside its database, which the user can allow.
    public static bool Is(CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Code == Code || error.Codes.Contains(Code);
    }
}
