//! Names for phone numbers and mail addresses, from the address book of this Mac when it may be read.

use std::collections::HashMap;

use crate::db::{Db, text};
use crate::here::Here;

#[derive(Default)]
pub struct People {
    by_number: HashMap<String, String>,
    by_mail: HashMap<String, String>,
}

/// The digits that stay the same however a number is written: with its country, or as dialled at home.
fn ending(number: &str) -> Option<String> {
    let digits: String = number.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_start_matches('0');
    (digits.len() >= 5).then(|| digits[digits.len().saturating_sub(9)..].to_string())
}

impl People {
    pub fn of_this_mac(here: &Here) -> People {
        let mut all = People::default();
        for f in ["AddressBook-v22.abcddb", "Sources/*/AddressBook-v22.abcddb"].iter().flat_map(|p| here.find(&format!("~/Library/Application Support/AddressBook/{p}"))) {
            // a store that cannot be read gives no names, and that is all
            if let Ok(d) = Db::open(&f) {
                all.add(&d).ok();
            }
        }
        all
    }

    fn add(&mut self, d: &Db) -> rusqlite::Result<()> {
        let name = "coalesce(nullif(trim(coalesce(r.ZFIRSTNAME, '') || ' ' || coalesce(r.ZLASTNAME, '')), ''), r.ZORGANIZATION, '')";
        for (table, column) in [("ZABCDPHONENUMBER", "ZFULLNUMBER"), ("ZABCDEMAILADDRESS", "ZADDRESS")] {
            let mut q = d.prepare(&format!("SELECT x.{column}, {name} FROM {table} x JOIN ZABCDRECORD r ON r.Z_PK = x.ZOWNER"))?;
            let mut rows = q.query([])?;
            while let Some(r) = rows.next()? {
                self.know(&text(r, 0), &text(r, 1));
            }
        }
        Ok(())
    }

    pub fn know(&mut self, handle: &str, name: &str) {
        if name.trim().is_empty() {
            return;
        }
        if handle.contains('@') {
            self.by_mail.entry(handle.trim().to_lowercase()).or_insert_with(|| name.trim().into());
        } else if let Some(e) = ending(handle) {
            self.by_number.entry(e).or_insert_with(|| name.trim().into());
        }
    }

    pub fn name(&self, handle: &str) -> Option<&String> {
        if handle.contains('@') { self.by_mail.get(&handle.trim().to_lowercase()) } else { self.by_number.get(&ending(handle)?) }
    }

    /// Changes when a name does, so that chats show it.
    pub fn mark(&self) -> String {
        let mut all: Vec<String> = self.by_number.iter().chain(&self.by_mail).map(|(k, v)| format!("{k}={v}")).collect();
        all.sort();
        format!("{:x}", crowler_core::hash64(&all.iter().map(String::as_str).collect::<Vec<_>>()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_known_however_it_is_written() {
        let mut p = People::default();
        p.know("+49 (30) 1234-5678", "Zoë");
        p.know("Ana@X.org", "Ana");
        assert_eq!(p.name("03012345678").unwrap(), "Zoë");
        assert_eq!(p.name("+493012345678").unwrap(), "Zoë");
        assert_eq!(p.name("ana@x.org").unwrap(), "Ana");
        assert!(p.name("110").is_none() && p.name("+493012345679").is_none());
    }
}
