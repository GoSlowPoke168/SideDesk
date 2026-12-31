using System.Collections.Concurrent;
using System.Text.Json.Nodes;
using SideDesk.Core.Engine;
using SideDesk.Engine.StandIn;

/// <summary>Stands in for the host and for the agent's pipe. Nothing here reaches the real desktop.</summary>
sealed class FakeEngine : IEngineHost, IDisposable
{
    public readonly string Pipe = "sidedesk-test-" + Guid.NewGuid().ToString("N");
    public readonly ConcurrentQueue<JsonObject> Asked = new();
    public readonly ConcurrentQueue<(nint Host, nint Viewer, bool On)> Views = new();
    public JsonArray Layers = [];
    public Func<JsonObject, JsonObject?>? Answer;
    public Action OnTurnOn = () => { }, OnTurnOff = () => { };
    public HostReport Report = new(false, null, null, 0);

    readonly PipeStandIn _standIn;
    public FakeEngine() => _standIn = new(Pipe, Reply);

    public bool SettingEnabled { get; set; } = true;
    public HostReport Read() => Report;
    public Task TurnOnAsync() { OnTurnOn(); return Task.CompletedTask; }
    public Task TurnOffAsync() { OnTurnOff(); return Task.CompletedTask; }
    public void SetViewing(nint host, nint viewer, bool viewing) => Views.Enqueue((host, viewer, viewing));

    public FakeEngine On(nint window = 7)
    {
        Report = new HostReport(true, "logged-in", null, window);
        Listen();
        return this;
    }

    public void Listen() => _standIn.Start();

    JsonObject Reply(JsonObject question)
    {
        var look = (string?)question["op"] == "workplace.layers";
        if (!look) Asked.Enqueue(question);
        return Answer?.Invoke(question) ?? (look ? new JsonObject { ["layers"] = Layers.DeepClone() } : []);
    }

    /// <summary>The agent process ends: every connection breaks and no new one is taken.</summary>
    public void Drop() => _standIn.Drop();
    public void Dispose() => Drop();

    public static JsonObject Layer(string key, string label = "claude-code") => new()
    {
        ["key"] = key, ["tile"] = new JsonArray(120, 120, 1440, 900), ["label"] = label, ["controller"] = "agent",
        ["controlBy"] = null, ["help"] = null, ["doing"] = null, ["last"] = null, ["lastAgoMs"] = null,
    };

    public string[] Kinds => Asked.Select(q => (string?)q["kind"] ?? (string?)q["action"] ?? (string)q["op"]!).ToArray();
}
