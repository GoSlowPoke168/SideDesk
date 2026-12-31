using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.System;
using SideDesk.Core;
using SideDesk.Live;

namespace SideDesk.Home;

/// <summary>What Home asks of its window.</summary>
interface IHome
{
    void Pick(DeskTile tile);
    void Close(string key);
    void Switch(string system, bool on);
    void Remove(string system);
    void CheckSetup(string system);
    void AddLinux();
    IEnumerable<MenuFlyoutItemBase> Choices(DeskSystem system);
    Words WordsFor(DeskSystem system);
    string SignInNote(DeskSystem system);
}

/// <summary>Every desktop at once, live, under the system it runs on.</summary>
sealed partial class HomePage : UserControl
{
    const double WheelStep = 0.9;

    readonly IHome _home;
    readonly nint _window;
    readonly TextBlock _summary = new() { VerticalAlignment = VerticalAlignment.Center, TextWrapping = TextWrapping.Wrap };
    readonly Button _showMe, _addLinux;
    readonly TileGrid _sections = new() { Gap = 28, Fill = true };
    readonly StackPanel _noLinux;
    readonly ScrollViewer _scroll;
    ScrollBar? _bar;
    readonly Dictionary<string, SystemSection> _of = [];
    AgentView? _needy;
    bool _visible, _suspended, _ticking;
    double _rollFrom, _rollTo, _rollStart;

    public HomePage(IHome home, nint window)
    {
        (_home, _window) = (home, window);
        IsTabStop = false;
        _showMe = new() { Height = 32, Content = "Show me", ContentTemplate = Label, VerticalAlignment = VerticalAlignment.Center };
        _showMe.Click += (_, _) => { if (_needy is { } agent && Tiles.FirstOrDefault(t => t.Key == agent.Key) is { } tile) _home.Pick(tile); };
        _addLinux = new()
        {
            Style = Look("SubtleButtonStyle"), Height = 32, Padding = new(10, 0, 10, 0),
            Content = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Children = { new FontIcon { Glyph = "\uE710", FontSize = 14 }, new TextBlock { Text = "Add Linux", TextLineBounds = TextLineBounds.Tight, VerticalAlignment = VerticalAlignment.Center } } },
        };
        AutomationProperties.SetName(_addLinux, "Add Linux");
        _addLinux.Click += (_, _) => _home.AddLinux();
        AutomationProperties.SetLiveSetting(_summary, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);

        var top = new Grid { ColumnSpacing = 12, MinHeight = 32, Children = { new StackPanel { Orientation = Orientation.Horizontal, Spacing = 12, Children = { _summary, _showMe } }, _addLinux } };
        top.ColumnDefinitions.Add(new());
        top.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        Grid.SetColumn(_addLinux, 1);
        _noLinux = NoLinux();
        var page = new StackPanel { Spacing = 16, Padding = new(32, 16, 32, 32), Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent), Children = { Notice, top, _sections } };
        page.ManipulationMode = ManipulationModes.TranslateY | ManipulationModes.TranslateInertia;
        page.ManipulationDelta += OnPan;
        page.BringIntoViewRequested += OnShow;
        page.KeyDown += OnKey;
        // Windows would let a finger pull the page past its end without a word, and the pictures would stay behind.
        _scroll = new() { Content = page, HorizontalScrollMode = ScrollMode.Disabled, VerticalScrollMode = ScrollMode.Disabled, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, IsTabStop = false };
        _scroll.ViewChanged += (_, _) =>
        {
            if (_scroll.VerticalScrollMode == ScrollMode.Enabled && _rollFrom == _rollTo) _rollFrom = _rollTo = _scroll.VerticalOffset;
            Tick();
        };
        _scroll.PointerWheelChanged += OnWheel;
        _scroll.Loaded += (_, _) =>
        {
            if (_bar is not null || (_bar = BarOf(_scroll)) is null) return;
            var over = false;
            _bar.PointerMoved += (_, _) => { over = true; _scroll.VerticalScrollMode = ScrollMode.Enabled; };
            _bar.PointerExited += (_, e) => { over = false; if (!e.GetCurrentPoint(null).Properties.IsLeftButtonPressed) _scroll.VerticalScrollMode = ScrollMode.Disabled; };
            _bar.PointerCaptureLost += (_, _) => { if (!over) _scroll.VerticalScrollMode = ScrollMode.Disabled; };
        };
        Content = _scroll;
        LayoutUpdated += (_, _) => { if (_visible && !_ticking) Place(); };
    }

    public InfoBar Notice { get; } = new() { Visibility = Visibility.Collapsed };

    public IEnumerable<DeskTile> Tiles => _of.Values.SelectMany(s => s.Tiles);

    /// <summary>Whether the pictures are drawn; none are while the window is hidden or shows one desktop.</summary>
    public bool Drawn { set { if (value == _visible) return; _visible = value; Place(); } }

    static Style Look(string name) => (Style)Application.Current.Resources[name];
    static DataTemplate Label => (DataTemplate)Application.Current.Resources["ButtonLabel"];

    StackPanel NoLinux()
    {
        var add = new Button { Height = 32, MinWidth = 104, Content = "Add Linux", ContentTemplate = Label, HorizontalAlignment = HorizontalAlignment.Center };
        add.Click += (_, _) => _home.AddLinux();
        var box = new DeskShape
        {
            Children =
            {
                new Rectangle { StrokeThickness = 1, StrokeDashArray = [4, 3], Style = Look("DashedBox") },
                new StackPanel
                {
                    Spacing = 14, Margin = new(24, 12, 24, 12), VerticalAlignment = VerticalAlignment.Center,
                    Children = { new TextBlock { Text = "Give your agents Linux desktops too. They run in WSL, a part of Windows that SideDesk can set up for you.", TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, MaxWidth = 340 }, add },
                },
            },
        };
        return new() { Spacing = 8, Children = { new Grid { MinHeight = 36, Children = { new TextBlock { Text = "Linux", Style = Look("SubtitleTextBlockStyle"), VerticalAlignment = VerticalAlignment.Center } } }, box } };
    }

    public void Show(DesktopSnapshot now, IReadOnlySet<string> turningOff, IReadOnlySet<string> turningOn)
    {
        var on = now.Systems.Count(s => s.State == DesktopState.On && !turningOff.Contains(s.Id));
        // One that starts or turns off counts as on, so that nothing changes its size when it is done.
        var up = now.Systems.Count(s => s.State is DesktopState.On or DesktopState.Starting or DesktopState.WaitingForPassword || turningOff.Contains(s.Id));
        var apart = up == 0;
        _sections.Least = apart ? 340 : double.PositiveInfinity;
        // Fewer desktops leave more room for each.
        var least = up > 2 ? 250 : up == 2 || now.Agents.Count > 1 ? 330 : 460;

        foreach (var gone in _of.Values.Where(s => now.Systems.All(n => n.Id != s.Id)).ToList()) { foreach (var tile in gone.Tiles) tile.Hide(); _of.Remove(gone.Id); _sections.Children.Remove(gone.Root); }
        foreach (var system in now.Systems)
        {
            if (!_of.TryGetValue(system.Id, out var section))
            {
                _of[system.Id] = section = new(system, _home);
                _sections.Children.Insert(_of.Count - 1, section.Root);
            }
            section.Show(system, [.. now.Agents.Where(a => a.System == system.Id)], turningOff.Contains(system.Id), turningOn.Contains(system.Id), apart, least, _window, now.SourceOf);
        }
        var offer = apart && now.Systems.Count == 1;
        if (offer != _sections.Children.Contains(_noLinux)) { if (offer) _sections.Children.Add(_noLinux); else _sections.Children.Remove(_noLinux); }
        _addLinux.Visibility = offer ? Visibility.Collapsed : Visibility.Visible;

        var agents = now.Agents.Where(a => !a.Own && !turningOff.Contains(a.System) && now.Systems.Any(s => s.Id == a.System && s.State == DesktopState.On)).ToList();
        var needy = agents.Where(a => a.State == AgentState.NeedsYou).ToList();
        _needy = needy.FirstOrDefault();
        _showMe.Visibility = _needy is null ? Visibility.Collapsed : Visibility.Visible;
        var working = agents.Count(a => a.State == AgentState.Working);
        var text = apart && now.Systems.All(s => s.State is DesktopState.Off or DesktopState.SettingDisabled) ? "Everything is off. Agents can still chat and write code, but they can't open or click anything."
            : needy.Count > 1 ? $"{needy.Count} agents need you." : _needy is not null ? $"{_needy.Name} needs you."
            : working > 0 ? working == 1 ? "1 agent is working." : $"{working} agents are working."
            : on > 0 ? "No agent is working right now." : "";
        if (_summary.Text != text) _summary.Text = text;
        Place();
    }

    void Place()
    {
        if (XamlRoot is not { } root || ActualWidth <= 0) return;
        var scale = root.RasterizationScale;
        var origin = TransformToVisual(null).TransformPoint(default);
        var view = new PixelRect((int)Math.Round(origin.X * scale), (int)Math.Round(origin.Y * scale), (int)(ActualWidth * scale), (int)(ActualHeight * scale));
        var content = LiveView.ContentOrigin(_window, root);
        foreach (var tile in Tiles) tile.Place(content, view, scale, _visible && !_suspended);
    }

    // ---- scrolling: Windows moves the pictures and XAML the rest, so both follow the same clock ----

    void OnWheel(object sender, PointerRoutedEventArgs e)
    {
        var wheel = e.GetCurrentPoint(this).Properties;
        if (wheel.IsHorizontalMouseWheel || _scroll.ScrollableHeight <= 0) return;
        e.Handled = true;
        // A touchpad sends many small steps, which are smooth as they are.
        Roll(-wheel.MouseWheelDelta * WheelStep, ease: wheel.MouseWheelDelta % 120 == 0);
    }

    void OnKey(object sender, KeyRoutedEventArgs e)
    {
        const double line = 48;
        var view = _scroll.ViewportHeight - line;
        double? by = e.Key switch
        {
            VirtualKey.PageDown => view, VirtualKey.PageUp => -view, VirtualKey.Down => line, VirtualKey.Up => -line,
            VirtualKey.End => _scroll.ScrollableHeight, VirtualKey.Home => -_scroll.ScrollableHeight, _ => null,
        };
        if (by is not { } far || _scroll.ScrollableHeight <= 0) return;
        e.Handled = true;
        Roll(far, ease: true);
    }

    void OnPan(object sender, ManipulationDeltaRoutedEventArgs e)
    {
        if (e.PointerDeviceType == Microsoft.UI.Input.PointerDeviceType.Mouse) return;
        e.Handled = true;
        Roll(-e.Delta.Translation.Y, ease: false);
        if (e.IsInertial && (_rollTo <= 0 || _rollTo >= _scroll.ScrollableHeight)) e.Complete();
    }

    /// <summary>It works only while the page's own scrolling is on.</summary>
    static ScrollBar? BarOf(DependencyObject part)
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(part); i++)
        {
            var child = VisualTreeHelper.GetChild(part, i);
            if ((child as ScrollBar is { Orientation: Orientation.Vertical } bar ? bar : child is UserControl or TileGrid ? null : BarOf(child)) is { } found) return found;
        }
        return null;
    }

    /// <summary>The focus moved to something, or a system was added, outside the visible part.</summary>
    void OnShow(UIElement page, BringIntoViewRequestedEventArgs e)
    {
        e.Handled = true;
        const double around = 16;
        var top = e.TargetElement.TransformToVisual(page).TransformPoint(new(0, e.TargetRect.Y)).Y - around;
        var end = top + e.TargetRect.Height + 2 * around - _scroll.ViewportHeight;
        var now = _scroll.VerticalOffset;
        if (top < now || end > now) RollTo(top < now ? top : Math.Min(top, end), ease: true);
    }

    void Roll(double by, bool ease) => RollTo((_ticking ? _rollTo : _scroll.VerticalOffset) + by, ease);

    void RollTo(double to, bool ease)
    {
        _rollFrom = _scroll.VerticalOffset;
        _rollTo = Math.Clamp(to, 0, _scroll.ScrollableHeight);
        _rollStart = ease && Motion.On ? Motion.Now : 0;
        Tick();
    }

    double _seen = -1;

    void Tick()
    {
        if (_ticking) return;
        _ticking = true;
        CompositionTarget.Rendering += OnFrame;
    }

    void OnFrame(object? sender, object e)
    {
        // Windows moves a picture at once but the page only with its next frame, so the pictures go where the page was last drawn.
        Place();
        var t = Math.Min(1, (Motion.Now - _rollStart) / Motion.Duration.TotalMilliseconds);
        if (_rollTo != _rollFrom) _scroll.ChangeView(null, _rollFrom + (_rollTo - _rollFrom) * Motion.EaseOut(t), null, disableAnimation: true);
        if (t >= 1) _rollFrom = _rollTo;
        var still = _seen == _scroll.VerticalOffset;
        _seen = _scroll.VerticalOffset;
        if (t < 1 || !still) return;
        _ticking = false;
        CompositionTarget.Rendering -= OnFrame;
    }

    /// <summary>Scrolls to a system that was added below the visible part.</summary>
    public void Reveal(string system)
    {
        if (!_of.TryGetValue(system, out var section)) return;
        UpdateLayout();
        section.Root.StartBringIntoView();
    }

    // ---- dialogs ----

    public async Task SuspendAsync(Func<string, Task<byte[]?>> still)
    {
        var tiles = Tiles.ToList();
        var all = Task.WhenAll(tiles.Select(async tile =>
        {
            byte[]? picture = null;
            try { var taking = still(tile.Key); if (await Task.WhenAny(taking, Task.Delay(600)) == taking) picture = await taking; } catch { }
            await tile.SuspendAsync(picture);
        }));
        await all;
        await Task.Delay(32);
        _suspended = true;
        Place();
    }

    public void Resume()
    {
        _suspended = false;
        foreach (var tile in Tiles) tile.Resume();
        Place();
    }
}
