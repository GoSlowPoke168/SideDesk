//! What kind of window something is, as far as it can be told from outside.

use sidedesk_win::backdrop;
use sidedesk_win::window::Facts;

/// Of the shell and of text input. They belong to no desk and must survive every one.
const SHELL: [&str; 19] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "NotifyIconOverflowWindow",
    "TaskListThumbnailWnd",
    "Shell_InputSwitchTopLevelWindow",
    "Shell_InputSwitchDismissOverlay",
    "ForegroundStaging",
    "EdgeUiInputTopWndClass",
    "ApplicationManager_ImmersiveShellWindow",
    "MSCTFIME UI",
    "IME",
    "CiceroUIWndFrame",
    "SideDesk.Owner",
    backdrop::CLASS,
];

const MENUS: [&str; 6] =
    ["#32768", "ComboLBox", "Auto-Suggest Dropdown", "Xaml_WindowedPopupClass", "Microsoft.UI.Content.PopupWindowSiteBridge", "Chrome_WidgetWin_2"];

pub fn is_shell(class: &str) -> bool {
    SHELL.contains(&class)
}

/// Programs that have windows of several desks in one process.
pub fn is_shared(class: &str) -> bool {
    is_folder(class) || is_store_frame(class)
}

/// Explorer's.
pub fn is_folder(class: &str) -> bool {
    class == "CabinetWClass"
}

/// Around a Store app. It is there before the app is, without a title and not to be seen.
pub fn is_store_frame(class: &str) -> bool {
    class == "ApplicationFrameWindow"
}

/// Menus, lists, tooltips and the like, which stand beside a window and never get the keys themselves.
pub fn floats(window: &Facts) -> bool {
    let bare = !window.has_caption && !window.sizable;
    window.never_active || window.transparent || is_listed_menu(window) || bare && (window.is_tool || window.title.is_empty())
}

fn is_listed_menu(window: &Facts) -> bool {
    MENUS.contains(&window.class.as_str())
}

/// An open menu or list. It is lost when another window becomes active.
pub fn is_menu(window: &Facts) -> bool {
    let is_tip = window.transparent || window.class.to_ascii_lowercase().contains("tooltip");
    let by_name = ["Chrome_WidgetWin_", "MozillaDropShadow", "MozillaDialog"].iter().any(|start| window.class.starts_with(start))
        || ["popup", "dropdown", "menu"].iter().any(|part| window.class.to_ascii_lowercase().contains(part));
    is_seen(window) && !is_tip && (is_listed_menu(window) || floats(window) && window.is_popup && by_name)
}

pub fn is_seen(window: &Facts) -> bool {
    window.visible && !window.cloaked && !window.minimized && window.rect.width > 0 && window.rect.height > 0
}

/// Can have the keyboard now.
pub fn takes_keys(window: &Facts) -> bool {
    is_seen(window) && window.enabled && !floats(window)
}

/// What an agent would call a window, whether it is minimized or not.
pub fn is_listed(window: &Facts) -> bool {
    window.visible && !window.cloaked && !window.title.is_empty() && !is_shell(&window.class)
}

/// Shown while the program is still loading.
pub fn is_splash(window: &Facts) -> bool {
    !window.has_caption && !window.sizable || window.rect.width < 60 || window.rect.height < 40
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use sidedesk_win::{Rect, Window};

    pub fn usual(handle: isize) -> Facts {
        Facts {
            window: Window(handle),
            process: 10,
            class: "Notepad".into(),
            title: "Untitled".into(),
            rect: Rect::new(200, 200, 600, 400),
            visible: true,
            enabled: true,
            has_caption: true,
            sizable: true,
            ..Facts::default()
        }
    }

    pub fn popup(class: &str) -> Facts {
        Facts { class: class.into(), title: String::new(), has_caption: false, sizable: false, is_popup: true, is_tool: true, ..usual(5) }
    }

    #[test]
    fn menus_float_and_windows_do_not() {
        assert!(takes_keys(&usual(1)) && !floats(&usual(1)) && !is_menu(&usual(1)) && !is_splash(&usual(1)));
        for class in ["#32768", "Chrome_WidgetWin_1", "Qt6QWindowPopupDropShadowSaveBits", "ComboLBox"] {
            assert!(is_menu(&popup(class)) && floats(&popup(class)) && !takes_keys(&popup(class)), "{class}");
        }
        let tip = Facts { transparent: true, ..popup("Chrome_WidgetWin_1") };
        assert!(floats(&tip) && !is_menu(&tip) && !is_menu(&popup("tooltips_class32")));
        assert!(!is_menu(&Facts { visible: false, ..popup("#32768") }));
    }

    #[test]
    fn what_cannot_take_the_keyboard() {
        assert!(!takes_keys(&Facts { enabled: false, ..usual(1) }));
        assert!(!takes_keys(&Facts { minimized: true, ..usual(1) }));
        assert!(!takes_keys(&Facts { cloaked: true, ..usual(1) }));
        // A window without a frame, but with a title, is a program's own design.
        assert!(takes_keys(&Facts { has_caption: false, sizable: false, is_popup: true, ..usual(1) }));
        assert!(is_shell("Shell_TrayWnd") && !is_listed(&Facts { class: "Progman".into(), ..usual(1) }));
    }
}
