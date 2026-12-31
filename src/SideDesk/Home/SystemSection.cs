using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Shapes;
using SideDesk.Core;

namespace SideDesk.Home;

/// <summary>Windows or one Linux on Home: its switch, and its desktops or what it is waiting for.</summary>
sealed class SystemSection
{
    readonly IHome _home;
    readonly TextBlock _title = new() { Style = (Style)Application.Current.Resources["SubtitleTextBlockStyle"], TextLineBounds = TextLineBounds.Tight, VerticalAlignment = VerticalAlignment.Center };
    readonly TextBlock _note = new() { Style = (Style)Application.Current.Resources["SecondaryBody"], VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
    readonly ToggleSwitch _power = new() { OnContent = "", OffContent = "", MinWidth = 0, Margin = new(0, 0, -8, 0), VerticalAlignment = VerticalAlignment.Center };
    readonly Button _new, _more, _newTile;
    readonly TileGrid _tiles = new();
    readonly SystemPicture _picture = new();
    DeskSystem _system;
    bool _on;

    public SystemSection(DeskSystem system, IHome home)
    {
        (_system, _home) = (system, home);
        Id = system.Id;
        _new = new() { Style = Look("SubtleButtonStyle"), Height = 32, Padding = new(10, 0, 10, 0), Content = IconText("\uE710", "New desktop"), Flyout = Choices() };
        _more = new() { Style = Look("SubtleButtonStyle"), Width = 32, Height = 32, Padding = new(0), Content = new FontIcon { Glyph = "\uE712", FontSize = 14 }, Flyout = More() };
        AutomationProperties.SetName(_new, "New desktop on " + system.Title);
        AutomationProperties.SetName(_more, "More about " + system.Title);
        ToolTipService.SetToolTip(_more, "More");
        AutomationProperties.SetName(_power, system.Title);
        _newTile = NewTile();
        _tiles.Children.Add(_picture.Root);
        _tiles.Children.Add(_newTile);
        var head = new Grid { MinHeight = 36, ColumnSpacing = 8, Children = { new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Children = { _title, _power, _new, _more } }, _note } };
        head.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        head.ColumnDefinitions.Add(new());
        Grid.SetColumn(_note, 1);
        Root = new() { Spacing = 8, Children = { head, _tiles } };
        _power.Toggled += (_, _) => { if (_power.IsOn != _on) { var want = _power.IsOn; _power.IsOn = _on; _home.Switch(Id, want); } };
        _picture.Clicked += () => _home.Switch(Id, true);
        _picture.SecondClicked += () => _home.CheckSetup(Id);
    }

    public string Id { get; }
    public StackPanel Root { get; }
    public List<DeskTile> Tiles { get; } = [];

    static Style Look(string name) => (Style)Application.Current.Resources[name];

    static StackPanel IconText(string glyph, string text) => new()
    {
        Orientation = Orientation.Horizontal, Spacing = 8,
        Children = { new FontIcon { Glyph = glyph, FontSize = 14 }, new TextBlock { Text = text, TextLineBounds = TextLineBounds.Tight, VerticalAlignment = VerticalAlignment.Center } },
    };

    MenuFlyout Choices()
    {
        // Its own window, because the live pictures lie over everything in this one.
        var menu = new MenuFlyout { ShouldConstrainToRootBounds = false, Placement = Microsoft.UI.Xaml.Controls.Primitives.FlyoutPlacementMode.BottomEdgeAlignedLeft };
        menu.Opening += (_, _) => { menu.Items.Clear(); foreach (var item in _home.Choices(_system)) menu.Items.Add(item); };
        return menu;
    }

    MenuFlyout More()
    {
        var remove = new MenuFlyoutItem { Text = "Remove from Home", Icon = new FontIcon { Glyph = "\uE77A" } };
        remove.Click += (_, _) => _home.Remove(Id);
        return new() { ShouldConstrainToRootBounds = false, Placement = Microsoft.UI.Xaml.Controls.Primitives.FlyoutPlacementMode.BottomEdgeAlignedLeft, Items = { remove } };
    }

    Button NewTile()
    {
        var fill = new Border { Style = Look("HoverFill"), Opacity = 0 };
        var plus = new FontIcon { Glyph = "\uE710", FontSize = 20, Style = Look("QuietIcon") };
        plus.SizeChanged += (_, _) => plus.CenterPoint = new(plus.ActualSize / 2, 0);
        var box = new DeskShape { Children = { fill, new Rectangle { StrokeThickness = 1, StrokeDashArray = [4, 3], Style = Look("DashedBox") }, plus } };
        var tile = new Button { Style = Look("PictureButton"), Content = new StackPanel { Spacing = 8, Children = { box, new TextBlock { Text = "New desktop" } } } };
        AutomationProperties.SetName(tile, "New desktop on " + _system.Title);
        var menu = Choices();
        Windows.Foundation.Point? pointer = null;
        // The tile is big, so the menu opens where it was clicked and not under the tile.
        tile.Click += (_, _) => menu.ShowAt(tile, tile.FocusState != FocusState.Keyboard && pointer is { } at ? at : new(box.ActualWidth / 2, box.ActualHeight / 2 + plus.FontSize));
        tile.PointerMoved += (_, e) => pointer = e.GetCurrentPoint(tile).Position;
        tile.PointerEntered += (_, e) => { pointer = e.GetCurrentPoint(tile).Position; Hover(true); };
        tile.PointerExited += (_, _) => { pointer = null; Hover(false); };
        tile.PointerCanceled += (_, _) => Hover(false);
        return tile;

        void Hover(bool over)
        {
            fill.OpacityTransition = Motion.On ? new() { Duration = Motion.Duration } : null;
            plus.ScaleTransition = Motion.On ? new() { Duration = Motion.Duration } : null;
            fill.Opacity = over ? 1 : 0;
            plus.Scale = new(over ? 1.3f : 1);
        }
    }

    /// <param name="apart">In a column of its own, while nothing is on yet.</param>
    public void Show(DeskSystem system, IReadOnlyList<AgentView> agents, bool turningOff, bool busy, bool apart, double least, nint window, Func<AgentView, nint> source)
    {
        _system = system;
        _title.Text = system.Title;
        var on = system.State == DesktopState.On && !turningOff;
        _on = on || (!turningOff && system.State is DesktopState.WaitingForPassword or DesktopState.Starting);
        _power.IsOn = _on;
        // The password prompt can only be cancelled in Windows' own window, and a start can't be interrupted.
        _power.IsEnabled = !turningOff && !busy && system.State is not (DesktopState.WaitingForPassword or DesktopState.Starting);
        _power.Visibility = apart ? Visibility.Collapsed : Visibility.Visible;
        _new.Visibility = _newTile.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
        _more.Visibility = system.Id == DeskSystem.Windows ? Visibility.Collapsed : Visibility.Visible;
        var picture = !on && (apart || turningOff || system.State != DesktopState.Off);
        _picture.Root.Visibility = picture ? Visibility.Visible : Visibility.Collapsed;
        if (picture) _picture.Show(turningOff ? new("Turning off. The apps open there are closing.", Waiting: true) : _home.WordsFor(system), system.Wallpaper, !busy);
        else _picture.Forget();
        _note.Text = on && agents.Count == 0 ? "Agents open their own desktop here when they need one." : !on && !picture ? _home.SignInNote(system) : "";
        _tiles.Visibility = on || picture ? Visibility.Visible : Visibility.Collapsed;
        _tiles.Least = apart ? double.PositiveInfinity : least;

        if (!on) agents = [];
        foreach (var gone in Tiles.Where(t => agents.All(a => a.Key != t.Key)).ToList()) { gone.Hide(); Tiles.Remove(gone); _tiles.Children.Remove(gone.Root); }
        foreach (var agent in agents)
        {
            if (Tiles.Find(t => t.Key == agent.Key) is not { } tile)
            {
                Tiles.Add(tile = new(agent.Key));
                tile.Picked += () => _home.Pick(tile);
                tile.Closing += () => _home.Close(tile.Key);
                _tiles.Children.Insert(_tiles.Children.Count - 1, tile.Root);
            }
            tile.Show(agent, system, window, source(agent));
        }
    }
}
