//! Keys and tokens, in the system's own keychain. They are never written to a file, a log or an answer.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;

use crate::before;

const SERVICE: &str = "Crowler";
/// With `CROWLER_KEYS=here` they are kept only while it runs, so that a test never meets the person's own.
static HERE: LazyLock<Option<Mutex<HashMap<String, String>>>> = LazyLock::new(|| std::env::var_os("CROWLER_KEYS").filter(|v| v == "here").map(|_| Mutex::default()));

/// The key kept under this name; none when the name is empty or nothing is kept.
pub fn get(name: &str) -> Result<Option<String>> {
    if name.is_empty() {
        return Ok(None);
    }
    if let Some(here) = &*HERE {
        return Ok(here.lock().get(name).cloned());
    }
    let kept = |service: &str| match keyring::Entry::new(service, name)?.get_password() {
        Ok(k) => Ok(Some(k)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e).context("the system's keychain could not be read"),
    };
    if let Some(k) = kept(SERVICE)? {
        return Ok(Some(k));
    }
    of_crowl(name, kept, |k| {
        if set(name, k).is_ok() {
            _ = keyring::Entry::new(before::CROWL, name).and_then(|e| e.delete_credential());
        }
    })
}

/// A key that Crowl kept comes along when it is first asked for. To a Mac Crowler is another program than Crowl, so it asks
/// the user first: one question at a time, and after a no there is none before the next start.
fn of_crowl(name: &str, kept: impl Fn(&str) -> Result<Option<String>>, keep: impl Fn(&str)) -> Result<Option<String>> {
    static REFUSED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let mut refused = REFUSED.lock();
    if !refused.contains(name) {
        // while this one waited for its turn, another may have brought it
        if let Some(k) = kept(SERVICE)? {
            return Ok(Some(k));
        }
        match kept(before::CROWL) {
            Ok(k) => {
                if let Some(k) = &k {
                    keep(k);
                }
                return Ok(k);
            }
            Err(e) => tracing::warn!("a key that Crowl kept does not come along: {e:#}"),
        }
        refused.insert(name.into());
    }
    bail!("The system did not let Crowler have this key, which Crowl kept. Enter it once more in Crowler's settings.")
}

pub fn set(name: &str, key: &str) -> Result<()> {
    if let Some(here) = &*HERE {
        let mut here = here.lock();
        if key.is_empty() { here.remove(name) } else { here.insert(name.into(), key.into()) };
        return Ok(());
    }
    if key.is_empty() {
        // also under the old name, or it would be back the next time
        return [SERVICE, before::CROWL].iter().try_for_each(|service| match keyring::Entry::new(service, name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e).context("the key could not be removed from the system's keychain"),
        });
    }
    keyring::Entry::new(SERVICE, name)?.set_password(key).context("the key could not be kept in the system's keychain")
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use anyhow::anyhow;

    use super::*;

    #[test]
    fn a_key_of_crowl_comes_along_and_a_no_is_taken_for_an_answer() {
        let (ours, asked) = (RefCell::new(None::<String>), Cell::new(0));
        let look = |service: &str, theirs: Result<Option<String>>| if service == SERVICE { Ok(ours.borrow().clone()) } else { asked.set(asked.get() + 1); theirs };
        let keep = |k: &str| _ = ours.replace(Some(k.into()));
        // nothing was kept, and that may change
        let none = |s: &str| look(s, Ok(None));
        assert_eq!((of_crowl("a", none, keep).unwrap(), of_crowl("a", none, keep).unwrap(), asked.take()), (None, None, 2));
        // it comes along once, and is then Crowler's own
        let there = |s: &str| look(s, Ok(Some("open sesame".into())));
        for _ in 0..2 {
            assert_eq!(of_crowl("a", there, keep).unwrap().as_deref(), Some("open sesame"));
        }
        assert_eq!((ours.take().as_deref(), asked.take()), (Some("open sesame"), 1));
        // the user said no: they are not asked again, and are told what to do. Other keys are asked for all the same
        let no = |s: &str| look(s, Err(anyhow!("User canceled the operation.")));
        for _ in 0..3 {
            assert!(of_crowl("b", no, keep).unwrap_err().to_string().contains("Enter it once more"));
        }
        assert_eq!((asked.take(), ours.take()), (1, None));
        assert!(of_crowl("c", there, keep).unwrap().is_some());
    }
}
