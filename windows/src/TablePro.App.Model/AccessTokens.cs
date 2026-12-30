using TablePro.Interop;

namespace TablePro.App.Model;

public static class AccessTokens
{
    // An expired token is refused each time it is sent, so only another one helps. One that is empty or no token at all
    // is what a sign-in changed on another device leaves behind.
    public static bool NeedsAnother(CoreError error)
    {
        ArgumentNullException.ThrowIfNull(error);
        return error.Code is "driver.access_token_refused"
            or "config.access_token_missing"
            or "config.access_token_invalid";
    }
}
