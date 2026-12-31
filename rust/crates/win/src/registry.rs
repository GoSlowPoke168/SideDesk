//! String values in the registry.

use windows::Win32::Foundation::{E_INVALIDARG, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ,
    REG_OPEN_CREATE_OPTIONS, REG_OPTION_NON_VOLATILE, REG_OPTION_VOLATILE, REG_SAM_FLAGS, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows_core::{Error, HSTRING, PWSTR, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    User,
    Machine,
    Classes,
}

/// An open key, closed when dropped.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: opened by us and not used again.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn root(hive: Hive) -> HKEY {
    match hive {
        Hive::User => HKEY_CURRENT_USER,
        Hive::Machine => HKEY_LOCAL_MACHINE,
        Hive::Classes => HKEY_CLASSES_ROOT,
    }
}

/// Windows would take a string only up to a NUL, and so mean another key.
fn wide(text: &str) -> Result<HSTRING> {
    if text.contains('\0') {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    Ok(HSTRING::from(text))
}

/// The name of a key that may be removed whole. With no name, everything of the user's would go.
fn subtree(key: &str) -> Result<HSTRING> {
    if key.trim_matches('\\').is_empty() {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    wide(key)
}

/// A missing key or value is no failure when removing.
fn removed(error: WIN32_ERROR) -> Result<()> {
    if error == ERROR_FILE_NOT_FOUND { Ok(()) } else { error.ok() }
}

/// An empty name is the key's default value. Variables such as %PATH% are not filled in.
pub fn get(hive: Hive, key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key).ok()?, wide(name).ok()?);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut text = vec![0u16; 256];
    loop {
        let mut bytes = (text.len() * 2) as u32;
        // SAFETY: the buffer has the size said; the strings live through the call.
        let error = unsafe { RegGetValueW(root(hive), &key, &name, flags, None, Some(text.as_mut_ptr().cast()), Some(&mut bytes)) };
        if error == ERROR_MORE_DATA {
            text.resize((bytes as usize / 2 + 1).max(text.len() * 2), 0);
            continue;
        }
        if error != ERROR_SUCCESS {
            return None;
        }
        text.truncate(bytes as usize / 2);
        if text.last() == Some(&0) {
            text.pop();
        }
        return Some(String::from_utf16_lossy(&text));
    }
}

fn create(hive: Hive, key: &str, options: REG_OPEN_CREATE_OPTIONS) -> Result<Key> {
    let key = wide(key)?;
    let mut opened = HKEY::default();
    // SAFETY: the name lives through the call; the new key is closed by `Key`.
    unsafe { RegCreateKeyExW(root(hive), &key, None, None, options, KEY_SET_VALUE, None, &mut opened, None) }.ok()?;
    Ok(Key(opened))
}

fn open(hive: Hive, key: &str, access: REG_SAM_FLAGS) -> Result<Key> {
    let key = wide(key)?;
    let mut opened = HKEY::default();
    // SAFETY: as above.
    unsafe { RegOpenKeyExW(root(hive), &key, None, access, &mut opened) }.ok()?;
    Ok(Key(opened))
}

/// Makes the key when it is missing. `expand` stores a REG_EXPAND_SZ.
pub fn set(hive: Hive, key: &str, name: &str, value: &str, expand: bool) -> Result<()> {
    let (name, value) = (wide(name)?, wide(value)?);
    let key = create(hive, key, REG_OPTION_NON_VOLATILE)?;
    let bytes: Vec<u8> = value.iter().copied().chain([0]).flat_map(u16::to_le_bytes).collect();
    // SAFETY: an open key; the name lives through the call.
    unsafe { RegSetValueExW(key.0, &name, None, if expand { REG_EXPAND_SZ } else { REG_SZ }, Some(&bytes)) }.ok()
}

/// Succeeds when there is no such key or value.
pub fn delete(hive: Hive, key: &str, name: &str) -> Result<()> {
    let (key, name) = (wide(key)?, wide(name)?);
    // SAFETY: the strings live through the call.
    removed(unsafe { RegDeleteKeyValueW(root(hive), &key, &name) })
}

pub fn value_names(hive: Hive, key: &str) -> Vec<String> {
    let Ok(key) = open(hive, key, KEY_QUERY_VALUE) else { return Vec::new() };
    // The longest name a value can have, and its NUL.
    let mut name = vec![0u16; 16384];
    let mut names = Vec::new();
    for index in 0.. {
        let mut length = name.len() as u32;
        // SAFETY: the name buffer is as long as said; no data is asked for.
        let error = unsafe { RegEnumValueW(key.0, index, Some(PWSTR(name.as_mut_ptr())), &mut length, None, None, None, None) };
        if error != ERROR_SUCCESS {
            break;
        }
        names.push(String::from_utf16_lossy(&name[..length as usize]));
    }
    names
}

/// The names of the keys inside a key.
pub fn key_names(hive: Hive, key: &str) -> Vec<String> {
    let Ok(key) = open(hive, key, KEY_ENUMERATE_SUB_KEYS) else { return Vec::new() };
    // The longest name a key can have, and its NUL.
    let mut name = [0u16; 256];
    let mut names = Vec::new();
    for index in 0.. {
        let mut length = name.len() as u32;
        // SAFETY: the name buffer is as long as said; nothing else is asked for.
        let error = unsafe { RegEnumKeyExW(key.0, index, Some(PWSTR(name.as_mut_ptr())), &mut length, None, None, None, None) };
        if error != ERROR_SUCCESS {
            break;
        }
        names.push(String::from_utf16_lossy(&name[..length as usize]));
    }
    names
}

/// A key of the user's that is gone once the user has logged off.
pub fn create_volatile(key: &str) -> Result<()> {
    create(Hive::User, key, REG_OPTION_VOLATILE).map(drop)
}

/// Removes a key of the user's with everything in it.
pub fn delete_tree(key: &str) -> Result<()> {
    let key = subtree(key)?;
    // SAFETY: the name lives through the call.
    removed(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &key) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key of the test's own, removed again also when the test fails.
    struct Scratch(String);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            Scratch(format!(r"Software\SideDeskTest-{tag}-{}", std::process::id()))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = delete_tree(&self.0);
        }
    }

    #[test]
    fn values() {
        let scratch = Scratch::new("values");
        let key = scratch.0.as_str();
        assert_eq!(get(Hive::User, key, "a"), None);
        assert!(value_names(Hive::User, key).is_empty());
        delete(Hive::User, key, "a").unwrap();
        set(Hive::User, key, "a", "plain é€", false).unwrap();
        set(Hive::User, key, "b", r"%PATH%\x", true).unwrap();
        set(Hive::User, key, "", "default", false).unwrap();
        let long = "x".repeat(5000);
        set(Hive::User, key, "long", &long, false).unwrap();
        set(Hive::User, key, "empty", "", false).unwrap();
        assert_eq!(get(Hive::User, key, "a").as_deref(), Some("plain é€"));
        assert_eq!(get(Hive::User, key, "b").as_deref(), Some(r"%PATH%\x"));
        assert_eq!(get(Hive::User, key, "").as_deref(), Some("default"));
        assert_eq!(get(Hive::User, key, "long"), Some(long));
        assert_eq!(get(Hive::User, key, "empty").as_deref(), Some(""));
        let mut names = value_names(Hive::User, key);
        names.sort();
        assert_eq!(names, ["", "a", "b", "empty", "long"]);
        delete(Hive::User, key, "a").unwrap();
        delete(Hive::User, key, "a").unwrap();
        assert_eq!(get(Hive::User, key, "a"), None);
    }

    #[test]
    fn trees_and_volatile_keys() {
        let scratch = Scratch::new("tree");
        let inner = format!(r"{}\one\two", scratch.0);
        create_volatile(&inner).unwrap();
        set(Hive::User, &inner, "v", "1", false).unwrap();
        assert_eq!((key_names(Hive::User, &scratch.0), key_names(Hive::User, &inner).len()), (vec!["one".to_owned()], 0));
        delete_tree(&scratch.0).unwrap();
        assert!(open(Hive::User, &scratch.0, KEY_QUERY_VALUE).is_err());
        delete_tree(&scratch.0).unwrap();
    }

    #[test]
    fn refusals_and_other_hives() {
        // `delete_tree` itself is never given these: with a broken guard it would empty the user's registry.
        assert!(subtree("").is_err() && subtree(r"\\").is_err() && subtree("\0Software").is_err());
        assert!(wide("Software\0x").is_err());
        assert!(get(Hive::Machine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "ProductName").is_some());
        assert!(get(Hive::Classes, ".txt", "").is_some());
        // Not a string.
        assert_eq!(get(Hive::Machine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "InstallDate"), None);
    }
}
