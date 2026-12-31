using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;

namespace SideDesk;

/// <summary>A tool's own logo, redrawn for the screen's scaling and the theme.</summary>
public sealed partial class ToolLogo : UserControl
{
    readonly Image _image = new();
    readonly AgentTool? _tool;
    readonly bool _standIn;
    int _load;

    /// <param name="standIn">Show a terminal symbol when there is no logo, so that a list stays aligned.</param>
    public ToolLogo(AgentTool? tool, double size, bool standIn = false)
    {
        (_tool, _standIn) = (tool, standIn);
        Width = Height = size;
        VerticalAlignment = VerticalAlignment.Center;
        IsTabStop = false;
        Content = _image;
        AutomationProperties.SetAccessibilityView(this, AccessibilityView.Raw);
        Loaded += (_, _) => { XamlRoot.Changed += OnRoot; Load(); };
        Unloaded += (_, _) => { if (XamlRoot is { } root) root.Changed -= OnRoot; };
        ActualThemeChanged += (_, _) => Load();
    }

    /// <summary>Whether the tool turned out to have a logo. Raised again after a change of scaling or theme.</summary>
    public event Action<bool>? Settled;

    void OnRoot(XamlRoot sender, XamlRootChangedEventArgs args) => Load();

    async void Load()
    {
        if (XamlRoot is not { } root) return;
        var load = ++_load;
        var logo = _tool is null ? null : await ToolIcons.GetAsync(_tool, (int)Math.Round(Width * root.RasterizationScale), ActualTheme == ElementTheme.Light);
        if (load != _load) return;
        if (logo is not null) (Content, _image.Source) = (_image, logo);
        else if (_standIn) Content = new FontIcon { Glyph = "\uE756", FontSize = Width * 0.8, Style = (Style)Application.Current.Resources["QuietIcon"] };
        Settled?.Invoke(logo is not null);
    }
}

/// <summary>Stands for an agent where its name is not written out: its tool's logo, or the name when there is none.</summary>
public sealed partial class AgentMark : UserControl
{
    readonly StackPanel _row = new() { Orientation = Orientation.Horizontal, Spacing = 5 };
    readonly TextBlock _name = new() { FontSize = 14, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, MaxWidth = 150, TextLineBounds = TextLineBounds.Tight, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
    ToolLogo? _logo;
    AgentTool? _tool;
    string _full = "";

    public AgentMark()
    {
        Content = _row;
        VerticalAlignment = VerticalAlignment.Center;
        IsTabStop = false;
        _row.Children.Add(_name);
    }

    public void Show(string? toolId, string name)
    {
        var tool = AgentTools.ById(toolId);
        if (tool?.Id != _tool?.Id)
        {
            if (_logo is not null) _row.Children.Remove(_logo);
            (_tool, _logo) = (tool, null);
            if (tool is not null)
            {
                var logo = _logo = new(tool, 20);
                _row.Children.Insert(0, logo);
                logo.Settled += has => { logo.Visibility = has ? Visibility.Visible : Visibility.Collapsed; ShowName(); };
            }
        }
        _full = name;
        ShowName();
    }

    void ShowName()
    {
        // A second agent of the same tool is told apart by its number: "Claude 2".
        _name.Text = _logo is { Visibility: Visibility.Visible } && _full.StartsWith(_tool!.Name, StringComparison.Ordinal) ? _full[_tool.Name.Length..].Trim() : _full;
        _name.Visibility = _name.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
    }
}
