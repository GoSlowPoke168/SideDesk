using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace SideDesk.Core;

/// <summary>Which AI tools on this PC know how to reach the desktops. SideDeskCli changes their settings.</summary>
/// <param name="cli">The full path of SideDeskCli.exe.</param>
/// <param name="expand">Fills in the variables of a path. Replaced in tests, like the next one.</param>
/// <param name="find">Where a tool's program is, or null when it isn't installed.</param>
public sealed class Connector(string cli, Func<string, string>? expand = null, Func<AgentTool, string?>? find = null)
{
    const string Server = "sidedesk";
    const string CliName = "SideDeskCli.exe";

    static readonly JsonSerializerOptions Indented = new() { WriteIndented = true, Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    static readonly JsonDocumentOptions Lenient = new() { CommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true };

    readonly Func<string, string> _expand = expand ?? Environment.ExpandEnvironmentVariables;
    readonly Func<AgentTool, string?> _find = find ?? (tool => tool.Find());

    sealed record Entry(string? Command, bool Enabled);

    /// <summary>The tools on this PC that can be connected.</summary>
    public IReadOnlyList<AgentTool> Tools => [.. AgentTools.All.Where(IsHere)];

    /// <summary>A tool without a program that SideDesk can start is here when it has a folder for its settings.</summary>
    public bool IsHere(AgentTool tool) => tool.Connection is { } connection
        && (tool.Program.Length > 0 ? _find(tool) is not null : Directory.Exists(Path.GetDirectoryName(FileOf(connection))));

    public bool IsConnected(AgentTool tool) =>
        Read(tool) is { Enabled: true, Command: { } command } && Path.GetFileName(command).Equals(CliName, StringComparison.OrdinalIgnoreCase) && File.Exists(command);

    /// <summary>The settings to paste into any other tool that supports MCP.</summary>
    public string OtherSetup => new JsonObject
    {
        ["mcpServers"] = new JsonObject { [Server] = new JsonObject { ["command"] = cli, ["args"] = new JsonArray("mcp") } },
    }.ToJsonString(Indented);

    /// <summary>The settings file. A tool may use ".jsonc" for one with comments.</summary>
    string FileOf(AgentConnection connection)
    {
        var file = _expand(connection.File);
        if (connection.Newer is { } newer && Directory.Exists(Path.GetDirectoryName(_expand(newer)))) file = _expand(newer);
        if (connection.Folder is { } moved && _expand(moved) is var folder && !folder.Contains('%')) file = Path.Combine(folder, Path.GetFileName(file));
        return !File.Exists(file) && File.Exists(file + "c") ? file + "c" : file;
    }

    Entry? Read(AgentTool tool)
    {
        if (tool.Connection is not { } connection) return null;
        string text;
        try { text = File.ReadAllText(FileOf(connection)); }
        catch (Exception e) when (e is FileNotFoundException or DirectoryNotFoundException) { return null; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { throw new InvalidOperationException($"{tool.Name}'s settings can't be read: {e.Message}", e); }
        if (connection.File.EndsWith(".toml", StringComparison.OrdinalIgnoreCase)) return ReadToml(text, connection.Key);
        try
        {
            var node = text.Trim().Length == 0 ? null : JsonNode.Parse(text, documentOptions: Lenient);
            foreach (var part in connection.Key.Split('/')) node = (node as JsonObject)?[part];
            if ((node as JsonObject)?[Server] is not JsonObject entry) return null;
            var command = entry["command"] is JsonArray { Count: > 0 } line ? line[0] : entry["command"];
            return new(command is JsonValue value && value.TryGetValue(out string? path) ? path : null, !Is(entry["enabled"], false) && !Is(entry["disabled"], true));
        }
        // JsonNode reports a repeated name as an ArgumentException.
        catch (Exception e) when (e is JsonException or ArgumentException) { return null; }

        static bool Is(JsonNode? node, bool wanted) => node is JsonValue value && value.TryGetValue(out bool actual) && actual == wanted;
    }

    static Entry? ReadToml(string text, string key)
    {
        var table = Regex.Match(text, $@"^[ \t]*\[[ \t]*{Regex.Escape(key)}[ \t]*\.[ \t]*[""']?{Server}[""']?[ \t]*\][^\n]*\n?(?<body>(?:(?![ \t]*\[)[^\n]*(?:\n|\z))*?)(?=[ \t]*\[|\z)", RegexOptions.Multiline);
        if (!table.Success) return null;
        var body = table.Groups["body"].Value;
        var command = Regex.Match(body, @"^[ \t]*command[ \t]*=[ \t]*(?:'''(?<raw>[^\r\n]*?)'''(?!')|""""""(?<text>(?:\\.|[^""\\\r\n])*)""""""|'(?<raw>[^'\r\n]*)'|""(?<text>(?:\\.|[^""\\\r\n])*)"")", RegexOptions.Multiline);
        var path = command.Groups["raw"].Success ? command.Groups["raw"].Value
            : command.Groups["text"].Success ? command.Groups["text"].Value.Replace("\\\\", "\\").Replace("\\\"", "\"") : null;
        return new(path, !Regex.IsMatch(body, @"^[ \t]*enabled[ \t]*=[ \t]*false\b", RegexOptions.Multiline));
    }
}
