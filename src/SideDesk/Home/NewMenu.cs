using System.Text.RegularExpressions;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;

namespace SideDesk.Home;

enum NewKind { Empty, Terminal, Full }

/// <summary>Everything that can be opened, under the system that it opens on.</summary>
sealed partial class NewMenu
{
    /// <summary>The site of a web address; the rest can be private.</summary>
    [GeneratedRegex(@"https?://([^/\s,?#]+)[^\s,]*", RegexOptions.IgnoreCase)] private static partial Regex Address();

    static readonly int LogoPixels = 32;

    readonly Action<string> _app;
    readonly Action<string, NewKind> _desktop;

    /// <summary>The choices of one system.</summary>
    public NewMenu(DeskSystem system, IRecents recents, Action<string> app, Action<string, NewKind> desktop, Action task, Action<RecentDesk> reopen)
    {
        (_app, _desktop) = (app, desktop);
        Items.Add(Item("Give an agent a task", "\uE8F2", task));
        Items.Add(Recent(recents, r => r.System == system.Id, reopen, clear: false));
        Items.Add(new MenuFlyoutSeparator());
        Add(system);
    }

    public NewMenu(IReadOnlyList<DeskSystem> systems, IRecents recents, Action<string> app, Action<string, NewKind> desktop, Action task, Action addLinux, Action<RecentDesk> reopen)
    {
        (_app, _desktop) = (app, desktop);
        Items.Add(Item("Give an agent a task", "\uE8F2", task));
        // A desktop of a Linux that was removed from Home has nowhere to open.
        Items.Add(Recent(recents, r => r.Session is not null || systems.Any(s => s.Id == r.System), reopen, clear: true));
        foreach (var system in systems)
        {
            Items.Add(new MenuFlyoutSeparator());
            Items.Add(new MenuFlyoutItem
            {
                Style = (Style)Application.Current.Resources["MenuHeading"], Text = system.Title,
                KeyboardAcceleratorTextOverride = system.State == DesktopState.On ? "" : "Off, turns on first",
            });
            Add(system);
        }
        Items.Add(new MenuFlyoutSeparator());
        Items.Add(Item(systems.Count > 1 ? "Add another Linux" : "Add Linux", "\uE710", addLinux));
    }

    public List<MenuFlyoutItemBase> Items { get; } = [];

    void Add(DeskSystem system)
    {
        Items.Add(Item("Open an app", "\uECAA", () => _app(system.Id)));
        if (system.Id == DeskSystem.Windows) { Items.Add(Item("Empty desktop", "\uE7F4", () => _desktop(system.Id, NewKind.Empty))); return; }
        Items.Add(Item("Terminal", "\uE756", () => _desktop(system.Id, NewKind.Terminal)));
        Items.Add(Item("Full desktop", "\uE7F4", () => _desktop(system.Id, NewKind.Full), "Taskbar and menu"));
    }

    static MenuFlyoutItem Item(string text, string glyph, Action click, string note = "")
    {
        var item = new MenuFlyoutItem { Text = text, Icon = new FontIcon { Glyph = glyph }, KeyboardAcceleratorTextOverride = note };
        item.Click += (_, _) => click();
        return item;
    }

    static MenuFlyoutSubItem Recent(IRecents recents, Func<RecentDesk, bool> offered, Action<RecentDesk> reopen, bool clear)
    {
        var menu = new MenuFlyoutSubItem { Text = "Recently closed", Icon = new FontIcon { Glyph = "\uE81C" } };
        List<RecentDesk> closed = [.. recents.Closed.Where(offered)];
        menu.IsEnabled = closed.Count > 0;
        foreach (var recent in closed)
        {
            var item = Item(recent.Title.Length > 0 && recent.Title != recent.Name ? $"{recent.Name}: {Short(Address().Replace(recent.Title, "$1"))}" : recent.Name, "\uE7F4", () => reopen(recent), Ago(DateTimeOffset.Now - recent.LastUsed));
            if (AgentTools.ById(recent.Tool) is { } tool) _ = DressAsync(item, tool);
            ToolTipService.SetToolTip(item, recent.Session is { } session ? $"Continue this chat in {session.Folder}" : "Open this desktop and its apps again");
            menu.Items.Add(item);
        }
        // It would clear the other systems' entries too.
        if (closed.Count == 0 || !clear) return menu;
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(Item("Clear this list", "\uE74D", recents.Clear));
        return menu;

        static string Short(string text) => text.Length > 44 ? text[..43].TrimEnd() + "\u2026" : text;
    }

    static string Ago(TimeSpan time) => time.TotalMinutes < 1 ? "Just now" : time.TotalHours < 1 ? $"{(int)time.TotalMinutes} min ago" : time.TotalDays < 1 ? $"{(int)time.TotalHours} h ago" : (int)time.TotalDays == 1 ? "Yesterday" : $"{(int)time.TotalDays} days ago";

    static async Task DressAsync(MenuFlyoutItem item, AgentTool tool)
    {
        if (await ToolIcons.GetAsync(tool, LogoPixels, Application.Current.RequestedTheme == ApplicationTheme.Light) is { } logo) item.Icon = new ImageIcon { Source = logo };
    }
}
