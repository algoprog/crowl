//! Reads the apps, browsers and AI-assistant sessions on this computer.

use std::path::Path;

use crowler_core::source::Reader;

mod address;
mod browsers;
mod chats;
mod db;
mod downloads;
mod here;
mod ledger;
mod logseq;
mod mail;
pub mod recipe;
mod editors;
mod exports;
mod messages;
mod notes;
mod people;
mod photos;
mod proto;
mod secrets;
mod sessions;
mod text;
mod times;
mod whatsapp;

pub use browsers::{Browser, Profile, browsers, browsers_in, read_browser};
pub use here::{Here, Os};
pub use mail::Server as MailServer;

/// Every reader, whether its app is here or not (`access` says so). `recipes`: the user's own folder of recipes.
pub fn readers(recipes: Option<&Path>) -> Vec<Box<dyn Reader>> {
    readers_in(&Here::real(), recipes)
}

/// The same for another home folder: a made-up one in tests, or a copy of a computer.
pub fn readers_in(here: &Here, recipes: Option<&Path>) -> Vec<Box<dyn Reader>> {
    let mut all: Vec<Box<dyn Reader>> = vec![
        Box::new(messages::Messages { here: here.clone() }),
        Box::new(whatsapp::WhatsApp { here: here.clone() }),
        Box::new(downloads::Downloads { here: here.clone() }),
        Box::new(notes::Notes { here: here.clone() }),
        Box::new(photos::Photos { here: here.clone() }),
        Box::new(mail::AppleMail { here: here.clone() }),
        Box::new(mail::Thunderbird { here: here.clone() }),
        Box::new(mail::Outlook { here: here.clone() }),
        Box::new(sessions::ClaudeCode { here: here.clone() }),
        Box::new(sessions::Codex { here: here.clone() }),
        Box::new(sessions::Hydor { here: here.clone() }),
        Box::new(sessions::Cursor { here: here.clone() }),
        Box::new(sessions::OpenCode { here: here.clone() }),
        Box::new(sessions::Zed { here: here.clone() }),
    ];
    all.extend(sessions::Tool::ALL.map(|of| Box::new(sessions::Files { here: here.clone(), of }) as Box<dyn Reader>));
    all.push(Box::new(logseq::Logseq { here: here.clone() }));
    all.extend([editors::Family::VsCode, editors::Family::JetBrains].map(|of| Box::new(editors::Editors { here: here.clone(), of }) as Box<dyn Reader>));
    all.push(Box::new(editors::Shells { here: here.clone() }));
    // the user's own recipe takes the place of any reader with the same id
    for r in recipe::readers(here, recipes) {
        match all.iter_mut().find(|a| a.id() == r.id()) {
            Some(same) => *same = r,
            None => all.push(r),
        }
    }
    all
}
