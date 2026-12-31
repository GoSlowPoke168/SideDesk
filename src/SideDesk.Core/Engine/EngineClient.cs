using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using SideDesk.Engine;

[assembly: InternalsVisibleTo("SideDesk.Tests")]

namespace SideDesk.Core.Engine;

/// <summary>The app's side of the engine: follows its state and carries out what the user asks.</summary>
public sealed class EngineClient : IEngine
{
    const int PollMs = 400, LookTimeoutMs = 3000;
    // A click can wait for a program that is starting on the same screen, which takes up to 15 s.
    const int ActTimeoutMs = 30_000;
    // How long the engine may be silent while on (a reconnect) before that counts as a failure.
    const int SilenceMs = 5000, StartMs = 200_000;
    const int MaxText = 500, MostNotches = 100;

    readonly IEngineHost _host;
    readonly string _pipeName, _system, _title, _desktops;
    readonly bool _linux;
    readonly PipeLink _looks, _acts;
    readonly string _viewer = Guid.NewGuid().ToString("N");
    readonly CancellationTokenSource _closing = new();
    readonly SemaphoreSlim _pollNow = new(0), _power = new(1, 1);
    readonly Task _polling, _acting;
    volatile DesktopSnapshot _current = DesktopSnapshot.Off;

    // What the polls have seen so far, and what the user asked for.
    readonly object _gate = new();
    bool _turningOn, _turnedOff, _started, _answered;
    long? _silentSince;
    string? _failure;
    Dictionary<string, string> _names = [];
    readonly HashSet<nint> _viewers = [];
    nint _viewedWindow;

    sealed record Work(string Key, UserInput? Input, JsonObject? Request = null, TaskCompletionSource<JsonObject>? Done = null);
    readonly LinkedList<Work> _queue = new();
    readonly SemaphoreSlim _queued = new(0);
    readonly HashSet<string> _held = [];

    public EngineClient(string engineDir) : this(new EngineHost(engineDir), new EngineLink().WindowsPipe) { }

    /// <param name="system">The <see cref="DeskSystem"/> whose desktops the engine shows, and its title for the words to the user.</param>
    internal EngineClient(IEngineHost host, string pipeName, string system = DeskSystem.Windows, string title = "Windows")
    {
        (_system, _title, _linux) = (system, title, system != DeskSystem.Windows);
        _desktops = _linux ? AgentWords.Short(title) : "the Windows desktops";
        _host = host;
        _pipeName = pipeName;
        _looks = new PipeLink(pipeName);
        _acts = new PipeLink(pipeName);
        _polling = Task.Run(PollLoop);
        _acting = Task.Run(ActLoop);
    }

    public DesktopSnapshot Current => _current;
    public event Action<DesktopSnapshot>? Changed;
    public event Action<string, PointerShape>? PointerChanged;

    /// <summary>The user opened an app on a screen, or without an app a new screen, and whether that one is full.</summary>
    internal event Action<string, AppChoice?, bool>? Opened;

    /// <summary>Done once the state is one that was looked up after this call. Before the first time it is Off, whatever the engine does.</summary>
    internal Task LookAgain() => _next.Task;
    volatile TaskCompletionSource _next = new(TaskCreationOptions.RunContinuationsAsynchronously);

    void SeeShape(string key, JsonObject answer)
    {
        if ((string?)answer["shape"] is { } name) PointerChanged?.Invoke(key, Enum.TryParse<PointerShape>(name, out var shape) ? shape : PointerShape.Arrow);
    }

    string Sentence(string words) { var text = words.Replace("{0}", _desktops); return char.ToUpperInvariant(text[0]) + text[1..]; }

    // ---- state ----

    async Task PollLoop()
    {
        while (!_closing.IsCancellationRequested)
        {
            var looked = _next;
            _next = new(TaskCreationOptions.RunContinuationsAsynchronously);
            try { await PollAsync().ConfigureAwait(false); }
            catch (Exception ex) { System.Diagnostics.Debug.WriteLine(ex); }
            looked.TrySetResult();
            try { await _pollNow.WaitAsync(PollMs, _closing.Token).ConfigureAwait(false); }
            catch (OperationCanceledException) { return; }
        }
    }

    async Task PollAsync()
    {
        var host = _host.Read();
        JsonArray? layers = null;
        if (host is { Alive: true, State: "logged-in" or "connected" })
        {
            try { layers = (await _looks.CallAsync(new JsonObject { ["op"] = "workplace.layers" }, LookTimeoutMs).ConfigureAwait(false))["layers"] as JsonArray; }
            catch (Exception ex) when (ex is IOException or TimeoutException or OperationCanceledException or InvalidOperationException or UnauthorizedAccessException) { }
        }

        foreach (var layer in layers?.OfType<JsonObject>() ?? []) SeeShape((string)layer["key"]!, layer);

        DesktopSnapshot next;
        lock (_gate)
        {
            next = Describe(host, layers);
            RenewViews(host.Alive ? host.Window : 0);
        }
        var before = _current;
        if (next.State == before.State && next.Error == before.Error && next.SourceWindow == before.SourceWindow && next.Agents.SequenceEqual(before.Agents)) return;
        _current = next;
        Changed?.Invoke(next);
    }

    DesktopSnapshot Describe(HostReport host, JsonArray? layers)
    {
        static DesktopSnapshot Plain(DesktopState state, string? error = null) => new(state, error, 0, []);

        if (host is { Alive: true, State: "credentials" }) { _started = true; return Plain(DesktopState.WaitingForPassword); }
        if (_turnedOff && (layers is null || _power.CurrentCount == 0))
        {
            if (!host.Alive) { _started = false; _turnedOff = _power.CurrentCount == 0; }
            return DesktopSnapshot.Off;
        }
        if (layers is not null)
        {
            _started = _answered = true;
            _turnedOff = false;
            _silentSince = null;
            _failure = null;
            var list = layers.OfType<JsonObject>().ToList();
            _names = AgentWords.Names(list.Select(l => ((string)l["key"]!, (bool?)l["own"] == true ? AgentWords.OwnName(_title, (string)l["key"]!) : (string?)l["label"] ?? "")).ToList(), _names, _linux ? _title : null);
            return new DesktopSnapshot(DesktopState.On, null, host.Window, list.Select(l => AgentWords.View(l, _names[(string)l["key"]!], _viewer, _system, _title)).ToList());
        }

        if (_turningOn) { _started |= host.Alive; return Plain(DesktopState.Starting); }
        if (host.Alive && host.State is not ("error" or "disconnected" or "stopped"))
        {
            if (_failure is not null) return Plain(DesktopState.Failed, _failure);
            _started = true;
            var silent = Environment.TickCount64 - (_silentSince ??= Environment.TickCount64);
            if (!_answered && silent < StartMs) return Plain(DesktopState.Starting);
            if (_answered && silent < SilenceMs) return _current;
            _failure = Sentence("{0} stopped answering.");
            return Plain(DesktopState.Failed, _failure);
        }

        // Nothing is running. It is a failure only when it was running, or was meant to, while we watched.
        if (_started)
        {
            var cancelled = host.Problem == "cancelled";
            _failure = host.State == "stopped" || cancelled ? null : (_linux ? host.Detail : EngineFailure.Words(host, _answered)) ?? _failure ?? Sentence("{0} could not start.");
            _started = _answered = false;
        }
        if (!_host.SettingEnabled) { _failure = null; return Plain(DesktopState.SettingDisabled); }
        return _failure is null ? DesktopSnapshot.Off : Plain(DesktopState.Failed, _failure);
    }

    public async Task TurnOnAsync(CancellationToken cancel = default)
    {
        var work = Task.Run(async () =>
        {
            await _power.WaitAsync().ConfigureAwait(false);
            try
            {
                lock (_gate) { _turningOn = true; _turnedOff = _answered = false; _failure = null; _silentSince = null; }
                _pollNow.Release();
                await _host.TurnOnAsync().ConfigureAwait(false);
                lock (_gate) _turningOn = false;
            }
            catch (Exception ex)
            {
                lock (_gate)
                {
                    _turningOn = false;
                    _started = true;
                    _failure = _linux && ex is InvalidOperationException ? ex.Message : Sentence("{0} could not start.");
                }
            }
            finally { _power.Release(); }
            _pollNow.Release();
        }, CancellationToken.None);
        await work.WaitAsync(cancel).ConfigureAwait(false);
    }

    public Task TurnOffAsync() => Task.Run(async () =>
    {
        await _power.WaitAsync().ConfigureAwait(false);
        try
        {
            lock (_gate) { _turnedOff = true; _answered = false; _failure = null; }
            _pollNow.Release();
            await _host.TurnOffAsync().ConfigureAwait(false);
        }
        catch (Exception ex) { System.Diagnostics.Debug.WriteLine(ex); }           // still on: the next poll shows it
        finally { _power.Release(); }
        _pollNow.Release();
    });

    // ---- watching ----

    public void SetViewing(nint viewerWindow, bool viewing)
    {
        lock (_gate)
        {
            if (viewing ? !_viewers.Add(viewerWindow) : !_viewers.Remove(viewerWindow)) return;
            if (_viewedWindow != 0) _host.SetViewing(_viewedWindow, viewerWindow, viewing);
        }
    }

    /// <summary>A host that has started since knows nothing of who is watching.</summary>
    void RenewViews(nint window)
    {
        if (window == _viewedWindow) return;
        _viewedWindow = window;
        if (window != 0) foreach (var viewer in _viewers) _host.SetViewing(window, viewer, true);
    }

    public async Task<IReadOnlyList<HistoryEntry>> HistoryAsync(string key, int count = 40)
    {
        var name = _current.Agents.FirstOrDefault(a => a.Key == key)?.Name ?? "The agent";
        // Some lines are left out, so ask for all the engine keeps.
        var answer = await TryLook(new JsonObject { ["op"] = "workplace.activity", ["layer"] = key, ["count"] = 120 }).ConfigureAwait(false);
        return answer?["activity"] is JsonArray activity ? AgentWords.History(activity, name, count) : throw new IOException(Sentence("{0} did not answer."));
    }

    public async Task<IReadOnlyList<OpenWindow>?> WindowsAsync(string key)
    {
        var answer = await TryLook(new JsonObject { ["op"] = "workplace.windows", ["layer"] = key }).ConfigureAwait(false);
        return (answer?["windows"] as JsonArray)?.OfType<JsonObject>().Select(w => new OpenWindow((long)w["hwnd"]!, (string)w["title"]!, (string?)w["program"])).ToList();
    }

    public async Task<byte[]?> StillJpegAsync(string key, int? width = null)
    {
        var answer = await TryLook(new JsonObject { ["op"] = "workplace.frame", ["layer"] = key, ["width"] = width, ["quality"] = 80 }).ConfigureAwait(false);
        return answer?["jpeg"]?.GetValue<JsonElement>().GetBytesFromBase64();
    }

    async Task<JsonObject?> TryLook(JsonObject question)
    {
        try { return await _looks.CallAsync(question, LookTimeoutMs).ConfigureAwait(false); }
        catch (Exception ex) when (ex is IOException or TimeoutException or OperationCanceledException or InvalidOperationException or UnauthorizedAccessException) { return null; }
    }

    // ---- opening apps, and the user's own screen ----

    public Task<string?> OpenAppAsync(string name, AppStart app, string? key = null)
    {
        var request = new JsonObject { ["command"] = app.Command, ["args"] = app.Args, ["cwd"] = app.Folder };
        if (key is not null) request["layer"] = key;
        return Said();
        async Task<string?> Said()
        {
            var answer = await OpenAsync(name, request).ConfigureAwait(false);
            if (answer["note"] is not null) return $"{name} started, but closed again before a window came.";
            var icon = !_linux && (Path.IsPathRooted(app.Command) || app.Command.StartsWith("shell:AppsFolder", StringComparison.OrdinalIgnoreCase)) ? app.Command : "";
            if ((string?)answer["layer"] is { } layer) Opened?.Invoke(layer, new AppChoice(name, icon, app), false);
            return null;
        }
    }

    public async Task<string> NewOwnAsync(bool full = false)
    {
        var key = (string)(await OpenAsync("a new desktop", new JsonObject { ["new"] = true, ["full"] = full }).ConfigureAwait(false))["layer"]!;
        Opened?.Invoke(key, null, full);
        return key;
    }

    async Task<JsonObject> OpenAsync(string name, JsonObject request)
    {
        (request["op"], request["viewer"]) = ("workplace.open", _viewer);
        // A connection of its own: a start can take 15 s, and clicks elsewhere must not wait for it.
        using var link = new PipeLink(_pipeName);
        try { return await link.CallAsync(request, ActTimeoutMs).ConfigureAwait(false); }
        catch (InvalidOperationException ex)
        {
            throw new InvalidOperationException(ex.Message.Contains("error 740") ? $"{name} needs administrator rights, so it can't open on {_desktops}."
                : ex.Message.Contains("another window") ? "Another SideDesk window has control of this desktop."
                : ex.Message.Contains("are in use") ? $"There's no room for another desktop on {AgentWords.Short(_title)}. Close one or stop an agent first." : _linux ? ex.Message : Sentence($"{name} couldn't be opened."));
        }
        catch (Exception ex) when (ex is IOException or TimeoutException or OperationCanceledException or UnauthorizedAccessException) { throw new InvalidOperationException(Sentence($"{{0}} didn't answer, so {name} may not have opened.")); }
        finally { if (!_closing.IsCancellationRequested) _pollNow.Release(); }
    }

    public async Task CloseAsync(string key)
    {
        using var link = new PipeLink(_pipeName);
        try { await link.CallAsync(new JsonObject { ["op"] = "workplace.close", ["layer"] = key }, ActTimeoutMs).ConfigureAwait(false); }
        // Its agent has just closed it itself.
        catch (InvalidOperationException e) when (e.Message.StartsWith("there is no desktop")) { }
        if (!_closing.IsCancellationRequested) _pollNow.Release();
    }

    // ---- control and input, in the order given ----

    public async Task<bool> TakeOverAsync(string key)
    {
        lock (_queue) _held.Add(key);
        var answer = await Control(key, "take").ConfigureAwait(false);
        return (bool?)answer?["taken"] == true;
    }

    public async Task HandBackAsync(string key)
    {
        // Sent after the input still waiting, so that a last click is not lost. The agent stays held until then.
        await Control(key, "release").ConfigureAwait(false);
        lock (_queue) _held.Remove(key);
    }

    public Task DismissHelpAsync(string key) => Control(key, "dismiss");

    JsonObject ControlRequest(string key, string action) => new() { ["op"] = "workplace.control", ["layer"] = key, ["viewer"] = _viewer, ["action"] = action };

    async Task<JsonObject?> Control(string key, string action)
    {
        var done = new TaskCompletionSource<JsonObject>(TaskCreationOptions.RunContinuationsAsynchronously);
        Enqueue(new Work(key, null, ControlRequest(key, action), done));
        try { return await done.Task.ConfigureAwait(false); }
        catch (Exception ex) when (ex is IOException or TimeoutException or OperationCanceledException or InvalidOperationException or UnauthorizedAccessException) { return null; }
        finally { if (!_closing.IsCancellationRequested) _pollNow.Release(); }
    }

    public void Send(string key, UserInput input) => Enqueue(new Work(key, input));

    void Enqueue(Work work)
    {
        lock (_queue)
        {
            if (_closing.IsCancellationRequested) { work.Done?.TrySetCanceled(); return; }
            // Only the newest of several waiting moves matters, and waiting wheel turns add up; nothing overtakes a click between them.
            if (_queue.Last is { } last && last.Value.Key == work.Key)
            {
                if (last.Value.Input is UserInput.Move && work.Input is UserInput.Move) { last.Value = work; return; }
                if (last.Value.Input is UserInput.Key held && work.Input is UserInput.Key { IsRepeat: true } again && held.Keys == again.Keys) return;
                if (last.Value.Input is UserInput.Text ahead && work.Input is UserInput.Text more) { last.Value = work with { Input = new UserInput.Text(ahead.Value + more.Value) }; return; }
                if (last.Value.Input is UserInput.Wheel a && work.Input is UserInput.Wheel b && (a.Direction, a.Modifiers) == (b.Direction, b.Modifiers)) { last.Value = work with { Input = b with { Amount = Math.Min(a.Amount + b.Amount, MostNotches) } }; return; }
            }
            _queue.AddLast(work);
        }
        _queued.Release();
    }

    async Task ActLoop()
    {
        while (true)
        {
            try { await _queued.WaitAsync(_closing.Token).ConfigureAwait(false); }
            catch (OperationCanceledException) { return; }
            Work work;
            lock (_queue)
            {
                if (_queue.First is not { } first) continue;
                work = first.Value;
                _queue.RemoveFirst();
            }
            try
            {
                if (work.Request is { } request) work.Done!.TrySetResult(await _acts.CallAsync(request, ActTimeoutMs).ConfigureAwait(false));
                else foreach (var message in Messages(work.Key, work.Input!)) SeeShape(work.Key, await _acts.CallAsync(message, ActTimeoutMs).ConfigureAwait(false));
            }
            catch (Exception ex)
            {
                work.Done?.TrySetException(ex);
                // Without an engine the inputs still waiting are out of date.
                if (ex is not InvalidOperationException) DropWaitingInputs();
            }
        }
    }

    void DropWaitingInputs()
    {
        lock (_queue)
            for (var node = _queue.First; node is not null;)
            {
                var next = node.Next;
                if (node.Value.Input is not null) _queue.Remove(node);
                node = next;
            }
    }

    IEnumerable<JsonObject> Messages(string key, UserInput input)
    {
        JsonObject Message(string kind) => new() { ["op"] = "workplace.input", ["layer"] = key, ["viewer"] = _viewer, ["kind"] = kind };
        JsonObject At(string kind, int x, int y) { var m = Message(kind); m["x"] = x; m["y"] = y; return m; }
        JsonObject Press(string kind, int x, int y, string button) { var m = At(kind, x, y); m["button"] = button; return m; }

        switch (input)
        {
            case UserInput.Down d:
                var down = Press("down", d.X, d.Y, d.Button);
                down["modifiers"] = d.Modifiers;
                yield return down;
                break;
            case UserInput.Move m: yield return At("move", m.X, m.Y); break;
            case UserInput.Up u: yield return Press("up", u.X, u.Y, u.Button); break;
            case UserInput.Click c:
                var click = Press("click", c.X, c.Y, c.Button);
                // The first click of a double click has already been sent, so the second is one more click, marked as such.
                click["count"] = 1;
                if (c.Count == 2) click["double"] = true;
                click["modifiers"] = c.Modifiers;
                yield return click;
                break;
            case UserInput.Wheel w:
                var wheel = At("wheel", w.X, w.Y);
                (wheel["direction"], wheel["amount"], wheel["modifiers"]) = (w.Direction, w.Amount, w.Modifiers);
                yield return wheel;
                break;
            case UserInput.Key k:
                var keys = Message("key");
                keys["keys"] = k.Keys;
                yield return keys;
                break;
            case UserInput.Front f:
                var front = Message("window");
                front["hwnd"] = f.Window;
                yield return front;
                break;
            case UserInput.Text t:
                foreach (var piece in TextPieces.Cut(t.Value, MaxText))
                {
                    var text = Message("text");
                    text["text"] = piece;
                    yield return text;
                }
                break;
        }
    }

    public async ValueTask DisposeAsync()
    {
        string[] held;
        lock (_queue)
        {
            if (_closing.IsCancellationRequested) return;
            _closing.Cancel();
            held = [.. _held];
            foreach (var work in _queue) work.Done?.TrySetCanceled();
            _queue.Clear();
        }
        lock (_gate)
        {
            if (_viewedWindow != 0) foreach (var viewer in _viewers) _host.SetViewing(_viewedWindow, viewer, false);
            _viewers.Clear();
        }
        // An input or take already on its way goes first; if it is stuck, a connection of its own still gets control back.
        await Task.WhenAny(Task.WhenAll(_polling, _acting), Task.Delay(1000)).ConfigureAwait(false);
        using var away = new PipeLink(_pipeName);
        foreach (var key in held)
            try { await away.CallAsync(ControlRequest(key, "away"), 1000).ConfigureAwait(false); }
            catch (Exception ex) when (ex is IOException or TimeoutException or OperationCanceledException or InvalidOperationException or UnauthorizedAccessException) { }
        _looks.Dispose();
        _acts.Dispose();
    }
}
