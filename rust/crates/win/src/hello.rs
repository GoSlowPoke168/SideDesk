//! Has Windows Hello sign something, which it does only after the PIN, fingerprint or face.

use crate::password_box::Owner;
use std::time::Duration;
use windows::Security::Credentials::{KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialStatus};
use windows::Storage::Streams::{DataReader, DataWriter, IBuffer};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, FindWindowW, MSG, PM_REMOVE, PeekMessageW, SetForegroundWindow};
use windows::core::{Result, h, w};

pub enum Answer {
    Signed { signature: Vec<u8>, public_key: Vec<u8> },
    Cancelled,
    NoKey,
    Failed,
}

/// `new_key` makes the key first, in place of an old one, which can stay behind unusable after a PIN reset. Blocks.
pub fn sign(challenge: &[u8], new_key: bool) -> Answer {
    let Ok(_owner) = Owner::new() else { return Answer::Failed };
    std::thread::scope(|scope| {
        let signing = scope.spawn(|| ask(challenge, new_key).unwrap_or(Answer::Failed));
        let mut seen = HWND::default();
        while !signing.is_finished() {
            // SAFETY: this thread's message loop, for the owner window, and plain window calls.
            unsafe {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                // Windows opens this prompt behind the other windows when a desktop program asks for it.
                let prompt = FindWindowW(w!("Credential Dialog Xaml Host"), None).unwrap_or_default();
                if prompt.is_invalid() || prompt != seen && SetForegroundWindow(prompt).as_bool() {
                    seen = prompt;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        signing.join().unwrap_or(Answer::Failed)
    })
}

fn ask(challenge: &[u8], new_key: bool) -> Result<Answer> {
    if !KeyCredentialManager::IsSupportedAsync()?.join()? {
        return Ok(Answer::Failed);
    }
    let name = h!("SideDesk");
    let key = if new_key {
        KeyCredentialManager::RequestCreateAsync(name, KeyCredentialCreationOption::ReplaceExisting)?.join()?
    } else {
        KeyCredentialManager::OpenAsync(name)?.join()?
    };
    if key.Status()? != KeyCredentialStatus::Success {
        return Ok(refusal(key.Status()?));
    }
    let key = key.Credential()?;
    let writer = DataWriter::new()?;
    writer.WriteBytes(challenge)?;
    let signed = key.RequestSignAsync(&writer.DetachBuffer()?)?.join()?;
    if signed.Status()? != KeyCredentialStatus::Success {
        return Ok(refusal(signed.Status()?));
    }
    Ok(Answer::Signed { signature: bytes(&signed.Result()?)?, public_key: bytes(&key.RetrievePublicKeyWithDefaultBlobType()?)? })
}

fn refusal(status: KeyCredentialStatus) -> Answer {
    match status {
        KeyCredentialStatus::UserCanceled | KeyCredentialStatus::UserPrefersPassword => Answer::Cancelled,
        KeyCredentialStatus::NotFound => Answer::NoKey,
        _ => Answer::Failed,
    }
}

fn bytes(buffer: &IBuffer) -> Result<Vec<u8>> {
    let mut bytes = vec![0; buffer.Length()? as usize];
    DataReader::FromBuffer(buffer)?.ReadBytes(&mut bytes)?;
    Ok(bytes)
}
