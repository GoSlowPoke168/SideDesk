using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;

namespace SideDesk.Manage;

/// <summary>An app's icon in a list that reuses its rows.</summary>
public sealed partial class AppIcon : UserControl
{
    readonly Image _image = new();
    AppChoice? _app;

    public AppIcon()
    {
        Content = _image;
        IsTabStop = false;
        AutomationProperties.SetAccessibilityView(this, AccessibilityView.Raw);
        Loaded += (_, _) => Load();
    }

    public AppChoice? App
    {
        get => _app;
        set { _app = value; (Content, _image.Source) = (_image, null); Load(); }
    }

    async void Load()
    {
        if (_app is not { } app || XamlRoot is not { } root) return;
        var icon = app.Place.Length == 0 ? null : await ToolIcons.OfAppAsync(app.Place, (int)Math.Round(Width * root.RasterizationScale));
        if (_app != app) return;
        _image.Source = icon;
        if (icon is null) Content = new FontIcon { Glyph = app.Place.Length == 0 ? "\uE774" : "\uE737", FontSize = 16, Style = (Style)Application.Current.Resources["QuietIcon"] };
    }
}
