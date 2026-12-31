using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace SideDesk.Manage;

public static class StopConfirm
{
    public static Task<bool> AskAsync(XamlRoot root, string name, bool startedHere) => AskAsync(root, $"Stop {name}?",
        (startedHere ? $"{name} stops in the middle of its task." : $"You started {name} yourself, so this closes the session in your own terminal.") + " Files it has already changed stay as they are.",
        $"Stop {name}", "Cancel");

    public static async Task<bool> AskAsync(XamlRoot root, string title, string text, string yes, string no)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = root,
            RequestedTheme = ((FrameworkElement)root.Content).ActualTheme,
            Title = title,
            Content = new TextBlock
            {
                MaxWidth = 432,
                TextWrapping = TextWrapping.Wrap,
                Text = text,
            },
            PrimaryButtonText = yes,
            CloseButtonText = no,
            DefaultButton = ContentDialogButton.Close,
        };
        return await dialog.MatchApp().ShowAsync() == ContentDialogResult.Primary;
    }
}
