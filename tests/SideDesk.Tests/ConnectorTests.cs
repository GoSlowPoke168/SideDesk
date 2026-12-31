using System.Text.Json.Nodes;
using SideDesk.Core;

public sealed class ConnectorTests : IDisposable
{
    readonly string _home = Directory.CreateTempSubdirectory("sidedesk-home-").FullName;
    readonly string _cli;
    string? _codex;

    static AgentTool Tool(string id) => AgentTools.ById(id)!;

    public ConnectorTests()
    {
        _cli = Path.Combine(_home, "app", "SideDeskCli.exe");
        Write(_cli, "");
    }

    public void Dispose() => Directory.Delete(_home, true);

    static string Write(string file, string text)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        File.WriteAllText(file, text);
        return file;
    }

    string Expand(string path) => path == "%CODEX_HOME%" && _codex is not null ? _codex
        : System.Text.RegularExpressions.Regex.Replace(path, "%(USERPROFILE|LOCALAPPDATA|APPDATA)%", _home.Replace("$", "$$"));
    string Settings(string id, string text) => Write(Expand(Tool(id).Connection!.File), text);

    Connector Connector(params string[] installed) => new(_cli, Expand, t => installed.Contains(t.Id) ? new(t.Id + ".exe") : null);

    string Entry(string? cli = null) => $$"""{ "command": {{JsonValue.Create(cli ?? _cli).ToJsonString()}}, "args": ["mcp"] }""";

    [Fact]
    public void Lists_the_tools_that_are_here()
    {
        Settings("cursor", "{}");
        Assert.Equal(["codex", "cursor"], Connector("codex").Tools.Select(t => t.Id));
    }

    [Theory]
    [InlineData("claude", """{ "mcpServers": { "sidedesk": ENTRY } }""", true)]
    [InlineData("claude", """{ /* mine */ "mcpServers": { "sidedesk": ENTRY, }, }""", true)]
    [InlineData("claude", """{ "mcpServers": { "other": ENTRY } }""", false)]
    [InlineData("claude", """{ "projects": { "sidedesk": ENTRY } }""", false)]
    [InlineData("claude", """{ "mcpServers": { "sidedesk": { "command": "C:\\gone\\SideDeskCli.exe" } } }""", false)]
    [InlineData("claude", """{ "mcpServers": { "sidedesk": { "command": 5 } } }""", false)]
    [InlineData("claude", """{ "mcpServers": [] }""", false)]
    [InlineData("claude", "{ not json", false)]
    [InlineData("claude", "", false)]
    [InlineData("opencode", """{ "mcp": { "servers": { "sidedesk": { "type": "local", "command": [CLI, "mcp"] } } } }""", true)]
    [InlineData("opencode", """{ "mcp": { "servers": { "sidedesk": { "type": "local", "command": [CLI, "mcp"], "enabled": false } } } }""", false)]
    [InlineData("opencode", """{ "mcp": { "servers": { "sidedesk": { "type": "local", "command": [] } } } }""", false)]
    [InlineData("antigravity", """{ "mcpServers": { "sidedesk": { "command": CLI, "disabled": true } } }""", false)]
    [InlineData("codex", "model = \"x\"\r\n\r\n[mcp_servers.sidedesk]\r\nargs = [\"mcp\"]\r\ncommand = 'RAW'\r\n\r\n[other]\r\nenabled = false\r\n", true)]
    [InlineData("codex", "[mcp_servers.sidedesk]\ncommand = CLI", true)]
    [InlineData("codex", "[mcp_servers.sidedesk]\ncommand = 'RAW'\nenabled = false\n", false)]
    [InlineData("codex", "[mcp_servers.sidedesk]\nargs = []\n[mcp_servers.other]\ncommand = 'RAW'\n", false)]
    [InlineData("codex", "# [mcp_servers.sidedesk]\ncommand = 'RAW'\n", false)]
    [InlineData("codex", "[mcp_servers.sidedesk_old]\ncommand = 'RAW'\n", false)]
    public void Reads_whether_a_tool_is_connected(string id, string text, bool connected)
    {
        Settings(id, text.Replace("ENTRY", Entry()).Replace("CLI", JsonValue.Create(_cli).ToJsonString()).Replace("RAW", _cli));
        Assert.Equal(connected, Connector(id).IsConnected(Tool(id)));
    }

    [Fact]
    public void Follows_a_settings_folder_that_the_user_moved()
    {
        _codex = Path.Combine(_home, "elsewhere");
        Write(Path.Combine(_codex, "config.toml"), $"[mcp_servers.sidedesk]\ncommand = '{_cli}'\n");
        Assert.True(Connector("codex").IsConnected(Tool("codex")));
    }

    [Theory]
    [InlineData("'''{0}'''")]
    [InlineData("\"{1}\"")]
    [InlineData("\"\"\"{1}\"\"\"")]
    public void Codex_is_found_under_a_folder_with_an_apostrophe(string written)
    {
        var cli = Path.Combine(_home, "O'Brien", "SideDeskCli.exe");
        Write(cli, "");
        Settings("codex", "[mcp_servers.sidedesk]\ncommand = " + string.Format(written, cli, cli.Replace("\\", "\\\\")) + "\nargs = ['mcp']\n");
        Assert.True(Connector("codex").IsConnected(Tool("codex")));
    }

    [Fact]
    public void OpenCode_follows_the_folder_for_all_settings()
    {
        var folder = Path.Combine(_home, "xdg", "opencode");
        Write(Path.Combine(folder, "opencode.jsonc"), $$"""{ /* mine */ "mcp": { "servers": { "sidedesk": {{Entry()}}, } } }""");
        Connector connector = new(_cli, path => path == @"%XDG_CONFIG_HOME%\opencode" ? folder : Expand(path), _ => "opencode.exe");
        Assert.True(connector.IsConnected(Tool("opencode")));
    }

    [Fact]
    public void Setup_for_other_tools_is_valid_json() =>
        Assert.Equal(_cli, (string?)JsonNode.Parse(Connector().OtherSetup)!["mcpServers"]!["sidedesk"]!["command"]);
}
