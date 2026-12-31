using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace SideDesk;

static class DialogLook
{
    /// <summary>Makes a dialog's own buttons look like the app's; they exist only once it is open.</summary>
    public static T MatchApp<T>(this T dialog) where T : ContentDialog
    {
        dialog.Style = (Style)Application.Current.Resources["DefaultContentDialogStyle"];
        dialog.Opened += (_, _) => Dress(dialog, dialog.DefaultButton + "Button");
        return dialog;
    }

    static void Dress(DependencyObject parent, string main)
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = VisualTreeHelper.GetChild(parent, i);
            if (child is Button { Name: "PrimaryButton" or "SecondaryButton" or "CloseButton" } button)
            {
                button.Height = 32;
                button.ContentTemplate = (DataTemplate)Application.Current.Resources["ButtonLabel"];
                if (button.Name == main) button.FontWeight = FontWeights.SemiBold;
            }
            else Dress(child, main);
        }
    }
}
