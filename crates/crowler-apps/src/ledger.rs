//! What a reader remembers between two readings, so that it only looks at what changed.
//!
//! A source is made of units (a chat, a transcript, a mail folder). Of each, the ledger keeps a mark that changes
//! when the unit does and the names of the items made from it. A unit with the same mark is passed over; what a unit
//! no longer holds, and all of a unit that is no longer there, is told to the sink as gone.

use std::collections::{BTreeMap, HashSet};

use crowler_core::config::AppSource;
use crowler_core::source::{Done, Sink};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::times;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Unit {
    #[serde(rename = "m", default)]
    pub mark: String,
    /// Names of the items, without what they share with the unit's own name.
    #[serde(rename = "i", default, skip_serializing_if = "Vec::is_empty")]
    items: Vec<String>,
    /// The reader's own notes (how far it got in a file).
    #[serde(rename = "s", default, skip_serializing_if = "Value::is_null")]
    pub state: Value,
}

impl Unit {
    pub fn items(&self, key: &str) -> Vec<String> {
        self.items.iter().map(|i| i.strip_prefix('\u{1}').map_or(i.clone(), |rest| format!("{key}{rest}"))).collect()
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    how: String,
    /// The mark of all of the source, when the last reading saw all of it.
    #[serde(default)]
    mark: String,
    units: BTreeMap<String, Unit>,
}

pub struct Ledger {
    how: String,
    old_mark: String,
    mark: String,
    old: BTreeMap<String, Unit>,
    new: BTreeMap<String, Unit>,
    /// Nothing is remembered: all there is gets handed in.
    first: bool,
    failed: bool,
}

/// The settings a reading depends on, as one line: when it changes, everything is looked at again.
pub fn settings(how: &AppSource, version: u32) -> String {
    let with = serde_json::to_string(&how.with).unwrap_or_default();
    format!("{version}|{}|{}|{with}", times::since(how.days).unwrap_or(0) / 86_400_000, how.skip.join("\n"))
}

impl Ledger {
    /// `version` is the reader's own, raised when it reads the same things better.
    pub fn open(out: &dyn Sink, how: &AppSource, version: u32) -> Ledger {
        Ledger::with(out, settings(how, version))
    }

    pub fn with(out: &dyn Sink, how: String) -> Ledger {
        let kept = serde_json::from_str::<Cursor>(&out.cursor()).ok();
        let first = kept.is_none();
        let mut old = kept.unwrap_or_default();
        if old.how != how {
            for u in old.units.values_mut() {
                u.mark.clear();
                u.state = Value::Null;
            }
            old.mark.clear();
        }
        Ledger { how, old_mark: old.mark, mark: String::new(), old: old.units, new: BTreeMap::new(), first, failed: false }
    }

    /// True when nothing in the source changed since it was last read to the end: then there is nothing to do but `close`.
    pub fn untouched(&mut self, mark: &str) -> bool {
        self.mark = mark.into();
        if mark.is_empty() || self.old_mark != mark {
            return false;
        }
        self.new.append(&mut self.old);
        true
    }

    /// True when the unit has not changed: there is nothing to do for it.
    pub fn same(&mut self, key: &str, mark: &str) -> bool {
        if mark.is_empty() || self.old.get(key).is_none_or(|u| u.mark != mark) {
            return false;
        }
        if let Some(u) = self.old.remove(key) {
            self.new.insert(key.into(), u);
        }
        true
    }

    pub fn before(&self, key: &str) -> Option<&Unit> {
        self.old.get(key)
    }

    /// The unit was read: these are all its items now.
    pub fn keep(&mut self, out: &mut dyn Sink, key: &str, mark: impl Into<String>, items: Vec<String>, state: Value) {
        if let Some(before) = self.old.remove(key) {
            let now: HashSet<&String> = items.iter().collect();
            for gone in before.items(key).iter().filter(|i| !now.contains(i)) {
                out.gone(gone);
            }
        }
        let items = items.into_iter().map(|i| i.strip_prefix(key).map_or(i.clone(), |rest| format!("\u{1}{rest}"))).collect();
        self.new.insert(key.into(), Unit { mark: mark.into(), items, state });
    }

    /// The unit could not be read now: its items stay, and it is tried again next time.
    pub fn failed(&mut self, key: &str) {
        self.failed = true;
        if let Some(mut u) = self.old.remove(key) {
            u.mark.clear();
            self.new.insert(key.into(), u);
        }
    }

    /// Ends the reading. `all`: every unit there is was looked at (the reader was not stopped).
    pub fn close(mut self, out: &mut dyn Sink, all: bool) -> Done {
        if all {
            for (key, u) in std::mem::take(&mut self.old) {
                for i in u.items(&key) {
                    out.gone(&i);
                }
            }
        } else {
            self.new.append(&mut self.old);
        }
        out.set_cursor(&serde_json::to_string(&Cursor { how: self.how, mark: if all && !self.failed { self.mark } else { String::new() }, units: self.new }).unwrap_or_default());
        if all && self.first && !self.failed { Done::Whole } else { Done::Part }
    }
}

/// Whether the user left this out, by any of its names.
pub fn skipped(how: &AppSource, names: &[&str]) -> bool {
    named(&how.skip, names)
}

/// Whether one of these names is on a list the user wrote. "*" stands for any letters.
pub fn named(list: &[String], names: &[&str]) -> bool {
    list.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).any(|s| {
        let how = glob::MatchOptions { case_sensitive: false, require_literal_separator: false, require_literal_leading_dot: false };
        names.iter().any(|n| s.to_lowercase() == n.trim().to_lowercase() || s.contains('*') && glob::Pattern::new(s).is_ok_and(|p| p.matches_with(n, how)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowler_core::source::Tray;

    fn read(out: &mut Tray, how: &AppSource, units: &[(&str, &str, &[&str])], all: bool) -> (Done, Vec<String>) {
        out.gone.clear();
        let mut l = Ledger::open(out, how, 1);
        let mut looked = vec![];
        for (key, mark, items) in units {
            if !l.same(key, mark) {
                looked.push(key.to_string());
                l.keep(out, key, *mark, items.iter().map(|s| s.to_string()).collect(), Value::Null);
            }
        }
        (l.close(out, all), looked)
    }

    #[test]
    fn looks_only_at_what_changed_and_says_what_is_gone() {
        let (mut t, how) = (Tray::new(), AppSource::default());
        assert_eq!(read(&mut t, &how, &[("a", "1", &["a:1", "a:2"]), ("b", "1", &["b:1"])], true).0, Done::Whole);
        assert_eq!(read(&mut t, &how, &[("a", "1", &[]), ("b", "1", &[])], true), (Done::Part, vec![]));
        assert_eq!(read(&mut t, &how, &[("a", "2", &["a:1", "a:3"]), ("b", "1", &[])], true).1, ["a"]);
        assert_eq!(t.gone.iter().collect::<Vec<_>>(), ["a:2"]);
        // stopped before b: nothing of it is lost
        read(&mut t, &how, &[("a", "2", &[])], false);
        assert!(t.gone.is_empty());
        read(&mut t, &how, &[("a", "2", &[])], true);
        assert_eq!(t.gone.iter().collect::<Vec<_>>(), ["b:1"]);
    }

    #[test]
    fn other_settings_mean_another_look() {
        let (mut t, mut how) = (Tray::new(), AppSource::default());
        read(&mut t, &how, &[("a", "1", &["a:1", "x"])], true);
        how.skip = vec!["Work*".into()];
        assert_eq!(read(&mut t, &how, &[("a", "1", &["x"])], true), (Done::Part, vec!["a".into()]));
        assert_eq!(t.gone.iter().collect::<Vec<_>>(), ["a:1"]);
        assert!(skipped(&how, &["", "work chat"]) && !skipped(&how, &["Homework"]));
    }
}
