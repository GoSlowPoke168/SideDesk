using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;

namespace SideDesk.Manage;

/// <summary>One tool in the Connect dialog.</summary>
public sealed partial class ConnectRow : UserControl
{
    readonly IConnections _connections;
    readonly AgentTool _tool;
    bool _connected;

    public Task<string?> Changing { get; private set; } = Task.FromResult<string?>(null);

    public ConnectRow(IConnections connections, AgentLink link, bool first)
    {
        InitializeComponent();
        (_connections, _tool, _connected) = (connections, link.Tool, link.Connected);
        Logo.Content = new ToolLogo(_tool, 28, standIn: true);
        ToolName.Text = _tool.ConnectsAs;
        if (first) Line.BorderThickness = new(0);
        Show(busy: false);
    }

    void OnButton(object sender, RoutedEventArgs e) => Change();

    /// <summary>Connects the tool, or disconnects one that is connected.</summary>
    public void Change() => Changing = ChangeAsync();

    async Task<string?> ChangeAsync()
    {
        Show(busy: true);
        string? problem = null;
        try
        {
            if (_connected) await _connections.DisconnectAsync(_tool);
            else await _connections.ConnectAsync(_tool);
            _connected = !_connected;
        }
        catch (Exception x) { problem = x.Message; }
        Show(busy: false, problem);
        return problem;
    }

    void Show(bool busy, string? problem = null)
    {
        State.Text = busy ? _connected ? "Disconnecting" : "Connecting" : _connected ? "Connected" : "Not connected";
        Check.Visibility = _connected && !busy ? Visibility.Visible : Visibility.Collapsed;
        Problem.Text = problem ?? "";
        Problem.Visibility = problem is null ? Visibility.Collapsed : Visibility.Visible;
        ButtonWord.Text = _connected ? "Disconnect" : "Connect";
        ButtonWord.Opacity = busy ? 0 : 1;
        Ring.IsActive = busy;
        Button.IsEnabled = !busy;
        AutomationProperties.SetName(Button, $"{ButtonWord.Text} {_tool.ConnectsAs}");
    }
}
