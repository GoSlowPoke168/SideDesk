using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace SideDesk.Core.Engine;

/// <summary>Turns what the engine reports about an agent into the words the app shows.</summary>
public static class AgentWords
{
    /// <summary>The user's own screens, such as "My Kali" on Kali Linux, with the number that is in the key of a further one.</summary>
    public static string OwnName(string title = "Windows", string key = "") => $"My {Short(title)}{(key.Split("own-") is [_, var number] ? " " + number : "")}";

    /// <summary>What a system is called in the middle of a sentence.</summary>
    public static string Short(string title) => title.Split(' ')[0];

    const int WorkingMs = 15_000;

    public static string Name(string label)
    {
        if (AgentTools.ByLabel(label) is { } tool) return tool.Name;
        return label.Length > 0 ? label : "Agent";
    }

    /// <summary>A name for each agent by key. One that had a name keeps it, also when an earlier agent of that name has left.</summary>
    /// <param name="linux">The title of the Linux they are on; null on Windows.</param>
    public static Dictionary<string, string> Names(IReadOnlyList<(string Key, string Label)> agents, IReadOnlyDictionary<string, string> before, string? linux = null)
    {
        string Name(string label) => AgentWords.Name(label) + (linux is not null && !label.StartsWith(OwnName(linux)) ? " on " + Short(linux) : "");
        var names = new Dictionary<string, string>();
        foreach (var (key, label) in agents)
            if (before.TryGetValue(key, out var kept) && Regex.IsMatch(kept, $"^{Regex.Escape(Name(label))}( \\d+)?$")) names[key] = kept;
        foreach (var (key, label) in agents)
        {
            if (names.ContainsKey(key)) continue;
            var name = Name(label);
            for (var n = 2; names.ContainsValue(name); n++) name = $"{Name(label)} {n}";
            names[key] = name;
        }
        return names;
    }

    /// <param name="viewer">Our own viewer id: control held by another viewer is not ours.</param>
    public static AgentView View(JsonObject layer, string name, string viewer, string system = DeskSystem.Windows, string title = "Windows")
    {
        var own = (bool?)layer["own"] == true;
        var last = layer["last"] is JsonObject done ? Action(done) : null;
        var help = (string?)layer["help"];
        var inUse = (string?)layer["controller"] == "user";
        var (state, headline, detail) =
            own ? (inUse && (string?)layer["controlBy"] == viewer ? AgentState.You : AgentState.Idle, App((string?)layer["window"]) ?? $"Your own {Short(title)} desktop", layer["window"] is null ? "Nothing is open here yet. Use the icons at the bottom, or New for everything else." : $"Only you use this one. Its apps close when you turn {(system == DeskSystem.Windows ? "the Windows desktops" : Short(title))} off.") :
            inUse && (string?)layer["controlBy"] == viewer ? (AgentState.You, "You're in control", $"{name}'s clicks and typing wait until you hand back")
            : inUse ? (AgentState.Idle, $"{name}'s screen is in use in another window", "")
            : help is not null ? (AgentState.NeedsYou, $"{name} is waiting for you", last is null ? "" : "Last: " + last)
            : layer["doing"] is not null || (int?)layer["lastAgoMs"] < WorkingMs ? (AgentState.Working, $"{name} is working" + (App((string?)layer["window"]) is { } app ? $" in {app}" : ""), last ?? "Getting started")
            : (AgentState.Idle, $"{name} is idle", last is null ? "" : "Last: " + last);

        var tile = layer["tile"]!.AsArray();
        PointerSpot? pointer = layer["cursor"] is JsonArray at ? new PointerSpot((int)at[0]!, (int)at[1]!) : null;
        ProcessRef? agent = layer["agentPid"] is { } pid && layer["agentStarted"] is { } started
            ? new ProcessRef((int)pid, new DateTime((long)started, DateTimeKind.Utc)) : null;
        return new AgentView((string)layer["key"]!, name, state, headline, detail, help,
            new Tile((int)tile[0]!, (int)tile[1]!, (int)tile[2]!, (int)tile[3]!), pointer, agent, AgentTools.ByLabel((string?)layer["label"] ?? "")?.Id, own, System: system,
            Session: !own && (string?)layer["agentFolder"] is { } folder ? new AgentSession((string?)layer["agentChat"], folder) : null,
            Copies: (long?)layer["copies"] ?? 0);
    }

    /// <summary>The program's name in a window title such as "notes.txt - Notepad".</summary>
    public static string? App(string? title)
    {
        var name = title?.Split([" - ", " \u2013 ", " \u2014 "], StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries).LastOrDefault();
        return name is { Length: > 40 } ? name[..39].TrimEnd() + "\u2026" : name;
    }

    /// <summary>The newest <paramref name="count"/> things worth reading, newest first.</summary>
    public static IReadOnlyList<HistoryEntry> History(JsonArray rows, string name, int count) =>
        rows.OfType<JsonObject>().Reverse()
            .Select(row => (Row: row, Text: row["did"] is JsonObject did ? Line(row, did) : Event(row, name)))
            .Where(line => line.Text is not null).Take(count)
            .Select(line => new HistoryEntry((long)line.Row["id"]!, DateTimeOffset.FromUnixTimeMilliseconds((long)line.Row["at"]!), line.Text!,
                (string?)line.Row["by"] == "user" && (string?)line.Row["event"] is not ("returned-idle" or "returned-away"), (bool?)line.Row["ok"] == false))
            .ToList();

    static string? Line(JsonObject row, JsonObject did) =>
        (string?)did["do"] is "point" or "windows" or "let-go" ? null
        : (string?)row["route"] == "held" ? "Waited because you had control"
        : Action(did);

    static string? Event(JsonObject row, string name) => (string?)row["event"] switch
    {
        "taken" => "Took over",
        "returned" => "Handed back",
        "returned-idle" => $"{name} got control back after a while without input",
        "returned-away" => $"{name} got control back because the window closed",
        "asked" => "Needs you: " + (string?)row["message"],
        _ => null,
    };

    /// <summary>One action, as the engine describes it with <c>do</c> and what belongs to it.</summary>
    public static string Action(JsonObject did)
    {
        string? Text(string field) => (string?)did[field];
        int Number(string field) => (int?)did[field] ?? 1;
        return Text("do") switch
        {
            "click" => (Text("button"), Number("times")) switch
            {
                ("right", _) => "Right-clicked",
                ("middle", _) => "Middle-clicked",
                (_, 2) => "Double-clicked",
                (_, 3) => "Triple-clicked",
                _ => "Clicked",
            },
            "hold" => "Pressed the mouse button",
            "let-go" => "Released the mouse button",
            "point" => "Moved the pointer",
            "drag" => "Dragged",
            "scroll" => "Scrolled " + Text("to"),
            "keys" => "Pressed " + string.Join(", ", (Text("keys") ?? "").Split(' ', StringSplitOptions.RemoveEmptyEntries).Select(Chord)),
            "type" => "Typed " + Characters(Number("length")),
            "start" => "Opened " + (Text("program") is { Length: > 0 } program ? program : "a program"),
            "browse" => "Opened " + (Text("site") is { Length: > 0 } site ? site : "a website"),
            "look" => "Looked at the screen",
            "windows" => "Checked which windows are open",
            "front" => "Switched to another window",
            "read-clipboard" => "Read its clipboard",
            "write-clipboard" => "Copied " + Characters(Number("length")),
            "close" => "Closed its screen",
            "ask" => "Sent you a request",
            _ => "Did something on its screen",
        };
    }

    static string Characters(int count) => count == 1 ? "1 character" : $"{count} characters";

    static string Chord(string chord) => string.Join("+", chord.Split('+', StringSplitOptions.RemoveEmptyEntries).Select(Key));

    static string Key(string key) => key.ToLowerInvariant().Replace("_", "") switch
    {
        "return" => "Enter",
        "esc" => "Escape",
        "control" => "Ctrl",
        "meta" or "cmd" or "super" => "Win",
        "del" => "Delete",
        "pageup" => "Page Up",
        "pagedown" => "Page Down",
        ['a', 'r', 'r', 'o', 'w', var first, .. var rest] => char.ToUpperInvariant(first) + rest,
        var k => k.Length == 0 ? k : char.ToUpperInvariant(k[0]) + k[1..],
    };
}
