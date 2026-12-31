//! The agents of one server. Some AI tools start a single server for several chats and say with each call which chat it is.

use crate::agent::{Agent, Place};
use crate::calls::Calls;
use sidedesk_shared::Json;
use std::sync::Arc;

pub struct Agents {
    /// Each with a desktop of its own, until the server ends.
    all: Vec<Agent>,
    /// The one that called last.
    last: usize,
}

impl Agents {
    pub fn new(place: Place, calls: Arc<Calls>) -> Self {
        Self { all: vec![Agent::new(Arc::new(place), calls)], last: 0 }
    }

    pub fn introduce(&mut self, client_name: &str) {
        self.all.iter_mut().for_each(|agent| agent.introduce(client_name));
    }

    /// `meta`: what came along with the call. When it names no chat, that is the one that called last.
    pub fn of(&mut self, meta: Option<&Json>) -> &mut Agent {
        if let Some(id) = self.all[self.last].chat_in(meta) {
            // What was done before the tool named a chat belongs to the first one that it names.
            let known = |chat: Option<&str>| self.all.iter().position(|agent| agent.chat_id() == chat);
            self.last = known(Some(&id)).or_else(|| known(None)).unwrap_or_else(|| {
                self.all.push(self.all[self.last].another());
                self.all.len() - 1
            });
        }
        &mut self.all[self.last]
    }
}
