//! Reads the websites a person names: finds their pages, keeps the text and pictures that matter, and comes back
//! to see what changed. It says who it is, minds robots.txt, and never takes more than a site's pace allows.

mod address;
mod crawl;
mod dates;
mod lists;
mod net;
mod page;
mod pictures;
mod render;
mod robots;
mod state;
#[cfg(test)]
mod tests;
mod text;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use crowl_core::{Millis, Part};
use serde::Serialize;
pub use url::Url;

pub use crawl::Crawler;
pub use net::Trouble;
pub use render::{Download, fingerprint, obscura_release};

/// Opens a page in a hidden window of the app, as a browser does.
pub trait Renderer: Send + Sync {
    /// `profile` is the signed-in one, or empty for a visitor's window that keeps nothing. It waits until the page
    /// is quiet. For a visitor's page the window should refuse addresses of the user's own network.
    fn render(&self, url: &Url, profile: &str, want_picture: bool) -> Result<Rendered>;
}

pub struct Rendered {
    pub html: String,
    /// Where it ended up.
    pub address: Url,
    /// The page as seen, as PNG or JPEG.
    pub picture: Option<Vec<u8>>,
}

/// Reads PDF and Office files.
pub trait Documents: Send + Sync {
    fn read(&self, bytes: &[u8], mime: &str, name: &str) -> Result<Vec<Part>>;
}

/// The sign-ins of the app's own windows.
pub trait Cookies: Send + Sync {
    /// What a window of this profile would send to this address. Never kept or shown here.
    fn for_address(&self, profile: &str, url: &Url) -> Vec<(String, String)>;
    /// The name that window gives itself. Some sites end a sign-in that comes back under another name.
    fn agent(&self, _profile: &str) -> Option<String> {
        None
    }
}

/// How Crowl names itself to websites.
pub const AGENT: &str = "Crowl/0.1 (personal search)";

/// What the crawler is given to work with.
#[derive(Clone)]
pub struct Tools {
    /// Where Obscura is, or will be when the user fetches it.
    pub obscura: Option<PathBuf>,
    pub renderer: Option<Arc<dyn Renderer>>,
    pub documents: Option<Arc<dyn Documents>>,
    pub cookies: Option<Arc<dyn Cookies>>,
    pub agent: String,
    pub limits: Limits,
    #[cfg(test)]
    pretend: std::collections::HashMap<String, std::net::SocketAddr>,
}

impl Tools {
    fn obscura(&self) -> Option<&Path> {
        self.obscura.as_deref().filter(|p| p.is_file())
    }
}

impl Default for Tools {
    fn default() -> Self {
        Tools {
            obscura: None,
            renderer: None,
            documents: None,
            cookies: None,
            agent: AGENT.into(),
            limits: Limits::default(),
            #[cfg(test)]
            pretend: Default::default(),
        }
    }
}

/// How much is taken at most, and how long is waited. The same for all sites.
#[derive(Clone, Debug)]
pub struct Limits {
    pub page_bytes: u64,
    pub picture_bytes: u64,
    pub document_bytes: u64,
    pub list_bytes: u64,
    /// Pictures kept of one page.
    pub pictures: usize,
    /// Longest side a picture is kept with, and the size from which one matters.
    pub picture_side: u32,
    pub picture_least: u32,
    /// How well a picture is kept, 0 to 100. 72 is hard to tell from the picture itself.
    pub picture_quality: f32,
    /// Pages opened with their own code at the same time. Each takes 60 to 360 MB of memory.
    pub renders: usize,
    pub render: Duration,
    pub connect: Duration,
    /// Without a single byte coming.
    pub quiet: Duration,
    /// For one whole answer.
    pub whole: Duration,
    /// Before a second try after a fault.
    pub again: Duration,
    /// The first pause after a site says "too many"; doubled each time. A `Retry-After` of its own counts more.
    pub pause: Duration,
    /// A longer pause than this ends the reading; it goes on at the next.
    pub patience: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        let s = Duration::from_secs;
        Limits {
            page_bytes: 10 << 20,
            picture_bytes: 15 << 20,
            document_bytes: 50 << 20,
            list_bytes: 50 << 20,
            pictures: 12,
            picture_side: 1280,
            picture_least: 200,
            picture_quality: 72.0,
            renders: 2,
            render: s(25),
            connect: s(10),
            quiet: s(15),
            whole: s(60),
            again: s(2),
            pause: s(5),
            patience: s(60),
        }
    }
}

/// What came of one reading of a site.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    /// Pages asked for.
    pub read: u64,
    pub new: u64,
    pub changed: u64,
    pub same: u64,
    pub gone: u64,
    pub failed: u64,
    /// Not kept for a reason: doubles, pages that ask not to be.
    pub left_out: u64,
    pub pictures: u64,
    pub bytes: u64,
    /// Pages still waiting because the reading was stopped or the site asked for a pause.
    pub waiting: u64,
    /// Pages that are empty without their own code, with nothing here to run it.
    pub need_code: u64,
    pub ms: u64,
    pub stopped: bool,
    /// The sign-in has ended: nothing more is read until the user signs in again.
    pub signed_out: bool,
    /// The site asked not to come back before then, or could not be reached.
    pub wait_until: Option<Millis>,
}

/// Why a page was left out that only asks for a password.
pub const ASKS_TO_SIGN_IN: &str = "It is a page to sign in on.";

/// How a site stands.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Status {
    pub kept: u64,
    pub waiting: u64,
    pub last_read: Option<Millis>,
    pub signed_out: bool,
    pub wait_until: Option<Millis>,
    /// Newest first, at most 200.
    pub failed: Vec<Failed>,
    /// Newest first, at most 50.
    pub changed: Vec<Changed>,
    /// Why pages were left out, and how many each.
    pub left_out: Vec<(String, u64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Failed {
    pub address: String,
    /// In plain words.
    pub reason: String,
    pub at: Option<Millis>,
    /// When it is tried again.
    pub again: Millis,
    /// An earlier version of it is still kept.
    pub kept: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Changed {
    pub address: String,
    pub title: String,
    pub at: Millis,
    pub times: u32,
}
