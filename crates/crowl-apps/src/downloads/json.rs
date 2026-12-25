//! JSON of any size, element by element: the lists in these files can be longer than the memory is large.

use std::fmt;
use std::io::{BufRead, Read};

use anyhow::{Result, anyhow};
use serde::de::value::MapAccessDeserializer;
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

type Each<'a> = dyn FnMut(&str, Value) -> Result<()> + 'a;

/// Hands over what a file holds: each element of a list, or of each list in an object, with the name the list has
/// there. What is not a list comes as it is. An error from `f` ends the reading.
pub fn each(from: impl Read, f: &mut Each) -> Result<()> {
    each_in(from, &[], f)
}

/// The same, and for the objects with these names it goes through the lists in them: "chats/list".
pub fn each_in(from: impl Read, inside: &[&str], f: &mut Each) -> Result<()> {
    let mut wrong = None;
    let mut d = serde_json::Deserializer::from_reader(from);
    let read = d.deserialize_any(Top { f, inside, wrong: &mut wrong });
    match (wrong, read) {
        (Some(e), _) => Err(e),
        (None, Err(_)) => Err(anyhow!("it is damaged, or not in the form expected")),
        _ => Ok(()),
    }
}

/// Past "window.YTD.tweets.part0 =", which makes a script of a file with data.
pub fn after_equals(mut r: Box<dyn BufRead>) -> Result<Box<dyn BufRead>> {
    r.skip_until(b'=')?;
    Ok(r)
}

struct Top<'a, 'b> {
    f: &'a mut Each<'b>,
    inside: &'a [&'a str],
    wrong: &'a mut Option<anyhow::Error>,
}

impl<'de> Visitor<'de> for Top<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a list or an object")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
        while let Some(v) = a.next_element::<Value>()? {
            give(self.f, self.wrong, "", v)?;
        }
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
        while let Some(key) = a.next_key::<String>()? {
            a.next_value_seed(Under { key: &key, f: self.f, inside: self.inside, wrong: self.wrong })?;
        }
        Ok(())
    }
}

fn give<E: Error>(f: &mut Each, wrong: &mut Option<anyhow::Error>, key: &str, v: Value) -> Result<(), E> {
    f(key, v).map_err(|e| {
        *wrong = Some(e);
        E::custom("stopped")
    })
}

struct Under<'a, 'b> {
    key: &'a str,
    f: &'a mut Each<'b>,
    inside: &'a [&'a str],
    wrong: &'a mut Option<anyhow::Error>,
}

impl<'de> DeserializeSeed<'de> for Under<'_, '_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Under<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a value")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
        while let Some(v) = a.next_element::<Value>()? {
            give(self.f, self.wrong, self.key, v)?;
        }
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
        if self.inside.contains(&self.key) {
            while let Some(key) = a.next_key::<String>()? {
                a.next_value_seed(Under { key: &format!("{}/{key}", self.key), f: self.f, inside: &[], wrong: self.wrong })?;
            }
            return Ok(());
        }
        let v = Value::deserialize(MapAccessDeserializer::new(a))?;
        give(self.f, self.wrong, self.key, v)
    }
    fn visit_str<E: Error>(self, s: &str) -> Result<(), E> {
        give(self.f, self.wrong, self.key, Value::from(s))
    }
    fn visit_i64<E: Error>(self, n: i64) -> Result<(), E> {
        give(self.f, self.wrong, self.key, Value::from(n))
    }
    fn visit_u64<E: Error>(self, n: u64) -> Result<(), E> {
        give(self.f, self.wrong, self.key, Value::from(n))
    }
    fn visit_f64<E: Error>(self, n: f64) -> Result<(), E> {
        give(self.f, self.wrong, self.key, Value::from(n))
    }
    fn visit_bool<E: Error>(self, b: bool) -> Result<(), E> {
        give(self.f, self.wrong, self.key, Value::from(b))
    }
    fn visit_unit<E: Error>(self) -> Result<(), E> {
        give(self.f, self.wrong, self.key, Value::Null)
    }
}

/// A text at a place in a value: `text(v, "/profile/name")`. Empty when there is none.
pub fn text<'v>(v: &'v Value, at: &str) -> &'v str {
    v.pointer(at).and_then(Value::as_str).unwrap_or("")
}

/// The same for what may be written as a number too, such as an id.
pub fn id(v: &Value, at: &str) -> String {
    match v.pointer(at) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// A list at a place in a value, empty when there is none.
pub fn list<'v>(v: &'v Value, at: &str) -> &'v [Value] {
    v.pointer(at).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_come_element_by_element() {
        let read = |s: &str| {
            let mut all = vec![];
            let done = each(s.as_bytes(), &mut |k, v| {
                all.push(format!("{k}:{v}"));
                Ok(())
            });
            (all, done.is_ok())
        };
        assert_eq!(read("[1, {\"a\": [2]}]"), (vec![":1".into(), ":{\"a\":[2]}".into()], true));
        assert_eq!(read("{\"m\": [1, 2], \"o\": {\"x\": 1}, \"t\": \"s\", \"n\": null, \"f\": -1.5}"), (vec!["m:1".into(), "m:2".into(), "o:{\"x\":1}".into(), "t:\"s\"".into(), "n:null".into(), "f:-1.5".into()], true));
        let mut all = vec![];
        each_in("{\"chats\": {\"about\": \"x\", \"list\": [1, 2]}, \"o\": {\"list\": [3]}}".as_bytes(), &["chats"], &mut |k, v| { all.push(format!("{k}:{v}")); Ok(()) }).unwrap();
        assert_eq!(all, ["chats/about:\"x\"", "chats/list:1", "chats/list:2", "o:{\"list\":[3]}"]);
        // cut short: what came before is there
        assert_eq!(read("{\"m\": [1, 2, "), (vec!["m:1".into(), "m:2".into()], false));
        let mut n = 0;
        assert_eq!(each("[1,2,3]".as_bytes(), &mut |_, _| { n += 1; Err(anyhow!("enough")) }).unwrap_err().to_string(), "enough");
        assert_eq!(n, 1);
    }

    #[test]
    fn a_script_with_data_is_data() {
        let r = after_equals(Box::new("window.YTD.like.part0 = [ {\"a\": \"x = y\"} ]".as_bytes())).unwrap();
        let mut all = vec![];
        each(r, &mut |_, v| { all.push(v); Ok(()) }).unwrap();
        assert_eq!(text(&all[0], "/a"), "x = y");
    }
}
