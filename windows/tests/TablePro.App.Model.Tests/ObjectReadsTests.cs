namespace TablePro.App.Model.Tests;

public sealed class ObjectReadsTests
{
    [Fact]
    public void ItReadsUntilEveryReadEnds()
    {
        var reads = new ObjectReads();
        var tree = reads.Begin();
        var schema = reads.Begin();

        tree.Dispose();
        tree.Dispose();
        Assert.True(reads.IsReading);

        schema.Dispose();
        Assert.False(reads.IsReading);
    }

    [Fact]
    public void ADatabaseIsEmptyOnlyOnceItsTreeWasRead()
    {
        var reads = new ObjectReads();
        using (reads.Begin())
        {
            Assert.False(reads.IsEmpty);
        }

        reads.TreeRead(isEmpty: true);
        Assert.True(reads.IsEmpty);

        reads.TreeRead(isEmpty: false);
        Assert.False(reads.IsEmpty);
    }

    [Fact]
    public void ARefreshThatFailedDoesNotCallTheDatabaseEmpty()
    {
        var reads = new ObjectReads();
        reads.TreeRead(isEmpty: true);

        reads.Fail(Failure(ObjectReadKind.Tree));

        Assert.False(reads.IsEmpty);
        Assert.Equal(ObjectReadKind.Tree, reads.Failure?.Kind);
    }

    [Fact]
    public void AFailureStaysWhileItIsReadAgainAndGoesWithTheAnswer()
    {
        var reads = new ObjectReads();
        reads.Fail(Failure(ObjectReadKind.Schema, "sales"));

        using (reads.Begin())
        {
            Assert.Equal("sales", reads.Failure?.Schema);
        }

        reads.Succeed(ObjectReadKind.Schema, "hr");
        Assert.Equal("sales", reads.Failure?.Schema);

        reads.Succeed(ObjectReadKind.Schema, "sales");
        Assert.Null(reads.Failure);
    }

    [Fact]
    public void TheNewestFailureShowsAndTheOneUnderItComesBack()
    {
        var reads = new ObjectReads();
        reads.Fail(Failure(ObjectReadKind.Tree));
        reads.Fail(Failure(ObjectReadKind.Databases));
        Assert.Equal(ObjectReadKind.Databases, reads.Failure?.Kind);

        reads.Dismiss();
        Assert.Equal(ObjectReadKind.Tree, reads.Failure?.Kind);

        reads.Dismiss();
        reads.Dismiss();
        Assert.Null(reads.Failure);
    }

    [Fact]
    public void ANewTreeSettlesEveryFailureButTheFilters()
    {
        var reads = new ObjectReads();
        reads.Fail(Failure(ObjectReadKind.Filter));
        reads.Fail(Failure(ObjectReadKind.Schema, "sales"));
        reads.Fail(Failure(ObjectReadKind.Tree));

        reads.TreeRead(isEmpty: false);

        Assert.Equal(ObjectReadKind.Filter, reads.Failure?.Kind);
    }

    [Fact]
    public void AReadThatOutlastsItsSessionSaysNothing()
    {
        var reads = new ObjectReads();
        var old = reads.Begin();
        reads.TreeRead(isEmpty: true);
        reads.Fail(Failure(ObjectReadKind.Databases));

        reads.Reset();
        Assert.False(reads.IsReading);
        Assert.False(reads.IsEmpty);
        Assert.Null(reads.Failure);

        using var next = reads.Begin();
        old.Dispose();
        Assert.True(reads.IsReading);
    }

    [Fact]
    public void EachChangeIsRaisedOnce()
    {
        var reads = new ObjectReads();
        var changes = 0;
        reads.Changed += (_, _) => changes++;

        var read = reads.Begin();
        read.Dispose();
        read.Dispose();
        reads.Succeed(ObjectReadKind.Tree);
        reads.Dismiss();

        Assert.Equal(2, changes);
    }

    private static ObjectReadFailure Failure(ObjectReadKind kind, string? schema = null) =>
        new(kind, schema, "refused", () => Task.CompletedTask);
}
