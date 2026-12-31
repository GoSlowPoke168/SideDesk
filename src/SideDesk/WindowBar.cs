using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using SideDesk.Core;
using SideDesk.Manage;

namespace SideDesk;

/// <summary>The agent's open windows, like a taskbar. Windows' own one belongs to the whole desktop, which all agents share.</summary>
public sealed partial class WindowBar : UserControl
{
    readonly StackPanel _row = new() { Orientation = Orientation.Horizontal, Spacing = 4 };
    readonly StackPanel _pins = new() { Orientation = Orientation.Horizontal, Spacing = 4 };
    readonly List<(OpenWindow Window, ToggleButton Button)> _items = [];

    public WindowBar()
    {
        IsTabStop = false;
        Content = new ScrollViewer
        {
            Content = new StackPanel { Orientation = Orientation.Horizontal, Children = { _pins, _row } },
            HorizontalScrollMode = ScrollMode.Enabled, HorizontalScrollBarVisibility = ScrollBarVisibility.Hidden,
            VerticalScrollMode = ScrollMode.Disabled, VerticalScrollBarVisibility = ScrollBarVisibility.Disabled, IsTabStop = false,
        };
    }

    public event Action<long>? Picked;

    /// <summary>Starts an app; its icon is off until the start is done.</summary>
    public Func<AppChoice, Task>? Start { get; set; }

    /// <summary>The + was clicked.</summary>
    public event Action? AddWanted;

    /// <summary>Shows the icons that the user keeps, in front of the windows.</summary>
    public void ShowPins(PinnedApps pins)
    {
        _pins.Children.Clear();
        var (browser, name) = AppsFolder.Browser();
        for (var i = 0; i < pins.All.Count; i++)
        {
            var pin = pins.All[i];
            var app = pin;
            if (pin.Start == PinnedApps.Browser.Start)
            {
                if (browser is null) continue;
                app = new(name, browser, new(browser, "", Path.GetDirectoryName(browser)));
            }
            var button = NewPin(app);
            button.ContextFlyout = Menu(
                ("Move left", "\uE72B", i > 0, () => pins.Move(pin, -1)),
                ("Move right", "\uE72A", i < pins.All.Count - 1, () => pins.Move(pin, 1)),
                ("Remove icon", "\uE77A", true, () => pins.Remove(pin)));
            _pins.Children.Add(button);
        }
        var add = Small(new FontIcon { Glyph = "\uE710", FontSize = 14, Style = (Style)Application.Current.Resources["QuietIcon"] }, "Add an icon", "Add an icon");
        add.Click += (_, _) => AddWanted?.Invoke();
        _pins.Children.Add(add);
        _pins.Children.Add(Divider());

        MenuFlyout Menu(params (string Text, string Glyph, bool On, Action Do)[] entries)
        {
            // Its own window, because the live picture lies over everything in this one.
            var menu = new MenuFlyout { ShouldConstrainToRootBounds = false };
            foreach (var (text, glyph, on, change) in entries)
            {
                var entry = new MenuFlyoutItem { Text = text, Icon = new FontIcon { Glyph = glyph }, IsEnabled = on };
                entry.Click += (_, _) =>
                {
                    try { change(); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
                    ShowPins(pins);
                };
                menu.Items.Add(entry);
            }
            return menu;
        }
    }

    /// <summary>The same for a Linux desktop, whose programs have no icons here.</summary>
    public void ShowPrograms(IReadOnlyList<(LinuxPins.Kind Kind, LinuxApp App)> programs)
    {
        _pins.Children.Clear();
        foreach (var (kind, app) in programs)
            _pins.Children.Add(NewPin(new(app.Name, "", new(app.Command, "", null)), new FontIcon
            {
                Glyph = kind switch { LinuxPins.Kind.Terminal => "\uE756", LinuxPins.Kind.Files => "\uE8B7", LinuxPins.Kind.Browser => "\uE774", _ => "\uE70F" }, FontSize = 16,
            }));
        if (programs.Count > 0) _pins.Children.Add(Divider());
    }

    static Border Divider() => new() { Width = 1, Height = 16, Margin = new(4, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center, Background = (Brush)Application.Current.Resources["DividerStrokeColorDefaultBrush"] };

    static Button Small(UIElement icon, string name, string tip)
    {
        var button = new Button { Width = 36, Height = 32, Padding = new(0), Style = (Style)Application.Current.Resources["SubtleButtonStyle"], Content = icon };
        AutomationProperties.SetName(button, name);
        ToolTipService.SetToolTip(button, tip);
        ToolTipService.SetPlacement(button, PlacementMode.Bottom);
        return button;
    }

    Button NewPin(AppChoice app, UIElement? icon = null)
    {
        var button = Small(icon ?? new AppIcon { Width = 20, Height = 20, App = app }, "Open " + app.Name, app.Name);
        button.Click += async (_, _) =>
        {
            (button.IsEnabled, button.Opacity) = (false, 0.4);
            if (Start is { } start) await start(app);
            (button.IsEnabled, button.Opacity) = (true, 1);
        };
        return button;
    }

    /// <param name="windows">The one in front comes first. Buttons keep their places, whichever that is.</param>
    public void Show(IReadOnlyList<OpenWindow> windows)
    {
        foreach (var gone in _items.Where(i => windows.All(w => w.Id != i.Window.Id)).ToList()) { _items.Remove(gone); _row.Children.Remove(gone.Button); }
        foreach (var window in windows)
        {
            var at = _items.FindIndex(i => i.Window.Id == window.Id);
            if (at < 0) { _items.Add((window, NewButton(window))); _row.Children.Add(_items[^1].Button); }
            else if (_items[at].Window != window) { Describe(_items[at].Button, window); _items[at] = (window, _items[at].Button); }
        }
        Mark(windows.Count > 0 ? windows[0].Id : 0);
    }

    void Mark(long front)
    {
        foreach (var (window, button) in _items) button.IsChecked = window.Id == front;
    }

    ToggleButton NewButton(OpenWindow window)
    {
        var icon = new ProgramIcon(window.Program);
        var title = new TextBlock { MaxWidth = 160, TextLineBounds = TextLineBounds.Tight, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
        var button = new ToggleButton
        {
            Height = 32, Padding = new(10, 0, 12, 0), VerticalAlignment = VerticalAlignment.Center,
            Content = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Children = { icon, title } },
        };
        ToolTipService.SetPlacement(button, PlacementMode.Bottom);
        button.Click += (_, _) => { Mark(window.Id); Picked?.Invoke(window.Id); };
        Describe(button, window);
        return button;
    }

    static void Describe(ToggleButton button, OpenWindow window)
    {
        ((TextBlock)((StackPanel)button.Content).Children[1]).Text = window.Title;
        AutomationProperties.SetName(button, window.Title);
        ToolTipService.SetToolTip(button, window.Title);
    }
}

/// <summary>A program's own icon, or a plain window when it has none.</summary>
sealed partial class ProgramIcon : UserControl
{
    public ProgramIcon(string? program)
    {
        Width = Height = 16;
        IsTabStop = false;
        VerticalAlignment = VerticalAlignment.Center;
        Content = new FontIcon { Glyph = "\uE737", FontSize = 14, Style = (Style)Application.Current.Resources["QuietIcon"] };
        Loaded += async (_, _) =>
        {
            if (program is not null && await ToolIcons.OfProgramAsync(program, (int)Math.Round(16 * XamlRoot.RasterizationScale)) is { } icon) Content = new Image { Source = icon };
        };
    }
}
