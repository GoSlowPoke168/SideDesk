//! Asks the user to sign in, on a thread of its own, because Windows' boxes block.

use super::Heard;
use super::flow::Sign;
use sidedesk_shared::secret_box::{Login, Password, repeats};
use sidedesk_shared::sign_in::{Boxes, HelloAnswer, SignInFlow};
use sidedesk_shared::state;
use sidedesk_win::{hello, password_box};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

const PLEASE: &str = "To turn on the agent desktop, enter your Windows account password, not your PIN.";

pub enum Outcome {
    Accepted,
    Refused,
}

/// Tells what the user did, and is told what became of it. Begins at once.
pub fn start(tell: impl Fn(Heard) + Send + 'static) -> Sender<Outcome> {
    let (outcome, outcomes) = channel();
    thread::spawn(move || work(SignInFlow::new(&state::data_dir(), WindowsBoxes), &outcomes, &tell));
    outcome
}

fn work<B: Boxes>(mut flow: SignInFlow<B>, outcomes: &Receiver<Outcome>, tell: &dyn Fn(Heard)) {
    let ask = |flow: &mut SignInFlow<B>| {
        tell(Heard::Sign(Sign::Asks));
        tell(flow.ask().map_or(Heard::Sign(Sign::Cancelled), Heard::Account));
    };
    ask(&mut flow);
    for outcome in outcomes {
        match outcome {
            Outcome::Accepted => flow.keep(),
            Outcome::Refused if flow.rejected() => ask(&mut flow),
            Outcome::Refused => tell(Heard::Sign(Sign::GivesUp)),
        }
    }
}

struct WindowsBoxes;

impl Boxes for WindowsBoxes {
    fn password(&mut self, why: Option<&str>) -> Option<Login> {
        let (user, password) = password_box::ask(&password_box::account(), why.unwrap_or(PLEASE))?;
        Some(Login { user, password: Password(password) })
    }

    fn hello(&mut self, challenge: &[u8], new_key: bool) -> HelloAnswer {
        match hello::sign(challenge, new_key) {
            // One that can't be made again would lock the password away for good.
            hello::Answer::Signed { signature, public_key } if repeats(&public_key, challenge, &signature) => HelloAnswer::Signed(signature),
            hello::Answer::Signed { .. } | hello::Answer::Failed => HelloAnswer::Failed,
            hello::Answer::Cancelled => HelloAnswer::Cancelled,
            hello::Answer::NoKey => HelloAnswer::NoKey,
        }
    }
}

/// Domain and name, as the control wants them.
pub fn split(account: &str) -> (&str, &str) {
    account.split_once('\\').unwrap_or(("", account))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Typed(Option<&'static str>);

    impl Boxes for Typed {
        fn password(&mut self, _: Option<&str>) -> Option<Login> {
            self.0.map(|text| Login { user: r"PC\me".into(), password: Password(text.encode_utf16().collect()) })
        }

        fn hello(&mut self, _: &[u8], _: bool) -> HelloAnswer {
            HelloAnswer::Failed
        }
    }

    fn told(typed: Option<&'static str>, outcome: Outcome) -> Vec<String> {
        let folder = std::env::temp_dir().join("sidedesk-no-such-folder");
        let (send, outcomes) = channel();
        send.send(outcome).unwrap();
        drop(send);
        let told = RefCell::new(Vec::new());
        let tell = |heard| {
            told.borrow_mut().push(match heard {
                Heard::Sign(sign) => format!("{sign:?}"),
                Heard::Account(login) => login.user.clone(),
                Heard::Wish(..) => String::new(),
            })
        };
        work(SignInFlow::new(&folder, Typed(typed)), &outcomes, &tell);
        told.into_inner()
    }

    #[test]
    fn it_tells_what_the_user_did() {
        assert_eq!(told(Some("x"), Outcome::Accepted), ["Asks", r"PC\me"]);
        assert_eq!(told(Some("x"), Outcome::Refused), ["Asks", r"PC\me", "GivesUp"]);
        assert_eq!(told(None, Outcome::Accepted), ["Asks", "Cancelled"]);
    }

    #[test]
    fn accounts_have_a_domain_or_not() {
        assert_eq!((split(r"PC\me"), split("me@example.com")), (("PC", "me"), ("", "me@example.com")));
    }
}
