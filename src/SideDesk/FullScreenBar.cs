using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using SideDesk.Core;

namespace SideDesk;

/// <summary>Comes down from the top edge in full screen, with the other desktops, the open windows and the way out.</summary>
sealed class FullScreenBar
{
    const double Edge = 2;
    static readonly TimeSpan Rest = TimeSpan.FromMilliseconds(200), Linger = TimeSpan.FromMilliseconds(500), Greeting = TimeSpan.FromSeconds(3);

    readonly FrameworkElement _root;
    readonly Action<string> _pick;
    readonly StackPanel _desks = new() { Orientation = Orientation.Horizontal, Spacing = 4 };
    readonly Border _windows = new() { Margin = new(0, 6, 0, 0), HorizontalAlignment = HorizontalAlignment.Center, Visibility = Visibility.Collapsed };
    readonly Border _bar;
    // A window of its own, because the live picture lies over everything in this one.
    readonly Popup _popup = new() { ShouldConstrainToRootBounds = false };
    readonly DispatcherTimer _clock = new();
    List<(string, string, string?, AgentState, bool)> _shown = [];
    bool _full, _over, _opening;

    public FullScreenBar(FrameworkElement root, Action exit, Action<string> pick)
    {
        (_root, _pick) = (root, pick);
        var leave = new Button { Height = 32, Content = "Exit full screen", ContentTemplate = (DataTemplate)Application.Current.Resources["ButtonLabel"] };
        ToolTipService.SetToolTip(leave, "Ctrl+Alt+Home");
        leave.Click += (_, _) => exit();
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, HorizontalAlignment = HorizontalAlignment.Center, Children = { _desks, leave } };
        _bar = new() { Style = (Style)Application.Current.Resources["EdgeBar"], Child = new StackPanel { Children = { row, _windows } } };
        _popup.Child = _bar;
        _bar.SizeChanged += (_, _) => Center();
        _root.SizeChanged += (_, _) => Center();
        _bar.PointerEntered += (_, _) => { _over = true; _clock.Stop(); };
        _bar.PointerExited += (_, _) => { _over = false; Wait(Linger, opening: false); };
        _root.AddHandler(UIElement.PointerMovedEvent, new PointerEventHandler(OnMoved), handledEventsToo: true);
        _clock.Tick += (_, _) =>
        {
            _clock.Stop();
            if (_opening) Open();
            else if (!_over) _popup.IsOpen = false;
        };
    }

    /// <summary>Full screen begins; the bar shows for a moment, so that it can be found again.</summary>
    public void Take(UIElement windows)
    {
        _full = true;
        _windows.Child = windows;
        Open();
        Wait(Greeting, opening: false);
    }

    public void Release()
    {
        _full = _over = false;
        _clock.Stop();
        _popup.IsOpen = false;
        _windows.Child = null;
    }

    public bool HasWindows { set => _windows.Visibility = value ? Visibility.Visible : Visibility.Collapsed; }

    public void Show(IReadOnlyList<AgentView> agents, string? open)
    {
        // Buttons that are made anew under the pointer would lose the click.
        List<(string, string, string?, AgentState, bool)> now = [.. agents.Select(a => (a.Key, a.Name, a.Tool, a.State, a.Key == open))];
        if (!_full || now.SequenceEqual(_shown)) return;
        _shown = now;
        _desks.Children.Clear();
        foreach (var agent in agents)
        {
            var mark = new AgentMark();
            mark.Show(agent.Tool, agent.Name);
            var dot = new StateDot();
            dot.Show(agent.State);
            var desk = new ToggleButton { Height = 32, Padding = new(10, 0, 12, 0), IsChecked = agent.Key == open, Content = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Children = { dot, mark } } };
            AutomationProperties.SetName(desk, agent.Name);
            desk.Click += (_, _) => { desk.IsChecked = true; _pick(agent.Key); };
            _desks.Children.Add(desk);
        }
    }

    void OnMoved(object sender, PointerRoutedEventArgs e)
    {
        if (!_full || _popup.IsOpen) return;
        var at = e.GetCurrentPoint(_root);
        // Resting there, so that passing on the way to a menu at the top of the desktop doesn't call it.
        if (at.Position.Y > Edge || at.Properties.IsLeftButtonPressed) { if (_opening) _clock.Stop(); _opening = false; }
        else if (!_opening) Wait(Rest, opening: true);
    }

    void Wait(TimeSpan time, bool opening)
    {
        _clock.Stop();
        (_clock.Interval, _opening) = (time, opening);
        _clock.Start();
    }

    void Open()
    {
        _opening = false;
        _popup.XamlRoot ??= _root.XamlRoot;
        _bar.RequestedTheme = _root.ActualTheme;
        _popup.IsOpen = true;
        Center();
        Motion.Enter(_bar, fromY: -16);
        Wait(Greeting, opening: false);
    }

    void Center() => _popup.HorizontalOffset = Math.Max(0, (_root.ActualWidth - _bar.ActualWidth) / 2);
}
