namespace TablePro.App.Model;

// The Support TablePro links on the Connections page and under the object tree.
public static class SupportPrompt
{
    // Null until the account has restored, when someone who paid is not known yet and must not see the link flash.
    public static bool Shows(bool? hasPaid) => hasPaid is false;
}
