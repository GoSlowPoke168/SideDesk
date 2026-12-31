using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;

namespace SideDesk.Home;

/// <param name="Second">A less important button beside the first.</param>
sealed record Words(string? Text, string? Button = null, bool Waiting = false, string? Second = null);

/// <summary>Stands for a system that isn't on: its own wallpaper, dimmed, with what to do about it.</summary>
sealed class SystemPicture
{
    readonly Image _wallpaper = new() { Stretch = Stretch.UniformToFill, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Opacity = 0.45 };
    readonly Button _main = new() { Style = (Style)Application.Current.Resources["AccentButtonStyle"], Height = 32, MinWidth = 104, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, ContentTemplate = Label };
    readonly Button _second = new() { Height = 32, ContentTemplate = Label };
    readonly ProgressBar _progress = new() { Width = 160 };
    readonly TextBlock _text = new() { TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, MaxWidth = 400, MaxLines = 6, TextTrimming = TextTrimming.CharacterEllipsis };
    readonly StackPanel _buttons;
    (string File, DateTime Written)? _shown;

    static DataTemplate Label => (DataTemplate)Application.Current.Resources["ButtonLabel"];

    public SystemPicture()
    {
        _buttons = new() { Orientation = Orientation.Horizontal, Spacing = 8, HorizontalAlignment = HorizontalAlignment.Center, Children = { _main, _second } };
        // Always light on dark, because it lies on a dimmed picture in both themes.
        Root = new()
        {
            RequestedTheme = ElementTheme.Dark, Background = new SolidColorBrush(Microsoft.UI.ColorHelper.FromArgb(255, 20, 20, 24)),
            Children = { _wallpaper, new StackPanel { Spacing = 14, Margin = new(20, 12, 20, 12), VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center, Children = { _progress, _buttons, _text } } },
        };
        Root.SizeChanged += (_, e) => Root.Clip = new() { Rect = new(0, 0, e.NewSize.Width, e.NewSize.Height) };
        _main.Click += (_, _) => Clicked?.Invoke();
        _second.Click += (_, _) => SecondClicked?.Invoke();
    }

    public DeskShape Root { get; }
    public event Action? Clicked, SecondClicked;

    public void Show(Words words, string? wallpaper, bool enabled)
    {
        // Hidden, it would go on moving, and keep the graphics chip busy.
        _progress.IsIndeterminate = words.Waiting;
        _progress.Visibility = words.Waiting ? Visibility.Visible : Visibility.Collapsed;
        _buttons.Visibility = words.Button is null ? Visibility.Collapsed : Visibility.Visible;
        (_main.Content, _second.Content, _main.IsEnabled) = (words.Button, words.Second, enabled);
        _second.Visibility = words.Second is null ? Visibility.Collapsed : Visibility.Visible;
        if (_text.Text != (words.Text ?? "")) _text.Text = words.Text ?? "";
        _ = PaintAsync(wallpaper);
    }

    async Task PaintAsync(string? file)
    {
        (string, DateTime)? now = file is null ? null : (file, File.GetLastWriteTimeUtc(file));
        if (now == _shown) return;
        _shown = now;
        if (file is null) { _wallpaper.Source = null; return; }
        try
        {
            var image = new BitmapImage { DecodePixelWidth = 800 };
            using var stream = new MemoryStream(await File.ReadAllBytesAsync(file)).AsRandomAccessStream();
            await image.SetSourceAsync(stream);
            _wallpaper.Source = image;
        }
        // A picture Windows can't read leaves the plain background.
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Runtime.InteropServices.COMException) { _wallpaper.Source = null; }
    }

    public void Forget() => (_wallpaper.Source, _shown, _progress.IsIndeterminate) = (null, null, false);
}
