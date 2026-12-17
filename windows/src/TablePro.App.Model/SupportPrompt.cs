namespace TablePro.App.Model;

// Support TablePro on the Connections page and in the workspace's title bar.
public static class SupportPrompt
{
    // Null until the account has restored, when someone who paid is not known yet and must not see the link flash.
    public static bool Shows(bool? hasPaid) => hasPaid is false;
}
