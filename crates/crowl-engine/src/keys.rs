//! Keys and tokens, in the system's own keychain. They are never written to a file, a log or an answer.

use std::collections::HashMap;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use parking_lot::Mutex;

const SERVICE: &str = "Crowl";
/// With `CROWL_KEYS=here` they are kept only while it runs, so that a test never meets the person's own.
static HERE: LazyLock<Option<Mutex<HashMap<String, String>>>> = LazyLock::new(|| std::env::var_os("CROWL_KEYS").filter(|v| v == "here").map(|_| Mutex::default()));

/// The key kept under this name; none when the name is empty or nothing is kept.
pub fn get(name: &str) -> Result<Option<String>> {
    if name.is_empty() {
        return Ok(None);
    }
    if let Some(here) = &*HERE {
        return Ok(here.lock().get(name).cloned());
    }
    match keyring::Entry::new(SERVICE, name)?.get_password() {
        Ok(k) => Ok(Some(k)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e).context("the system's keychain could not be read"),
    }
}

pub fn set(name: &str, key: &str) -> Result<()> {
    if let Some(here) = &*HERE {
        let mut here = here.lock();
        if key.is_empty() { here.remove(name) } else { here.insert(name.into(), key.into()) };
        return Ok(());
    }
    let e = keyring::Entry::new(SERVICE, name)?;
    if key.is_empty() {
        return match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e).context("the key could not be removed from the system's keychain"),
        };
    }
    e.set_password(key).context("the key could not be kept in the system's keychain")
}
