using System.IO;
using System.IO.Pipes;
using System.Text;
using System.Text.Json.Nodes;

namespace SideDesk.Engine.StandIn;

/// <summary>The engine's side of a pipe. What <paramref name="answer"/> throws is answered as a failure. It can be called by several
/// connections at once.</summary>
public sealed class PipeStandIn(string pipeName, Func<JsonObject, JsonObject> answer) : IDisposable
{
    private readonly Lock gate = new();
    private CancellationTokenSource? life;

    /// <summary>Clients can connect once this returns.</summary>
    public void Start()
    {
        lock (gate)
        {
            if (life is not null)
                return;
            life = new();
            _ = AcceptAsync(Open(life.Token), life.Token);
        }
    }

    /// <summary>Breaks all connections at once, also while an answer is being made.</summary>
    public void Drop()
    {
        lock (gate)
        {
            life?.Cancel();
            life = null;
        }
    }

    public void Dispose() => Drop();

    /// <summary>One more end of the pipe, which goes with this life. Null when that is over.</summary>
    private NamedPipeServerStream? Open(CancellationToken over)
    {
        lock (gate)
        {
            if (over.IsCancellationRequested)
                return null;
            var pipe = new NamedPipeServerStream(pipeName, PipeDirection.InOut, NamedPipeServerStream.MaxAllowedServerInstances,
                PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly, 1 << 16, 1 << 16);
            over.Register(() => Break(pipe));
            return pipe;
        }
    }

    /// <summary>Disposing alone would leave it open for a moment while a read is being started.</summary>
    private static void Break(NamedPipeServerStream pipe)
    {
        try
        {
            pipe.Disconnect();
        }
        catch (Exception e) when (e is IOException or InvalidOperationException)
        {
            // Nobody was connected.
        }
        pipe.Dispose();
    }

    private async Task AcceptAsync(NamedPipeServerStream? next, CancellationToken over)
    {
        while (next is { } pipe)
        {
            try
            {
                await pipe.WaitForConnectionAsync(over).ConfigureAwait(false);
                _ = Task.Run(() => ServeAsync(pipe, over), CancellationToken.None);
            }
            // Such as a client that left at once.
            catch (Exception e) when (IsEnd(e))
            {
                pipe.Dispose();
            }
            next = Open(over);
        }
    }

    private async Task ServeAsync(NamedPipeServerStream pipe, CancellationToken over)
    {
        using (pipe)
        {
            try
            {
                using var reader = new StreamReader(pipe);
                while (await reader.ReadLineAsync(over).ConfigureAwait(false) is { } line)
                    await pipe.WriteAsync(Encoding.UTF8.GetBytes(Answer(line).ToJsonString() + "\n"), over).ConfigureAwait(false);
            }
            catch (Exception e) when (IsEnd(e))
            {
            }
        }
    }

    private JsonObject Answer(string line)
    {
        try
        {
            var result = answer(JsonNode.Parse(line)!.AsObject());
            result["ok"] = true;
            return result;
        }
        catch (Exception e)
        {
            return new() { ["ok"] = false, ["error"] = e.Message };
        }
    }

    private static bool IsEnd(Exception e) => e is IOException or OperationCanceledException or ObjectDisposedException;
}
