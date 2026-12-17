namespace TablePro.App.Model.Tests;

public sealed class SupportPromptTests
{
    [Fact]
    public void OnlySomeoneWhoHasNotPaidSeesTheLinks()
    {
        Assert.True(SupportPrompt.Shows(hasPaid: false));
        Assert.False(SupportPrompt.Shows(hasPaid: true));
    }

    // A payer reads as not known until the account restores, so the links wait for it.
    [Fact]
    public void NoLinkShowsBeforeTheAccountRestores() => Assert.False(SupportPrompt.Shows(hasPaid: null));
}
