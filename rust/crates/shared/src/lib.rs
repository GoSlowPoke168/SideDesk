//! Code used by both the engine and the command line.
#![forbid(unsafe_code)]

pub mod agent_process;
pub mod agent_tools;
pub mod autostart;
pub mod client;
pub mod connector;
pub mod desktop;
pub mod idle_memory;
pub mod keys;
pub mod linux_desktop;
pub mod quiet_process;
pub mod secret_box;
pub mod sharpness;
pub mod sign_in;
pub mod state;
pub mod tiling;

/// One JSON object, as sent over the pipe and kept in files.
pub type Json = serde_json::Map<String, serde_json::Value>;

/// What went wrong, in the words that reach the agent or the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure(pub String);

impl Failure {
    pub fn new(words: impl Into<String>) -> Self {
        Self(words.into())
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

pub(crate) fn read_text(file: &std::path::Path) -> std::io::Result<String> {
    Ok(decode(&std::fs::read(file)?))
}

/// As File.ReadAllText: the byte order mark decides, without one it is UTF-8, and what can't be read is replaced.
pub(crate) fn decode(bytes: &[u8]) -> String {
    let wide =
        |rest: &[u8], unit: fn([u8; 2]) -> u16| String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect::<Vec<_>>());
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// JSON text in which an escape for half a character, which JSON allows and serde_json refuses, stands for an unreadable one.
pub fn whole_characters(json: &str) -> String {
    let unit = |at: usize| {
        let escape = json.get(at..at + 6)?;
        u16::from_str_radix(escape.strip_prefix("\\u")?, 16).ok()
    };
    let (mut out, mut from, mut at) = (String::new(), 0, 0);
    while let Some(next) = json[at..].find('\\') {
        at += next;
        match unit(at) {
            Some(0xD800..=0xDBFF) if matches!(unit(at + 6), Some(0xDC00..=0xDFFF)) => at += 12,
            Some(0xD800..=0xDFFF) => {
                out += &json[from..at];
                out += "\\uFFFD";
                at += 6;
                from = at;
            }
            // The character after the backslash may be another one.
            _ => at += 1 + json[at + 1..].chars().next().map_or(0, char::len_utf8),
        }
    }
    out + &json[from..]
}

/// A temporary folder of a test's own.
#[cfg(test)]
pub(crate) struct Scratch(pub std::path::PathBuf);

#[cfg(test)]
impl Scratch {
    pub fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let folder = std::env::temp_dir().join(format!("sidedesk-{}-{now}-{number}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}

#[cfg(test)]
impl Drop for Scratch {
    fn drop(&mut self) {
        // Windows keeps the file of a program that was just ended for a moment.
        for _ in 0..100 {
            if std::fs::remove_dir_all(&self.0).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_half_characters_are_replaced() {
        for (json, whole) in [
            (r#""\ud83d\ude00 \ud83d x""#, r#""\ud83d\ude00 \uFFFD x""#),
            (r#""\ude00\ud83d""#, r#""\uFFFD\uFFFD""#),
            (r#""\\ud83d \\\ud83dé\é""#, r#""\\ud83d \\\uFFFDé\é""#),
            (r"\ud83", r"\ud83"),
            ("\\", "\\"),
        ] {
            assert_eq!(super::whole_characters(json), whole);
        }
    }

    #[test]
    fn text_is_read_as_its_mark_says() {
        for bytes in [&b"\xEF\xBB\xBFh\xC3\xA9"[..], b"h\xC3\xA9", b"\xFF\xFEh\0\xE9\0", b"\xFE\xFF\0h\0\xE9"] {
            assert_eq!(super::decode(bytes), "hé");
        }
    }
}
