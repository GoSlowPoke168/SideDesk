using System.Text.Json.Nodes;
using SideDesk.Core;
using SideDesk.Core.Engine;

public class AgentWordsTests
{
    [Theory]
    [InlineData("""{"do":"click"}""", "Clicked")]
    [InlineData("""{"do":"click","button":"right"}""", "Right-clicked")]
    [InlineData("""{"do":"click","button":"middle"}""", "Middle-clicked")]
    [InlineData("""{"do":"click","times":2}""", "Double-clicked")]
    [InlineData("""{"do":"click","button":"right","times":3}""", "Right-clicked")]
    [InlineData("""{"do":"click","times":3}""", "Triple-clicked")]
    [InlineData("""{"do":"type","length":5}""", "Typed 5 characters")]
    [InlineData("""{"do":"type","length":1}""", "Typed 1 character")]
    [InlineData("""{"do":"keys","keys":"enter"}""", "Pressed Enter")]
    [InlineData("""{"do":"keys","keys":"ctrl+a Control+c"}""", "Pressed Ctrl+A, Ctrl+C")]
    [InlineData("""{"do":"keys","keys":"Page_Down"}""", "Pressed Page Down")]
    [InlineData("""{"do":"keys","keys":"ArrowLeft f5"}""", "Pressed Left, F5")]
    [InlineData("""{"do":"start","program":"calc"}""", "Opened calc")]
    [InlineData("""{"do":"start","program":"notes.txt"}""", "Opened notes.txt")]
    [InlineData("""{"do":"start"}""", "Opened a program")]
    [InlineData("""{"do":"browse","site":"example.com"}""", "Opened example.com")]
    [InlineData("""{"do":"look"}""", "Looked at the screen")]
    [InlineData("""{"do":"scroll","to":"down"}""", "Scrolled down")]
    [InlineData("""{"do":"drag"}""", "Dragged")]
    [InlineData("""{"do":"hold"}""", "Pressed the mouse button")]
    [InlineData("""{"do":"let-go"}""", "Released the mouse button")]
    [InlineData("""{"do":"point"}""", "Moved the pointer")]
    [InlineData("""{"do":"windows"}""", "Checked which windows are open")]
    [InlineData("""{"do":"read-clipboard"}""", "Read its clipboard")]
    [InlineData("""{"do":"write-clipboard","length":4}""", "Copied 4 characters")]
    [InlineData("""{"do":"close"}""", "Closed its screen")]
    [InlineData("""{"do":"ask"}""", "Sent you a request")]
    [InlineData("""{"do":"something"}""", "Did something on its screen")]
    public void Says_an_action_in_plain_words(string did, string expected) => Assert.Equal(expected, AgentWords.Action((JsonObject)JsonNode.Parse(did)!));

    [Theory]
    [InlineData("claude-code", "Claude Code")]
    [InlineData("Claude Code", "Claude Code")]
    [InlineData("codex-mcp-client", "Codex")]
    [InlineData("codex", "Codex")]
    [InlineData("chatgpt", "ChatGPT")]
    [InlineData("cursor-vscode", "Cursor")]
    [InlineData("claude-ai", "Claude Desktop")]
    [InlineData("antigravity-client", "Antigravity")]
    [InlineData("opencode", "OpenCode")]
    [InlineData("my own tool", "my own tool")]
    [InlineData("", "Agent")]
    public void Names_an_agent(string label, string expected) => Assert.Equal(expected, AgentWords.Name(label));

    [Fact]
    public void A_second_agent_of_a_name_is_numbered_and_keeps_its_number()
    {
        var first = AgentWords.Names([("a", "claude-code"), ("b", "claude-code"), ("c", "codex")], new Dictionary<string, string>());
        Assert.Equal(["Claude Code", "Claude Code 2", "Codex"], [first["a"], first["b"], first["c"]]);

        var later = AgentWords.Names([("d", "claude-code"), ("b", "claude-code")], first);
        Assert.Equal("Claude Code 2", later["b"]);
        Assert.Equal("Claude Code", later["d"]);
    }

    [Fact]
    public void A_name_follows_when_the_agent_says_who_it_is()
    {
        var before = AgentWords.Names([("a", "")], new Dictionary<string, string>());
        Assert.Equal("Codex", AgentWords.Names([("a", "codex")], before)["a"]);
    }

    static JsonObject Layer(string more = "") => (JsonObject)JsonNode.Parse(
        $$"""{"key":"agent-1","tile":[120,120,1440,900],"label":"claude-code","controller":"agent","controlBy":null,"help":null,"doing":null,"last":null,"lastAgoMs":null{{(more == "" ? "" : "," + more)}}}""",
        documentOptions: default)!;

    static JsonObject With(params (string Name, JsonNode? Value)[] changes)
    {
        var layer = Layer();
        foreach (var (name, value) in changes) layer[name] = value;
        return layer;
    }

    static AgentView View(JsonObject layer) => AgentWords.View(layer, "Claude", "me");

    [Fact]
    public void Working_means_a_call_in_flight_or_under_15_seconds_old()
    {
        Assert.Equal(AgentState.Idle, View(Layer()).State);
        Assert.Equal(AgentState.Working, View(With(("doing", Did("look")))).State);
        Assert.Equal(AgentState.Working, View(With(("last", Did("click")), ("lastAgoMs", 14_999))).State);
        Assert.Equal(AgentState.Idle, View(With(("last", Did("click")), ("lastAgoMs", 15_000))).State);
    }

    [Fact]
    public void Says_what_the_agent_does()
    {
        var working = View(With(("last", Did("start", ("program", "calc"))), ("lastAgoMs", 10)));
        Assert.Equal(("Claude is working", "Opened calc"), (working.Headline, working.Detail));
        var idle = View(With(("last", Did("start", ("program", "calc"))), ("lastAgoMs", 60000)));
        Assert.Equal(("Claude is idle", "Last: Opened calc"), (idle.Headline, idle.Detail));
    }

    [Fact]
    public void A_request_for_help_shows_until_the_user_takes_over()
    {
        var needs = View(With(("help", "Please log in"), ("doing", Did("look"))));
        Assert.Equal((AgentState.NeedsYou, "Claude is waiting for you", "Please log in"), (needs.State, needs.Headline, needs.Help));
        var you = View(With(("help", "Please log in"), ("controller", "user"), ("controlBy", "me")));
        Assert.Equal((AgentState.You, "You're in control"), (you.State, you.Headline));
        Assert.Equal("Claude's clicks and typing wait until you hand back", you.Detail);
    }

    [Fact]
    public void Control_from_another_window_is_not_ours() =>
        Assert.Equal((AgentState.Idle, "Claude's screen is in use in another window"),
            (View(With(("controller", "user"), ("controlBy", "other"))).State, View(With(("controller", "user"), ("controlBy", "other"))).Headline));

    [Fact]
    public void Reads_place_pointer_and_process()
    {
        var started = new DateTime(2026, 12, 22, 10, 0, 0, DateTimeKind.Utc);
        var view = View(With(("cursor", new JsonArray(5, 6)), ("agentPid", 42), ("agentStarted", started.Ticks), ("copies", 2L)));
        Assert.Equal((2, 0), (view.Copies, View(Layer()).Copies));
        Assert.Equal(new Tile(120, 120, 1440, 900), view.Tile);
        Assert.Equal(new PointerSpot(5, 6), view.Pointer);
        Assert.Equal(new ProcessRef(42, started), view.Agent);
        Assert.Equal(DateTimeKind.Utc, view.Agent!.Value.StartedUtc.Kind);
        Assert.Null(View(Layer()).Pointer);
        Assert.Null(View(Layer()).Agent);
    }

    static JsonObject Did(string what, params (string Name, JsonNode Value)[] more)
    {
        var did = new JsonObject { ["do"] = what };
        foreach (var (name, value) in more) did[name] = value;
        return did;
    }

    static JsonObject Row(long id, JsonObject did, string by = "agent", bool ok = true, string route = "real") =>
        new() { ["id"] = id, ["at"] = 1_700_000_000_000 + id, ["by"] = by, ["did"] = did, ["route"] = route, ["ok"] = ok, ["ms"] = 3 };

    static JsonObject Row(long id, string happened, string by = "user", string? message = null) =>
        new() { ["id"] = id, ["at"] = 1_700_000_000_000 + id, ["by"] = by, ["event"] = happened, ["message"] = message };

    [Fact]
    public void History_is_newest_first_in_plain_words_without_noise()
    {
        var rows = new JsonArray(
            Row(1, Did("start", ("program", "calc"))), Row(2, Did("point")), Row(3, Did("windows")),
            Row(4, Did("click"), ok: false), Row(5, Did("click"), by: "user"), Row(6, Did("let-go"), by: "user"),
            Row(7, Did("click"), route: "held"),
            Row(8, "taken"), Row(9, "returned"), Row(10, "returned-idle"), Row(11, "returned-away"),
            Row(12, "asked", by: "agent", message: "log in"), Row(13, "something new"));
        var history = AgentWords.History(rows, "Claude", 40);
        Assert.Equal(
        [
            (12L, "Needs you: log in", false, false),
            (11L, "Claude got control back because the window closed", false, false),
            (10L, "Claude got control back after a while without input", false, false),
            (9L, "Handed back", true, false),
            (8L, "Took over", true, false),
            (7L, "Waited because you had control", false, false),
            (5L, "Clicked", true, false),
            (4L, "Clicked", false, true),
            (1L, "Opened calc", false, false),
        ], history.Select(h => (h.Id, h.Text, h.ByUser, h.Failed)));
        Assert.Equal(DateTimeOffset.FromUnixTimeMilliseconds(1_700_000_000_012), history[0].At);
        Assert.Equal([12L, 11L], AgentWords.History(rows, "Claude", 2).Select(h => h.Id));
    }

    [Theory]
    [InlineData(null, null)]
    [InlineData("", null)]
    [InlineData("Calculator", "Calculator")]
    [InlineData("notes - draft.txt - Notepad", "Notepad")]
    [InlineData("Page \u2014 Mozilla Firefox", "Mozilla Firefox")]
    public void Names_the_app_in_a_window_title(string? title, string? app) => Assert.Equal(app, AgentWords.App(title));

    [Fact]
    public void Working_says_in_which_app() =>
        Assert.Equal("Claude is working in Calculator", View(With(("doing", Did("keys", ("keys", "enter"))), ("window", "Calculator"))).Headline);
}
