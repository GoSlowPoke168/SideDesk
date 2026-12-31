using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;
using Windows.ApplicationModel.DataTransfer;

namespace SideDesk.Manage;

/// <summary>Shows which AI tools on this PC can use the agent desktop, and connects them.</summary>
public sealed partial class ConnectDialog : ContentDialog
{
    readonly IConnections _connections;

    public ConnectDialog(IConnections connections)
    {
        _connections = connections;
        InitializeComponent();
        this.MatchApp();
        Setup.Text = connections.OtherSetup;
        Other.Expanding += (_, _) => ShowSection();
        Loaded += (_, _) => { if (Other.IsExpanded) ShowSection(); };
    }

    /// <summary>Changes that still go on. Each returns what went wrong.</summary>
    public IReadOnlyList<Task<string?>> Unfinished => [.. Rows.Children.OfType<ConnectRow>().Select(r => r.Changing).Where(t => !t.IsCompleted)];

    /// <param name="now">The id of a tool to start connecting at once.</param>
    public async Task ShowAsync(XamlRoot root, string? now = null, bool other = false)
    {
        IReadOnlyList<AgentLink> links;
        try { links = await _connections.ListAsync(); }
        catch (Exception x) when (x is IOException or UnauthorizedAccessException or InvalidOperationException) { links = []; }

        foreach (var link in links)
        {
            var row = new ConnectRow(_connections, link, first: Rows.Children.Count == 0);
            Rows.Children.Add(row);
            if (link.Tool.Id == now) row.Change();
        }
        if (links.Count == 0)
        {
            Intro.Text = "SideDesk didn't find an AI tool that it knows on this PC. You can still connect any tool that supports MCP servers.";
            Card.Visibility = RestartNote.Visibility = Visibility.Collapsed;
        }
        Other.IsExpanded = other || links.Count == 0;

        XamlRoot = root;
        RequestedTheme = ((FrameworkElement)root.Content).ActualTheme;
        await ShowAsync();
    }

    /// <summary>In a small window the section opens below the visible part. It has its full height only after it has slid open.</summary>
    async void ShowSection()
    {
        await Task.Delay(400);
        Body.ChangeView(null, Body.ScrollableHeight, null);
    }

    async void OnCopy(object sender, RoutedEventArgs e)
    {
        var data = new DataPackage();
        data.SetText(_connections.OtherSetup);
        // Flush keeps the text after SideDesk is closed.
        try { Clipboard.SetContent(data); Clipboard.Flush(); }
        // Another program can hold the clipboard for a moment.
        catch (System.Runtime.InteropServices.COMException) { Copy.Content = "Try again"; return; }
        Copy.Content = "Copied";
        await Task.Delay(2000);
        Copy.Content = "Copy";
    }
}
