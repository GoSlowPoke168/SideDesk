//! User name and password in a file that opens only with a signature over the random challenge stored in it,
//! which only Windows Hello can make again.

use sidedesk_win::crypto;

/// `wipe` it when done; it is wiped when dropped too. UTF-16, because a password can hold what a String can't.
pub struct Password(pub Vec<u16>);

impl Drop for Password {
    fn drop(&mut self) {
        sidedesk_win::crypto::wipe_text(&mut self.0);
    }
}

pub struct Login {
    pub user: String,
    pub password: Password,
}

// The file: version, challenge, nonce, tag, encrypted text. The text is UTF-16, each of the two names ended by a
// zero, and padded, so that the size says nothing about the password.
const VERSION: u8 = 1;
const CHALLENGE_AT: usize = 1;
const NONCE_AT: usize = 33;
const TAG_AT: usize = 45;
const TEXT_AT: usize = 61;
const TEXT_CHARS: usize = 1024;
const SIZE: usize = TEXT_AT + TEXT_CHARS * 2;

pub fn new_challenge() -> [u8; 32] {
    let mut challenge = [0; 32];
    crypto::random(&mut challenge);
    challenge
}

/// None when the two are too long for the file.
pub fn seal(challenge: &[u8; 32], signature: &[u8], login: &Login) -> Option<Vec<u8>> {
    let mut nonce = [0; 12];
    crypto::random(&mut nonce);
    seal_with(challenge, &nonce, signature, login)
}

fn seal_with(challenge: &[u8; 32], nonce: &[u8; 12], signature: &[u8], login: &Login) -> Option<Vec<u8>> {
    let password = &login.password.0;
    if login.user.encode_utf16().count() + password.len() + 2 > TEXT_CHARS {
        return None;
    }
    let mut file = vec![0; SIZE];
    file[0] = VERSION;
    file[CHALLENGE_AT..NONCE_AT].copy_from_slice(challenge);
    file[NONCE_AT..TAG_AT].copy_from_slice(nonce);
    let (head, text) = file.split_at_mut(TEXT_AT);
    let units = login.user.encode_utf16().chain([0]).chain(password.iter().copied());
    for (place, unit) in text.as_chunks_mut().0.iter_mut().zip(units) {
        *place = unit.to_le_bytes();
    }
    let mut key = key(challenge, signature);
    let tag = crypto::seal(&key, nonce, &head[..NONCE_AT], text);
    crypto::wipe(&mut key);
    head[TAG_AT..].copy_from_slice(&tag);
    Some(file)
}

/// What has to be signed to open the file; None when it is damaged.
pub fn challenge(file: &[u8]) -> Option<[u8; 32]> {
    (file.len() == SIZE && file[0] == VERSION).then(|| file[CHALLENGE_AT..NONCE_AT].try_into().ok())?
}

/// None when the signature is not the right one or the file is damaged.
pub fn open(file: &[u8], signature: &[u8]) -> Option<Login> {
    let challenge = challenge(file)?;
    let nonce = file[NONCE_AT..TAG_AT].try_into().ok()?;
    let tag = file[TAG_AT..TEXT_AT].try_into().ok()?;
    let mut text = file[TEXT_AT..].to_vec();
    let mut key = key(&challenge, signature);
    let login = if crypto::open(&key, &nonce, &file[..NONCE_AT], &mut text, &tag) { read(&text) } else { None };
    crypto::wipe(&mut key);
    crypto::wipe(&mut text);
    login
}

fn read(text: &[u8]) -> Option<Login> {
    let unit = |at: usize| u16::from_le_bytes([text[2 * at], text[2 * at + 1]]);
    let zero_from = |from: usize| (from..text.len() / 2).find(|&at| unit(at) == 0);
    let user_end = zero_from(0)?;
    let password_end = zero_from(user_end + 1)?;
    let user = String::from_utf16_lossy(&(0..user_end).map(unit).collect::<Vec<_>>());
    // Collected from a range, so the Vec is made at its size and leaves no copies behind.
    let password = Password((user_end + 1..password_end).map(unit).collect());
    Some(Login { user, password })
}

/// Whether signing the same challenge again will give the same signature, on which the key depends. RSA with
/// PKCS #1 v1.5 padding does; with PSS padding it is random, and the file could never be opened.
pub fn repeats(public_key: &[u8], challenge: &[u8], signature: &[u8]) -> bool {
    crypto::rsa_pkcs1_verifies(public_key, challenge, signature)
}

/// HKDF with SHA-256 (RFC 5869), of which one block is the whole key.
fn key(challenge: &[u8], signature: &[u8]) -> [u8; 32] {
    let mut extracted = crypto::hmac_sha256(challenge, signature);
    let key = crypto::hmac_sha256(&extracted, b"SideDesk sign-in 1\x01");
    crypto::wipe(&mut extracted);
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNATURE: [u8; 256] = [7; 256];

    fn login(user: &str, password: &[u16]) -> Login {
        Login { user: user.into(), password: Password(password.to_vec()) }
    }

    /// With a surrogate that has no partner, which a String can't hold.
    fn odd_password() -> Vec<u16> {
        "pässword ".encode_utf16().chain([0xD83D]).chain(" 1".encode_utf16()).collect()
    }

    fn sealed(password: &[u16]) -> Vec<u8> {
        seal(&new_challenge(), &SIGNATURE, &login(r"PC\user", password)).unwrap()
    }

    /// Made by an earlier version with a made-up user and password; the signature is the bytes 0 to 255.
    #[test]
    fn a_file_from_an_earlier_version_opens() {
        let file = include_bytes!("../tests/signin-from-before.dat");
        let signature: Vec<u8> = (0..=255).collect();
        let opened = open(file, &signature).unwrap();
        assert_eq!(opened.user, r"EXAMPLE-PC\José");
        let expected: Vec<u16> = "not a real pässword ".encode_utf16().chain([0xD83D]).chain(" 1".encode_utf16()).collect();
        assert!(opened.password.0 == expected);
        // And what is sealed here from the same parts is the same file, byte for byte.
        let nonce = file[NONCE_AT..TAG_AT].try_into().unwrap();
        assert!(seal_with(&challenge(file).unwrap(), &nonce, &signature, &opened).unwrap() == file);
    }

    #[test]
    fn the_same_signature_opens_it() {
        let opened = open(&sealed(&odd_password()), &SIGNATURE).unwrap();
        assert_eq!(opened.user, r"PC\user");
        assert!(opened.password.0 == odd_password());
    }

    #[test]
    fn another_signature_does_not() {
        assert!(open(&sealed(&odd_password()), &[8; 256]).is_none());
    }

    #[test]
    fn any_changed_byte_is_noticed() {
        let mut file = sealed(&odd_password());
        for at in 0..file.len() {
            file[at] ^= 1;
            assert!(open(&file, &SIGNATURE).is_none(), "{at}");
            file[at] ^= 1;
        }
        assert!(open(&file, &SIGNATURE).is_some());
    }

    #[test]
    fn a_cut_off_file_gives_nothing() {
        let file = sealed(&odd_password());
        for length in [0, 1, 40] {
            assert!(challenge(&file[..length]).is_none());
            assert!(open(&file[..length], &SIGNATURE).is_none());
        }
    }

    #[test]
    fn the_challenge_can_be_read_back() {
        let made = new_challenge();
        assert_eq!(challenge(&seal(&made, &SIGNATURE, &login("u", &[112])).unwrap()), Some(made));
    }

    #[test]
    fn the_file_shows_neither_the_password_nor_its_length() {
        let password: Vec<u16> = "correct horse".encode_utf16().collect();
        let file = sealed(&password);
        for part in [&b"correct"[..], b"c\0o\0r\0r\0e\0c\0t\0"] {
            assert!(!file.windows(part.len()).any(|w| w == part));
        }
        assert_eq!(sealed(&[120]).len(), file.len());
        assert!(sealed(&password) != file);
    }

    #[test]
    fn what_does_not_fit_is_not_sealed() {
        let longest = vec![97; TEXT_CHARS - 3];
        let file = seal(&new_challenge(), &SIGNATURE, &login("u", &longest)).unwrap();
        assert!(open(&file, &SIGNATURE).unwrap().password.0 == longest);
        assert!(seal(&new_challenge(), &SIGNATURE, &login("us", &longest)).is_none());
    }
}
