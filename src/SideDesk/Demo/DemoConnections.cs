using SideDesk.Core;

namespace SideDesk.Demo;

/// <summary>Changes nothing. The scenes "connecting" and "refused" keep a change going or make it fail.</summary>
sealed class DemoConnections(string scene) : IConnections
{
    readonly HashSet<string> _connected = ["claude", "codex"];

    public string OtherSetup => """
        {
          "mcpServers": {
            "sidedesk": {
              "command": "C:\\Users\\you\\AppData\\Local\\Programs\\SideDesk\\engine\\SideDeskCli.exe",
              "args": ["mcp"]
            }
          }
        }
        """;

    public Task<IReadOnlyList<AgentLink>> ListAsync() =>
        Task.FromResult<IReadOnlyList<AgentLink>>(scene == "none" ? [] : [.. AgentTools.All.Where(t => t.Program.Length > 0).Select(t => new AgentLink(t, _connected.Contains(t.Id)))]);

    public async Task ConnectAsync(AgentTool tool)
    {
        await Task.Delay(scene == "connecting" ? Timeout.Infinite : 900);
        if (scene == "refused") throw new InvalidOperationException($"{tool.Name} didn't accept the change: its settings file is open in another program. Close that program, then try again.");
        _connected.Add(tool.Id);
    }

    public async Task DisconnectAsync(AgentTool tool)
    {
        await Task.Delay(900);
        _connected.Remove(tool.Id);
    }
}
