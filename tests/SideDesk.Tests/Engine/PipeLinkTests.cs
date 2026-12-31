using System.Collections.Concurrent;
using System.Diagnostics;
using System.IO.Pipes;
using System.Text;
using System.Text.Json.Nodes;
using SideDesk.Core.Engine;
using SideDesk.Engine.StandIn;

namespace SideDesk.Engine.Tests;

public sealed class PipeLinkTests : IDisposable
{
    private const int Long = 10_000;

    private readonly string name = $"sidedesk-link-{Guid.NewGuid():N}";
    private readonly ConcurrentQueue<int> asked = [];
    private readonly PipeStandIn engine;
    private readonly PipeLink link;
    private Action<int> before = _ => { };

    public PipeLinkTests()
    {
        engine = new(name, question =>
        {
            var n = question["n"]!.GetValue<int>();
            asked.Enqueue(n);
            before(n);
            return new() { ["n"] = n };
        });
        link = new(name);
    }

    public void Dispose()
    {
        link.Dispose();
        engine.Dispose();
    }

    private async Task<int> Ask(int n, int timeoutMs = Long) => (await link.CallAsync(new() { ["n"] = n }, timeoutMs))["n"]!.GetValue<int>();

    private async Task WaitUntilAsked(int n)
    {
        for (var start = Stopwatch.StartNew(); !asked.Contains(n); await Task.Delay(5))
            Assert.True(start.ElapsedMilliseconds < Long, $"{n} never arrived");
    }

    private NamedPipeServerStream Raw() => new(name, PipeDirection.InOut, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);

    [Fact]
    public async Task EachOfManyCallersGetsItsOwnAnswerInOrder()
    {
        engine.Start();
        before = n => Thread.Sleep(n % 3);
        var all = Enumerable.Range(0, 100).ToArray();
        Assert.Equal(all, await Task.WhenAll(all.Select(n => Ask(n))));
        Assert.Equal(all, asked);
    }

    [Fact]
    public async Task CallersOnManyThreadsGetTheirOwnAnswers()
    {
        engine.Start();
        await Parallel.ForAsync(0, 500, async (n, _) => Assert.Equal(n, await Ask(n)));
        Assert.Equal(500, asked.Distinct().Count());
    }

    [Fact]
    public async Task ALongAnswerArrivesWhole()
    {
        var picture = new string('é', 1_500_000);
        using var pictures = new PipeStandIn(name, _ => new() { ["jpeg"] = picture });
        pictures.Start();
        for (var n = 0; n < 3; n++)
            Assert.Equal(picture, (await link.CallAsync([], Long))["jpeg"]!.GetValue<string>());
    }

    [Fact]
    public async Task AFailureIsSaidInTheEnginesWordsAndTheConnectionStays()
    {
        engine.Start();
        before = n => _ = n == 1 ? throw new ArgumentException("x must be from 0 to 1439") : 0;
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() => Ask(1));
        Assert.Equal("x must be from 0 to 1439", error.Message);
        Assert.Equal(2, await Ask(2));
    }

    [Fact]
    public async Task ARestartBetweenQuestionsIsNotNoticed()
    {
        for (var n = 0; n < 20; n++)
        {
            engine.Start();
            Assert.Equal(n, await Ask(n));
            engine.Drop();
        }
        Assert.Equal(Enumerable.Range(0, 20), asked);
    }

    [Fact]
    public async Task WithoutAnEngineItFailsSoonAndWorksOnceThereIsOne()
    {
        var start = Stopwatch.StartNew();
        await Assert.ThrowsAsync<TimeoutException>(() => Ask(1));
        Assert.InRange(start.ElapsedMilliseconds, 0, 3000);
        engine.Start();
        Assert.Equal(2, await Ask(2));
        engine.Drop();
        await Assert.ThrowsAsync<TimeoutException>(() => Ask(3));
        Assert.Equal([1 + 1], asked);
    }

    [Fact]
    public async Task ALateAnswerIsNotTakenForThatOfTheNextQuestion()
    {
        engine.Start();
        using var late = new ManualResetEventSlim();
        before = n => _ = n == 1 && late.Wait(Long);
        await Assert.ThrowsAsync<TimeoutException>(() => Ask(1, 200));
        var next = Ask(2);
        late.Set();
        Assert.Equal(2, await next);
        Assert.Equal(3, await Ask(3));
    }

    [Fact]
    public async Task TheLimitCountsWhileOthersHaveTheirTurn()
    {
        engine.Start();
        using var go = new ManualResetEventSlim();
        before = n => _ = n == 1 && go.Wait(Long);
        var first = Ask(1);
        await WaitUntilAsked(1);
        await Assert.ThrowsAsync<TimeoutException>(() => Ask(2, 100));
        go.Set();
        Assert.Equal(1, await first);
        Assert.Equal(3, await Ask(3));
        Assert.Equal([1, 3], asked);
    }

    [Fact]
    public async Task AQuestionThatMayHaveArrivedIsNotRepeated()
    {
        engine.Start();
        Assert.Equal(1, await Ask(1));
        before = n =>
        {
            if (n != 2)
                return;
            engine.Drop();
            engine.Start();
        };
        await Assert.ThrowsAsync<IOException>(() => Ask(2));
        Assert.Equal(3, await Ask(3));
        Assert.Equal([1, 2, 3], asked);
    }

    [Fact]
    public async Task DisposeEndsTheCallsUnderWayAndThoseThatWait()
    {
        engine.Start();
        using var never = new ManualResetEventSlim();
        before = _ => never.Wait(Long);
        Task[] calls = [Ask(1), Ask(2), Ask(3)];
        await WaitUntilAsked(1);
        link.Dispose();
        foreach (var call in calls.Append(Ask(4)))
            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => call.WaitAsync(TimeSpan.FromSeconds(5)));
        never.Set();
        link.Dispose();
        Assert.Equal([1], asked);
    }

    [Fact]
    public async Task DisposeEndsACallThatIsConnecting()
    {
        var call = Ask(1);
        link.Dispose();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => call);
    }

    [Fact]
    public async Task DisposeClosesAnIdleConnection()
    {
        using var server = Raw();
        var call = Ask(1);
        await server.WaitForConnectionAsync();
        var question = new byte[100];
        Assert.Equal("{\"n\":1}\n", Encoding.UTF8.GetString(question, 0, await server.ReadAsync(question)));
        // In two parts, as a long one comes.
        await server.WriteAsync("{\"ok\":true,"u8.ToArray());
        await Task.Delay(50);
        await server.WriteAsync("\"n\":1}\n"u8.ToArray());
        Assert.Equal(1, await call);
        link.Dispose();
        Assert.Equal(0, await server.ReadAsync(question).AsTask().WaitAsync(TimeSpan.FromSeconds(5)));
    }

    [Theory]
    [InlineData("no JSON\n")]
    [InlineData("[]\n")]
    [InlineData("{\"ok\":true")]
    public async Task AnAnswerThatCannotBeReadBreaksTheConnection(string answer)
    {
        using (var server = Raw())
        {
            var call = Ask(1);
            await server.WaitForConnectionAsync();
            await server.ReadExactlyAsync(new byte[8]);
            await server.WriteAsync(Encoding.UTF8.GetBytes(answer));
            if (!answer.EndsWith('\n'))
                server.Dispose();
            await Assert.ThrowsAsync<IOException>(() => call);
        }
        engine.Start();
        Assert.Equal(2, await Ask(2));
    }
}
