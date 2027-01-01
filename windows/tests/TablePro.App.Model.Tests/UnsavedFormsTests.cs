namespace TablePro.App.Model.Tests;

public sealed class UnsavedFormsTests
{
    private readonly List<Form> _open = [];
    private readonly List<string> _asked = [];

    [Fact]
    public async Task AFormWithoutEditsIsNotAskedAbout()
    {
        Open("clean", edited: false);

        Assert.True(await UnsavedForms.ConfirmAsync(() => _open));
        Assert.Empty(_asked);
    }

    [Fact]
    public async Task EachFormWithEditsIsAskedAboutOnce()
    {
        Open("first", edited: true);
        Open("clean", edited: false);
        Open("second", edited: true);

        Assert.True(await UnsavedForms.ConfirmAsync(() => _open));
        Assert.Equal(["first", "second"], _asked);
    }

    [Fact]
    public async Task CancelStopsTheQuitAndAsksNoOtherForm()
    {
        Open("first", edited: true).Answer = false;
        Open("second", edited: true);

        Assert.False(await UnsavedForms.ConfirmAsync(() => _open));
        Assert.Equal(["first"], _asked);
        Assert.Equal(2, _open.Count);
    }

    [Fact]
    public async Task AFormEditedDuringAnothersQuestionIsAskedAboutToo()
    {
        var clean = Open("clean", edited: false);
        Open("edited", edited: true).During = () => clean.HasUnsavedEdits = true;

        Assert.True(await UnsavedForms.ConfirmAsync(() => _open));
        Assert.Equal(["edited", "clean"], _asked);
    }

    [Fact]
    public async Task AFormOpenedDuringTheQuestionIsAskedAboutToo()
    {
        Open("first", edited: true).During = () => Open("opened", edited: true);

        Assert.True(await UnsavedForms.ConfirmAsync(() => _open));
        Assert.Equal(["first", "opened"], _asked);
    }

    private Form Open(string name, bool edited)
    {
        var form = new Form(this, name) { HasUnsavedEdits = edited };
        _open.Add(form);
        return form;
    }

    private sealed class Form(UnsavedFormsTests test, string name) : IUnsavedForm
    {
        public bool HasUnsavedEdits { get; set; }

        public bool Answer { get; set; } = true;

        public Action? During { get; set; }

        public async Task<bool> ConfirmCloseAsync()
        {
            test._asked.Add(name);
            await Task.Yield();
            During?.Invoke();
            if (Answer)
            {
                test._open.Remove(this);
            }

            return Answer;
        }
    }
}
