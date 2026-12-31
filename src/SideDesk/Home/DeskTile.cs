using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using SideDesk.Core;
using SideDesk.Core.Engine;
using SideDesk.Live;

namespace SideDesk.Home;

/// <summary>One desktop on Home: its live picture, drawn by Windows above all XAML, and who uses it.</summary>
sealed class DeskTile
{
    readonly Button _open;
    readonly DeskShape _shape = new();
    readonly Border _frame = new() { BorderThickness = new(1) }, _ring = new() { BorderThickness = new(2), Margin = new(-3), Visibility = Visibility.Collapsed };
    readonly Image _still = new() { Stretch = Stretch.Fill, Visibility = Visibility.Collapsed };
    readonly Grid _mark = new() { Width = 20, Height = 20 };
    readonly TextBlock _name = new() { Style = Look("BodyStrongTextBlockStyle"), TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis };
    readonly TextBlock _words = new() { Style = Look("SecondaryBody"), TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis };
    readonly Button _close = new() { Style = Look("SubtleButtonStyle"), Width = 28, Height = 28, Padding = new(0), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom, Content = new FontIcon { Glyph = "\uE711", FontSize = 12 } };
    Thumbnail? _live;
    PixelRect _at;
    string? _marked;
    bool _suspended;

    public DeskTile(string key)
    {
        Key = key;
        _frame.Style = Look("PictureFrame");
        foreach (var part in new UIElement[] { _ring, _frame, _still }) _shape.Children.Add(part);
        var words = new Grid { Height = 28, Margin = new(0, 0, 36, 0), ColumnSpacing = 8, Children = { _mark, _name, _words } };
        words.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        words.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        words.ColumnDefinitions.Add(new());
        Grid.SetColumn(_name, 1);
        Grid.SetColumn(_words, 2);
        foreach (var part in new FrameworkElement[] { _mark, _name, _words }) part.VerticalAlignment = VerticalAlignment.Center;
        var open = new Button { Style = Look("PictureButton"), Content = new StackPanel { Spacing = 4, Children = { _shape, words } } };
        open.Click += (_, _) => Picked?.Invoke();
        _close.Click += (_, _) => Closing?.Invoke();
        (_open, Root) = (open, new() { VerticalAlignment = VerticalAlignment.Top, Children = { open, _close } });
        // The picture covers whatever is under it, so only what is around it can answer the pointer.
        Root.PointerEntered += (_, _) => Ring(hover: true);
        Root.PointerExited += (_, _) => Ring(hover: false);
    }

    public string Key { get; }
    public Grid Root { get; }
    public event Action? Picked, Closing;

    /// <summary>The picture inside the window, in its pixels.</summary>
    public PixelRect At => _at;

    bool _needs;

    static Style Look(string name) => (Style)Application.Current.Resources[name];

    public void Show(AgentView agent, DeskSystem system, nint window, nint source)
    {
        var place = " on " + AgentWords.Short(system.Title);
        var name = agent.Name.Replace(place, "");
        _needs = agent.State == AgentState.NeedsYou;
        _name.Text = name;
        _words.Text = _needs ? agent.Help is { Length: > 0 } help ? help : "Needs you" : agent.Own ? agent.Headline : agent.Detail;
        _words.Style = Look(_needs ? "CautionBody" : "SecondaryBody");
        ToolTipService.SetToolTip(_words, _words.Text);
        AutomationProperties.SetName(_open, $"Open {name}{place}, {_words.Text}");
        AutomationProperties.SetName(_close, $"Close {name}{place}");
        ToolTipService.SetToolTip(_close, "Close desktop");
        Ring(hover: false);
        if (_marked != (_marked = agent.Own ? "" : agent.Tool ?? "?"))
        {
            _mark.Children.Clear();
            _mark.Children.Add(agent.Own ? new FontIcon { Glyph = "\uE7F4", FontSize = 18, Style = Look("QuietIcon") } : new ToolLogo(AgentTools.ById(agent.Tool), 20, standIn: true));
        }
        if (_live is { } live && live.Source == source && live.Tile == agent.Tile) return;
        _live?.Dispose();
        _live = Thumbnail.Create(window, source, agent.Tile);
    }

    void Ring(bool hover)
    {
        _ring.Visibility = _needs || hover ? Visibility.Visible : Visibility.Collapsed;
        _ring.Style = Look(_needs ? "NeedsRing" : "HoverRing");
    }

    /// <param name="content">Where XAML's content starts inside the window.</param>
    /// <param name="view">What of the window Home fills.</param>
    public void Place(POINT content, PixelRect view, double scale, bool visible)
    {
        if (_shape.ActualWidth <= 0 || _live is null) return;
        var origin = _shape.TransformToVisual(null).TransformPoint(default);
        _at = Fit.Picture(origin.X, origin.Y, _shape.ActualWidth, _shape.ActualHeight, scale);
        if (_live.Place(_at with { X = _at.X + content.X, Y = _at.Y + content.Y }, 1, visible && !_suspended, view with { X = view.X + content.X, Y = view.Y + content.Y })) return;
        // Gone with its source window; the next Show registers the new one.
        Hide();
    }

    /// <summary>A still picture instead of the live one, so that a dialog can be seen above it.</summary>
    public async Task SuspendAsync(byte[]? still)
    {
        _suspended = true;
        if (still is null) return;
        var image = new BitmapImage { DecodePixelWidth = Math.Max(1, _at.Width) };
        using var stream = new MemoryStream(still).AsRandomAccessStream();
        await image.SetSourceAsync(stream);
        if (!_suspended) return;
        _still.Source = image;
        _still.Visibility = Visibility.Visible;
    }

    public void Resume()
    {
        _suspended = false;
        _still.Visibility = Visibility.Collapsed;
        _still.Source = null;
    }

    public void Hide()
    {
        _live?.Dispose();
        _live = null;
    }
}
