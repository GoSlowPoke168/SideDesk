using System.Text.Json;

namespace SideDesk.Core;

/// <summary>Where a tool keeps its MCP servers, and its own commands for changing them.</summary>
/// <param name="Key">The path to the servers inside the file, such as "mcp/servers".</param>
/// <param name="Add">Null when the tool has no command for it, so the file is changed directly.</param>
/// <param name="Folder">The folder of the file when the user has set the variable in it.</param>
/// <param name="Newer">The file that a newer version of the tool uses, when its folder is there.</param>
public sealed record AgentConnection(string File, string Key, string[]? Add = null, string[]? Remove = null, bool Typed = false, string? Folder = null, string? Newer = null);

/// <summary>One AI tool that can use the agent desktop. Everything SideDesk knows about a tool is in here.</summary>
public sealed record AgentTool(string Id, string Name)
{
    /// <summary>What the names it gives itself over MCP start with.</summary>
    public string[] Labels { get; init; } = [Id];

    /// <summary>The name of its program, or a full path. Empty when it can't be given tasks.</summary>
    public string Program { get; init; } = "";
    /// <summary>The folders where it can be besides those on PATH.</summary>
    public string[] Places { get; init; } = [];
    /// <summary>Where npm puts it, from npm's global folder on. That one is on PATH, but holds only scripts that start it.</summary>
    public string[] Npm { get; init; } = [];

    /// <summary>The arguments that start a terminal session with a task.</summary>
    public Func<string, string[]> Arguments { get; init; } = prompt => [prompt];

    /// <summary>The arguments that open a closed session, or for null the tool's own list of them. Null when the tool can't do that.</summary>
    public Func<string?, string[]?>? Resume { get; init; }

    /// <summary>Under what name it sends the id of the chat along with every call.</summary>
    public string? ChatKey { get; init; }

    /// <summary>The process name of a session.</summary>
    public string Process => Path.GetFileNameWithoutExtension(Program);

    public AgentConnection? Connection { get; init; }

    /// <summary>The name of the connection, which several programs can share.</summary>
    public string ConnectsAs { get => field ?? Name; init; }

    /// <summary>Files that hold its logo, best first: a program, an icon or a picture.</summary>
    public string[] Icons { get; init; } = [];

    /// <summary>The Store package that holds its logo.</summary>
    public string? IconPackage { get; init; }

    /// <summary>The full path of its program, or null when it isn't on this PC.</summary>
    public string? Find() => Find(Environment.GetEnvironmentVariable("PATH") ?? "", Environment.ExpandEnvironmentVariables);

    /// <summary>In the order of PATH, as a terminal finds it, and then in the places.</summary>
    internal string? Find(string path, Func<string, string> expand) => Program.Length == 0 ? null
        : path.Split(';').Select(d => d.Trim().Trim('"')).Concat(Places.Select(expand)).Where(Path.IsPathFullyQualified)
            .SelectMany(d => Npm.Select(inside => Path.Combine(d, inside)).Prepend(d))
            .Select(d => Path.Combine(d, Program)).FirstOrDefault(File.Exists);
}

public static class AgentTools
{
    const string Npm = @"%APPDATA%\npm", ClaudeApp = "Claude_pzs8sxrjxfjjc", CodexApp = "OpenAI.Codex_2p2nqsd0c76g0";

    static readonly AgentTool[] BuiltIn =
    [
        new("claude", "Claude Code")
        {
            Program = "claude.exe", Places = [@"%USERPROFILE%\.local\bin", Npm],
            Npm = [@"node_modules\@anthropic-ai\claude-code\node_modules\@anthropic-ai\claude-code-win32-x64", @"node_modules\@anthropic-ai\claude-code\node_modules\@anthropic-ai\claude-code-win32-arm64"],
            Arguments = p => p.StartsWith('-') ? ["--", p] : [p],
            Resume = id => id is null ? ["--resume"] : ["--resume", id],
            Connection = new(@"%USERPROFILE%\.claude.json", "mcpServers", ["mcp", "add", "{name}", "-s", "user", "--", "{cli}", "mcp"], ["mcp", "remove", "{name}", "-s", "user"], Folder: "%CLAUDE_CONFIG_DIR%"),
            IconPackage = ClaudeApp,
        },
        new("codex", "Codex")
        {
            Program = "codex.exe", Places = [@"%LOCALAPPDATA%\Programs\OpenAI\Codex\bin", Npm],
            Npm = [@"node_modules\@openai\codex\node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc\bin", @"node_modules\@openai\codex\node_modules\@openai\codex-win32-arm64\vendor\aarch64-pc-windows-msvc\bin"],
            // In its shared background service, no session could be stopped alone.
            Arguments = p => ["--no-daemon", "--", p],
            Resume = id => id is null ? ["resume", "--no-daemon"] : ["resume", "--no-daemon", id],
            ChatKey = "sessionId",
            Connection = new(@"%USERPROFILE%\.codex\config.toml", "mcp_servers", ["mcp", "add", "{name}", "--", "{cli}", "mcp"], ["mcp", "remove", "{name}"], Folder: "%CODEX_HOME%"),
            ConnectsAs = "ChatGPT and Codex",
            IconPackage = CodexApp,
        },
        // Runs Codex inside, with its connection.
        new("chatgpt", "ChatGPT") { IconPackage = CodexApp },
        new("antigravity", "Antigravity")
        {
            Program = "agy.exe", Places = [@"%LOCALAPPDATA%\agy\bin"],
            Arguments = p => ["--prompt-interactive=" + p],
            Resume = id => id is null ? null : ["--conversation=" + id],
            ChatKey = "antigravity.google/conversation_id",
            Connection = new(@"%USERPROFILE%\.gemini\config\mcp_config.json", "mcpServers", ["mcp", "add", "{name}", "{cli}", "mcp"], ["mcp", "remove", "{name}"]),
            Icons = [@"%LOCALAPPDATA%\Programs\Antigravity\Antigravity.exe"],
        },
        new("opencode", "OpenCode")
        {
            Program = "opencode.exe", Places = [@"%USERPROFILE%\.opencode\bin", Npm], Npm = [@"node_modules\@opencode\cli\bin"],
            // Its background service would run the tools of every session, and then no session could be stopped alone.
            Arguments = p => ["--standalone", "--prompt=" + p],
            Resume = id => id is null ? null : ["--standalone", "--session=" + id],
            ChatKey = "ai.opencode/sessionID",
            Connection = new(@"%USERPROFILE%\.config\opencode\opencode.json", "mcp/servers", ["mcp", "add", "--global", "{name}", "--", "{cli}", "mcp"], Folder: @"%XDG_CONFIG_HOME%\opencode"),
        },
        new("claude-desktop", "Claude Desktop") { IconPackage = ClaudeApp, Labels = ["claude-ai"], Connection = new(@"%APPDATA%\Claude\claude_desktop_config.json", "mcpServers", Newer: @"%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc\claude_desktop_config.json") },
        new("cursor", "Cursor") { Connection = new(@"%USERPROFILE%\.cursor\mcp.json", "mcpServers", Typed: true), Icons = [@"%LOCALAPPDATA%\Programs\cursor\Cursor.exe"] },
        new("vscode", "VS Code (Copilot)") { Labels = ["visual studio code", "vscode"], Connection = new(@"%APPDATA%\Code\User\mcp.json", "servers", Typed: true), Icons = [@"%LOCALAPPDATA%\Programs\Microsoft VS Code\Code.exe", @"%ProgramFiles%\Microsoft VS Code\Code.exe"] },
        new("windsurf", "Windsurf") { Connection = new(@"%USERPROFILE%\.codeium\windsurf\mcp_config.json", "mcpServers"), Icons = [@"%LOCALAPPDATA%\Programs\Windsurf\Windsurf.exe"] },
    ];

    static readonly Lazy<IReadOnlyList<AgentTool>> Known = new(() =>
        With(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "SideDesk", "agents.json")));

    /// <summary>The built-in tools and the ones the user added in agents.json.</summary>
    public static IReadOnlyList<AgentTool> All => Known.Value;

    public static AgentTool? ById(string? id) => All.FirstOrDefault(t => t.Id == id);

    /// <summary>The tool behind the name an MCP client gives itself. The longest match wins: "claude-ai" is not "claude".</summary>
    public static AgentTool? ByLabel(string label) => All
        .SelectMany(t => t.Labels.Where(l => label.StartsWith(l, StringComparison.OrdinalIgnoreCase)).Select(l => (Tool: t, l.Length)))
        .OrderByDescending(m => m.Length).FirstOrDefault().Tool;

    sealed record Added(string? Id, string? Name, string? Program, string[]? Args, string? Icon, string[]? Labels);

    /// <summary>The built-in tools with those of a file added. A damaged file or entry is skipped.</summary>
    public static IReadOnlyList<AgentTool> With(string file)
    {
        List<AgentTool> tools = [.. BuiltIn];
        Added?[] added;
        try { added = JsonSerializer.Deserialize<Added?[]>(File.ReadAllText(file), new JsonSerializerOptions(JsonSerializerDefaults.Web) { ReadCommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true }) ?? []; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException) { return tools; }
        foreach (var a in added)
        {
            if (a is not { Id.Length: > 0, Name.Length: > 0 } || tools.Any(t => t.Id == a.Id)) continue;
            // A .cmd or .bat file would run parts of a task's text as commands.
            var program = a.Program?.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) == true ? Environment.ExpandEnvironmentVariables(a.Program) : "";
            string[] args = a.Args ?? ["{prompt}"];
            tools.Add(new(a.Id, a.Name)
            {
                Labels = a.Labels ?? [a.Id], Program = program,
                Arguments = p => [.. args.Select(x => x.Replace("{prompt}", p))],
                Icons = a.Icon is { } icon ? [icon] : [],
            });
        }
        return tools;
    }
}
