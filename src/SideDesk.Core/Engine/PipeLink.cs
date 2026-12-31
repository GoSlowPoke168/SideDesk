using System.IO;
using System.IO.Pipes;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using SideDesk.Engine;

namespace SideDesk.Core.Engine;

/// <summary>One connection to an engine's pipe, made at the first question and again when the engine was restarted.</summary>
public sealed class PipeLink(string pipeName) : IDisposable
{
    private const int ConnectMs = 300;

    private readonly CancellationTokenSource closed = new();
    private readonly SemaphoreSlim turn = new(1);
    // Both belong to the caller whose turn it is. The buffer is kept, since pictures come many times a second.
    private NamedPipeClientStream? pipe;
    private byte[] buffer = new byte[1 << 16];

    /// <summary>Asks once those before it are done; the limit is for all of it. An InvalidOperationException has the engine's own words,
    /// a TimeoutException, IOException or OperationCanceledException means that no answer came.</summary>
    public async Task<JsonObject> CallAsync(JsonObject question, int timeoutMs)
    {
        var line = Encoding.UTF8.GetBytes(question.ToJsonString() + "\n");
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(closed.Token);
        limit.CancelAfter(timeoutMs);
        JsonObject answer;
        try
        {
            await turn.WaitAsync(limit.Token).ConfigureAwait(false);
            try
            {
                answer = await ExchangeAsync(line, limit.Token).ConfigureAwait(false);
            }
            finally
            {
                turn.Release();
            }
        }
        catch (OperationCanceledException e) when (!closed.IsCancellationRequested)
        {
            throw new TimeoutException("The desktop didn't answer in time.", e);
        }
        if (answer["ok"] is JsonValue ok && ok.TryGetValue(out bool isOk) && isOk)
            return answer;
        var error = answer["error"] is JsonValue value && value.TryGetValue(out string? text) ? text : null;
        throw new InvalidOperationException(error ?? "The desktop didn't say what went wrong.");
    }

    /// <summary>Ends every call that is under way. Doesn't wait for them.</summary>
    public void Dispose()
    {
        closed.Cancel();
        // The turn is never given back, so nobody uses the pipe any more.
        turn.WaitAsync().ContinueWith(_ => Drop(), TaskContinuationOptions.ExecuteSynchronously);
    }

    private async Task<JsonObject> ExchangeAsync(byte[] line, CancellationToken limit)
    {
        var isWhole = false;
        try
        {
            var connected = await SendAsync(line, limit).ConfigureAwait(false);
            var length = 0;
            do
            {
                if (length == buffer.Length)
                    Array.Resize(ref buffer, length * 2);
                var count = await connected.ReadAsync(buffer.AsMemory(length), limit).ConfigureAwait(false);
                if (count == 0)
                    throw new IOException("The desktop closed the connection.");
                length += count;
            }
            // Only one answer can be on its way, so its line break is the last byte.
            while (buffer[length - 1] != '\n');
            var answer = JsonNode.Parse(buffer.AsSpan(0, length)) as JsonObject ?? throw new JsonException("Not an object.");
            isWhole = true;
            return answer;
        }
        catch (JsonException e)
        {
            throw new IOException("The desktop's answer can't be read.", e);
        }
        finally
        {
            // A late answer goes with its connection.
            if (!isWhole)
                Drop();
        }
    }

    /// <summary>The connection on which the question went out.</summary>
    private async Task<NamedPipeClientStream> SendAsync(byte[] line, CancellationToken limit)
    {
        if (pipe is not null)
        {
            try
            {
                await pipe.WriteAsync(line, limit).ConfigureAwait(false);
                return pipe;
            }
            // The engine that was there is gone. Without the whole line it did nothing, so the question may go to the next one.
            catch (IOException)
            {
                Drop();
            }
        }
        pipe = OwnPipe.Client(pipeName, PipeOptions.Asynchronous);
        try
        {
            await pipe.ConnectAsync(ConnectMs, limit).ConfigureAwait(false);
            OwnPipe.Check(pipe);
        }
        catch (UnauthorizedAccessException e)
        {
            throw new IOException("The desktop's pipe belongs to somebody else.", e);
        }
        await pipe.WriteAsync(line, limit).ConfigureAwait(false);
        return pipe;
    }

    private void Drop()
    {
        pipe?.Dispose();
        pipe = null;
    }
}
