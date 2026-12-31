using SideDesk.Engine;

namespace SideDesk.Core;

/// <param name="cli">The full path of SideDeskCli.exe.</param>
public sealed class Connections(string cli) : IConnections
{
    readonly Connector _connector = new(cli);
    readonly EngineSwitch _switch = new(Path.GetDirectoryName(cli)!);

    public string OtherSetup => _connector.OtherSetup;

    public Task<IReadOnlyList<AgentLink>> ListAsync() =>
        Task.Run<IReadOnlyList<AgentLink>>(() => [.. _connector.Tools.Select(t => new AgentLink(t, IsConnected(t)))]);

    public Task ConnectAsync(AgentTool tool) => _switch.Connect(tool.Id);
    public Task DisconnectAsync(AgentTool tool) => _switch.Disconnect(tool.Id);

    // Settings that can't be read must not hide the other tools. Connecting then says what is wrong.
    bool IsConnected(AgentTool tool)
    {
        try { return _connector.IsConnected(tool); }
        catch (InvalidOperationException) { return false; }
    }
}
