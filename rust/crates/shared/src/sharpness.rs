//! Whether the agent desktop is drawn at 150%, which is clearer and takes more than twice the memory. Used from the next start on.

use std::path::Path;

/// What the user chose; until then it depends on whether their screen has the pixels to show the difference.
pub fn is_sharp(folder: &Path) -> bool {
    match crate::read_text(&folder.join("quality.txt")) {
        Ok(text) => text.trim() != "standard",
        Err(_) => sidedesk_win::screen::size().width > 1920,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_kept() {
        let folder = crate::Scratch::new();
        for (written, sharp) in [("sharp", true), ("standard", false), ("\u{feff}standard\r\n", false)] {
            std::fs::write(folder.0.join("quality.txt"), written).unwrap();
            assert_eq!(is_sharp(&folder.0), sharp, "{written:?}");
        }
    }

    #[test]
    fn without_a_choice_the_screen_decides() {
        assert_eq!(is_sharp(&crate::Scratch::new().0), sidedesk_win::screen::size().width > 1920);
    }
}
