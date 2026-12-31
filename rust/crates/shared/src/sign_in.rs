//! Whether the user signs in with Windows Hello or types the Windows password each time, decided at each start,
//! and storing the password once it has worked.

use crate::secret_box::{self, Login, Password};
use sidedesk_win::crypto;
use std::path::{Path, PathBuf};

pub const CHANGED: &str = "Your saved password no longer works. Enter your Windows account password, not your PIN.";
pub const NO_HELLO: &str = "Windows Hello couldn't open your saved password. Enter your Windows account password, not your PIN.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelloAnswer {
    Signed(Vec<u8>),
    Cancelled,
    NoKey,
    Failed,
}

/// The two boxes the user may see. Both block; the host calls them from a thread of their own.
pub trait Boxes {
    /// The password box, with a reason to show; None when cancelled.
    fn password(&mut self, why: Option<&str>) -> Option<Login>;
    /// Windows Hello signs the challenge, with a new key if told so.
    fn hello(&mut self, challenge: &[u8], new_key: bool) -> HelloAnswer;
}

pub fn uses_hello(folder: &Path) -> bool {
    crate::read_text(&folder.join("signin.txt")).is_ok_and(|text| text.trim() == "hello")
}

/// Whether the next start asks Windows Hello instead of the password.
pub fn ready(folder: &Path) -> bool {
    uses_hello(folder) && secret_in(folder).is_file()
}

/// The encrypted password.
fn secret_in(folder: &Path) -> PathBuf {
    folder.join("signin.dat")
}

pub struct SignInFlow<B: Boxes> {
    folder: PathBuf,
    boxes: B,
    to_keep: Option<Login>,
    why: Option<&'static str>,
    stored: bool,
}

impl<B: Boxes> SignInFlow<B> {
    pub fn new(folder: &Path, boxes: B) -> Self {
        Self { folder: folder.to_path_buf(), boxes, to_keep: None, why: None, stored: false }
    }

    /// None when the user cancelled.
    pub fn ask(&mut self) -> Option<Login> {
        let (mut why, mut keep) = (self.why.take(), true);
        if why.is_none() && ready(&self.folder) {
            match self.unlock() {
                Ok(login) => {
                    self.stored = true;
                    return Some(login);
                }
                Err(answer) => {
                    keep = answer != HelloAnswer::Cancelled;
                    if keep {
                        why = Some(NO_HELLO);
                    }
                    // After a failure the file may still be good; it stays until a new one replaces it.
                    if answer == HelloAnswer::NoKey {
                        self.delete();
                    }
                }
            }
        }
        let typed = self.boxes.password(why)?;
        if keep && uses_hello(&self.folder) {
            self.to_keep = Some(Login { user: typed.user.clone(), password: Password(typed.password.0.clone()) });
        }
        Some(typed)
    }

    /// The stored password, or what Windows Hello said; NoKey also when its signature didn't open the file.
    fn unlock(&mut self) -> Result<Login, HelloAnswer> {
        let file = std::fs::read(secret_in(&self.folder)).map_err(|_| HelloAnswer::Failed)?;
        let challenge = secret_box::challenge(&file).ok_or(HelloAnswer::NoKey)?;
        match self.boxes.hello(&challenge, false) {
            HelloAnswer::Signed(mut signature) => {
                let login = secret_box::open(&file, &signature);
                crypto::wipe(&mut signature);
                login.ok_or(HelloAnswer::NoKey)
            }
            answer => Err(answer),
        }
    }

    /// The sign-in worked: stores a password that was typed for this, after asking Windows Hello.
    /// Nothing is said when that fails; the password is then asked for again at the next start.
    pub fn keep(&mut self) {
        let Some(login) = self.to_keep.take() else { return };
        if !uses_hello(&self.folder) {
            return;
        }
        let challenge = secret_box::new_challenge();
        let HelloAnswer::Signed(mut signature) = self.boxes.hello(&challenge, true) else { return };
        let file = secret_box::seal(&challenge, &signature, &login);
        crypto::wipe(&mut signature);
        let Some(file) = file else { return };
        // The user may have chosen the password again while Windows Hello was asking.
        if std::fs::write(secret_in(&self.folder), file).is_ok() && !uses_hello(&self.folder) {
            self.delete();
        }
    }

    /// Windows refused the password. True when it was the stored one, so that the user has to be asked.
    pub fn rejected(&mut self) -> bool {
        self.forget();
        if !self.stored {
            return false;
        }
        (self.stored, self.why) = (false, Some(CHANGED));
        self.delete();
        true
    }

    pub fn forget(&mut self) {
        self.to_keep = None;
    }

    fn delete(&self) {
        let _ = std::fs::remove_file(secret_in(&self.folder));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scratch;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The stand-ins for Windows Hello (one key, whose signature depends only on what is signed) and the password box.
    struct Fake {
        folder: PathBuf,
        key: Option<[u8; 32]>,
        answer: HelloAnswer,
        asked: Vec<bool>,
        choose_password_while_asked: bool,
        typed: Option<&'static str>,
        boxes: Vec<Option<String>>,
    }

    #[derive(Clone)]
    struct Shared(Rc<RefCell<Fake>>);

    impl Boxes for Shared {
        fn password(&mut self, why: Option<&str>) -> Option<Login> {
            let mut fake = self.0.borrow_mut();
            fake.boxes.push(why.map(str::to_string));
            fake.typed.map(|typed| Login { user: r"PC\user".into(), password: Password(typed.encode_utf16().collect()) })
        }

        fn hello(&mut self, challenge: &[u8], new_key: bool) -> HelloAnswer {
            let mut fake = self.0.borrow_mut();
            fake.asked.push(new_key);
            if fake.choose_password_while_asked {
                choose(&fake.folder, false);
            }
            // Signed stands here for "answer as a working key would".
            if !matches!(fake.answer, HelloAnswer::Signed(_)) {
                return fake.answer.clone();
            }
            if new_key {
                fake.key = Some(secret_box::new_challenge());
            }
            fake.key.map_or(HelloAnswer::NoKey, |key| HelloAnswer::Signed(crypto::hmac_sha256(&key, challenge).to_vec()))
        }
    }

    /// As the app does it.
    fn choose(folder: &Path, hello: bool) {
        std::fs::write(folder.join("signin.txt"), if hello { "hello" } else { "password" }).unwrap();
        if !hello {
            let _ = std::fs::remove_file(secret_in(folder));
        }
    }

    struct Setup {
        folder: Scratch,
        fake: Shared,
    }

    impl Setup {
        fn new() -> Self {
            let folder = Scratch::new();
            let fake = Fake {
                folder: folder.0.clone(),
                key: None,
                answer: HelloAnswer::Signed(Vec::new()),
                asked: Vec::new(),
                choose_password_while_asked: false,
                typed: Some("right"),
                boxes: Vec::new(),
            };
            Self { folder, fake: Shared(Rc::new(RefCell::new(fake))) }
        }

        fn start(&self) -> SignInFlow<Shared> {
            self.clear();
            SignInFlow::new(&self.folder.0, self.fake.clone())
        }

        fn clear(&self) {
            let mut fake = self.fake.0.borrow_mut();
            fake.asked.clear();
            fake.boxes.clear();
        }

        fn enrol() -> Self {
            let setup = Self::new();
            choose(&setup.folder.0, true);
            let mut flow = setup.start();
            flow.ask();
            flow.keep();
            assert!(ready(&setup.folder.0));
            setup
        }

        fn set(&self, change: impl FnOnce(&mut Fake)) {
            change(&mut self.fake.0.borrow_mut());
        }

        fn asked(&self) -> Vec<bool> {
            self.fake.0.borrow().asked.clone()
        }

        fn boxes(&self) -> Vec<Option<String>> {
            self.fake.0.borrow().boxes.clone()
        }

        fn secret(&self) -> PathBuf {
            secret_in(&self.folder.0)
        }
    }

    fn password(login: Option<Login>) -> Option<String> {
        login.map(|l| String::from_utf16(&l.password.0).unwrap())
    }

    fn right() -> Option<String> {
        Some("right".into())
    }

    #[test]
    fn the_password_is_asked_for_until_the_user_chooses_otherwise() {
        let folder = Scratch::new();
        assert!(!uses_hello(&folder.0));
        choose(&folder.0, true);
        assert!(uses_hello(&folder.0) && !ready(&folder.0));
        choose(&folder.0, false);
        assert!(!uses_hello(&folder.0));
    }

    #[test]
    fn without_hello_nothing_is_stored() {
        let setup = Setup::new();
        let mut flow = setup.start();
        assert_eq!(password(flow.ask()), right());
        flow.keep();
        assert!(setup.asked().is_empty() && !setup.secret().exists());
    }

    #[test]
    fn the_password_is_stored_only_once_it_has_worked() {
        let setup = Setup::new();
        choose(&setup.folder.0, true);
        let mut flow = setup.start();
        flow.ask();
        assert!(setup.asked().is_empty() && !setup.secret().exists());
        flow.keep();
        assert_eq!(setup.asked(), [true]);
        assert!(ready(&setup.folder.0));
    }

    #[test]
    fn hello_then_replaces_the_password_box() {
        let setup = Setup::enrol();
        let mut flow = setup.start();
        assert_eq!(password(flow.ask()), right());
        flow.keep();
        assert!(setup.boxes().is_empty());
        assert_eq!(setup.asked(), [false]);
    }

    #[test]
    fn a_typed_password_that_was_wrong_is_not_stored_or_asked_for_again() {
        let setup = Setup::new();
        choose(&setup.folder.0, true);
        let mut flow = setup.start();
        flow.ask();
        assert!(!flow.rejected());
        flow.keep();
        assert!(!setup.secret().exists());
    }

    #[test]
    fn a_stored_password_that_no_longer_works_is_deleted_and_asked_for_once() {
        let setup = Setup::enrol();
        let mut flow = setup.start();
        flow.ask();
        assert!(flow.rejected());
        assert!(!setup.secret().exists());

        setup.set(|f| f.typed = Some("new"));
        assert_eq!(password(flow.ask()), Some("new".into()));
        assert_eq!(setup.boxes(), [Some(CHANGED.into())]);
        flow.keep();
        assert_eq!(setup.asked(), [false, true]);
        assert_eq!(password(setup.start().ask()), Some("new".into()));
    }

    #[test]
    fn the_new_password_being_wrong_too_ends_it() {
        let setup = Setup::enrol();
        let mut flow = setup.start();
        flow.ask();
        assert!(flow.rejected());
        flow.ask();
        assert!(!flow.rejected());
    }

    #[test]
    fn cancelling_hello_offers_the_password_box_and_keeps_the_stored_one() {
        let setup = Setup::enrol();
        setup.set(|f| f.answer = HelloAnswer::Cancelled);
        let mut flow = setup.start();
        assert_eq!(password(flow.ask()), right());
        flow.keep();
        assert_eq!(setup.boxes(), [None]);
        assert_eq!(setup.asked(), [false]);
        assert!(ready(&setup.folder.0));
    }

    #[test]
    fn cancelling_the_box_too_cancels_the_start() {
        let setup = Setup::enrol();
        setup.set(|f| (f.answer, f.typed) = (HelloAnswer::Cancelled, None));
        assert!(setup.start().ask().is_none());
    }

    #[test]
    fn a_key_that_is_gone_is_made_anew() {
        let setup = Setup::enrol();
        setup.set(|f| f.key = None);
        let mut flow = setup.start();
        assert_eq!(password(flow.ask()), right());
        assert_eq!(setup.boxes(), [Some(NO_HELLO.into())]);
        assert!(!setup.secret().exists());
        flow.keep();
        setup.clear();
        assert_eq!(password(setup.start().ask()), right());
        assert!(setup.boxes().is_empty());
    }

    #[test]
    fn a_damaged_file_is_replaced() {
        for length in [0, 500, 3000] {
            let setup = Setup::enrol();
            std::fs::write(setup.secret(), vec![0; length]).unwrap();
            let mut flow = setup.start();
            flow.ask();
            assert!(setup.asked().is_empty());
            assert_eq!(setup.boxes(), [Some(NO_HELLO.into())]);
            flow.keep();
            assert_eq!(password(setup.start().ask()), right());
        }
    }

    #[test]
    fn a_file_that_another_key_sealed_is_replaced() {
        let setup = Setup::enrol();
        setup.set(|f| f.key = Some([1; 32]));
        let mut flow = setup.start();
        flow.ask();
        assert_eq!(setup.boxes(), [Some(NO_HELLO.into())]);
        flow.keep();
        assert_eq!(password(setup.start().ask()), right());
    }

    #[test]
    fn when_hello_fails_the_file_stays_until_a_new_one_is_made() {
        let setup = Setup::enrol();
        let before = std::fs::read(setup.secret()).unwrap();
        setup.set(|f| f.answer = HelloAnswer::Failed);
        let mut flow = setup.start();
        flow.ask();
        assert_eq!(setup.boxes(), [Some(NO_HELLO.into())]);
        flow.keep();
        assert!(std::fs::read(setup.secret()).unwrap() == before);

        setup.set(|f| f.answer = HelloAnswer::Signed(Vec::new()));
        assert_eq!(password(setup.start().ask()), right());
    }

    #[test]
    fn changing_the_choice_while_hello_asks_leaves_nothing_stored() {
        let setup = Setup::new();
        choose(&setup.folder.0, true);
        let mut flow = setup.start();
        flow.ask();
        setup.set(|f| f.choose_password_while_asked = true);
        flow.keep();
        assert!(!setup.secret().exists());
    }
}
