//! WhatsApp for Mac. Its chats are kept in a database without a password: ChatStorage.sqlite.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Result, bail};
use crowler_core::Media;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};

use crate::chats::{Chat, ME, Message, hand_in};
use crate::db::{Db, number, text, whole, yes};
use crate::here::Here;
use crate::ledger::{Ledger, settings};
use crate::people::People;
use crate::recipe::is_picture;
use crate::times::Dates;

pub struct WhatsApp {
    pub here: Here,
}

const DIR: &str = "~/Library/Group Containers/group.net.whatsapp.WhatsApp.shared";

/// Who is behind an address: "4930123@s.whatsapp.net" is a phone number, "123@lid" stands for one that is kept apart.
#[derive(Default)]
struct Names {
    known: HashMap<String, String>,
    number_of: HashMap<String, String>,
    people: People,
}

fn plain(jid: &str) -> (&str, &str) {
    let (who, at) = jid.split_once('@').unwrap_or((jid, ""));
    (who.split(':').next().unwrap_or(who), at)
}

impl Names {
    fn read(here: &Here) -> Names {
        let mut n = Names { people: People::of_this_mac(here), ..Default::default() };
        if let Ok(d) = Db::open(&here.path(&format!("{DIR}/LID.sqlite")))
            && let Ok(mut q) = d.prepare("SELECT ZLID, ZPHONENUMBER FROM ZWAPHONENUMBERLIDPAIR")
            && let Ok(rows) = q.query_map([], |r| Ok((text(r, 0), text(r, 1))))
        {
            n.number_of = rows.flatten().map(|(l, p)| (plain(&l).0.to_string(), plain(&p).0.to_string())).collect();
        }
        if let Ok(d) = Db::open(&here.path(&format!("{DIR}/ContactsV2.sqlite")))
            && d.has_table("ZWAADDRESSBOOKCONTACT")
        {
            let c = |names: &[&str]| d.any("ZWAADDRESSBOOKCONTACT", "c", names);
            let sql = format!("SELECT {}, {}, {} FROM ZWAADDRESSBOOKCONTACT c", c(&["ZWHATSAPPID", "ZPHONENUMBER"]), c(&["ZLID"]), c(&["ZFULLNAME", "ZGIVENNAME", "ZBUSINESSNAME"]));
            if let Ok(mut q) = d.prepare(&sql)
                && let Ok(rows) = q.query_map([], |r| Ok((text(r, 0), text(r, 1), text(r, 2))))
            {
                for (id, lid, name) in rows.flatten() {
                    for key in [id, lid] {
                        let key: String = plain(&key).0.chars().filter(char::is_ascii_digit).collect();
                        if !key.is_empty() && !name.is_empty() {
                            n.known.insert(key, name.clone());
                        }
                    }
                }
            }
        }
        n
    }

    /// `also`: a name the chat itself gives, when nothing better is known.
    fn of(&self, jid: &str, also: &str) -> String {
        let (who, at) = plain(jid);
        let number = if at == "lid" { self.number_of.get(who).map(String::as_str) } else { Some(who) };
        self.known
            .get(who)
            .or_else(|| self.known.get(number?))
            .or_else(|| self.people.name(number?))
            .cloned()
            .or_else(|| Some(also.trim().to_string()).filter(|a| !a.is_empty()))
            .unwrap_or_else(|| number.filter(|n| !n.is_empty()).map_or("Someone".into(), |n| format!("+{n}")))
    }

    fn mark(&self) -> String {
        let mut all: Vec<String> = self.known.iter().map(|(k, v)| format!("{k}={v}")).collect();
        all.sort();
        format!("{:x}.{}", crowler_core::hash64(&all.iter().map(String::as_str).collect::<Vec<_>>()), self.people.mark())
    }
}

impl Reader for WhatsApp {
    fn id(&self) -> &str {
        "whatsapp"
    }
    fn name(&self) -> &str {
        "WhatsApp"
    }
    fn about(&self) -> &str {
        "Chats, with their pictures"
    }
    fn access(&self) -> Access {
        self.here.access(&[format!("{DIR}/ChatStorage.sqlite")], &["WhatsApp.app"])
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.here.path(DIR)]
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let dir = self.here.path(DIR);
        let d = Db::open(&dir.join("ChatStorage.sqlite"))?;
        if !d.has_table("ZWAMESSAGE") || !d.has_table("ZWACHATSESSION") {
            bail!("this version of WhatsApp keeps its chats in a way Crowler does not know yet");
        }
        let names = Names::read(&self.here);
        let mut ledger = Ledger::with(out, format!("{}|{}", settings(how, 1), names.mark()));

        let member = |c: &[&str]| d.any("ZWAGROUPMEMBER", "g", c);
        let mut members: HashMap<i64, (i64, String)> = HashMap::new();
        if d.has_table("ZWAGROUPMEMBER") {
            let sql = format!("SELECT g.Z_PK, g.ZCHATSESSION, g.ZMEMBERJID, {} FROM ZWAGROUPMEMBER g", member(&["ZCONTACTNAME", "ZFIRSTNAME"]));
            for (pk, chat, jid, name) in d.prepare(&sql)?.query_map([], |r| Ok((whole(r, 0), whole(r, 1), text(r, 2), text(r, 3))))?.flatten() {
                members.insert(pk, (chat, names.of(&jid, &name)));
            }
        }

        // 0: two people, 1: a group, 2: a list written to; 3 (status updates) and channels are left out
        let starred = d.col("ZWAMESSAGE", "m", &["ZSTARRED"]);
        let chats: Vec<(i64, String, String, i64, String)> = d
            .prepare(&format!(
                "SELECT s.Z_PK, s.ZCONTACTJID, s.ZPARTNERNAME, coalesce(s.ZSESSIONTYPE, 0),
                        count(*) || '.' || max(m.Z_PK) || '.' || coalesce(sum(m.ZMESSAGETYPE), 0) || '.' || coalesce(sum({starred}), 0) || '.' || coalesce(sum(length(m.ZTEXT)), 0)
                   FROM ZWACHATSESSION s JOIN ZWAMESSAGE m ON m.ZCHATSESSION = s.Z_PK
                  WHERE coalesce(s.ZSESSIONTYPE, 0) IN (0, 1, 2) AND coalesce(s.ZCONTACTJID, '') NOT LIKE '%status%'
                  GROUP BY s.Z_PK ORDER BY max(m.ZMESSAGEDATE) DESC"
            ))?
            .query_map([], |r| Ok((whole(r, 0), text(r, 1), text(r, 2), whole(r, 3), text(r, 4))))?
            .collect::<rusqlite::Result<_>>()?;

        let media = |c: &str| d.col("ZWAMEDIAITEM", "i", &[c]);
        let mut ask = d.prepare(&format!(
            "SELECT {}, m.Z_PK, m.ZISFROMME, m.ZGROUPMEMBER, m.ZMESSAGEDATE, m.ZTEXT, m.ZMESSAGETYPE, {starred}, {}, {}, {}
               FROM ZWAMESSAGE m LEFT JOIN ZWAMEDIAITEM i ON i.Z_PK = m.ZMEDIAITEM
              WHERE m.ZCHATSESSION = ?1 ORDER BY m.ZMESSAGEDATE, m.Z_PK",
            d.col("ZWAMESSAGE", "m", &["ZSTANZAID"]),
            media("ZMEDIALOCALPATH"),
            media("ZTITLE"),
            media("ZVCARDNAME"),
        ))?;

        let (all, mut stopped) = (chats.len() as u64, false);
        for (n, (pk, jid, partner, kind, mark)) in chats.into_iter().enumerate() {
            if out.stop() {
                stopped = true;
                break;
            }
            out.progress(n as u64, all);
            if ledger.same(&jid, &mark) {
                continue;
            }
            let group = kind != 0;
            let partner = partner.trim_matches(['\u{200e}', '\u{200f}', ' ']).to_string();
            let mut people: Vec<String> = if group { members.values().filter(|(c, _)| *c == pk).map(|(_, n)| n.clone()).collect() } else { vec![names.of(&jid, &partner)] };
            people.sort();
            people.dedup();
            let chat = Chat {
                name: if group { Some(partner).filter(|p| !p.is_empty()).unwrap_or_else(|| "WhatsApp group".into()) } else { people[0].clone() },
                open: if group || !jid.ends_with("@s.whatsapp.net") { "whatsapp://".into() } else { format!("whatsapp://send?phone={}", plain(&jid).0) },
                place: "WhatsApp".into(),
                id: jid,
                group,
                people,
            };
            let mut messages = vec![];
            let mut rows = ask.query([pk])?;
            while let Some(r) = rows.next()? {
                // 6 and 10: "Ana joined"; 14: taken back; 15: a sticker; 59: a call
                let kind = whole(r, 6);
                if matches!(kind, 6 | 10 | 14 | 15 | 59) {
                    continue;
                }
                let mut m = Message { id: Some(text(r, 0)).filter(|i| !i.is_empty()).unwrap_or_else(|| text(r, 1)), at: number(r, 4).and_then(|n| Dates::Apple.number(n)).unwrap_or(0), text: text(r, 5), starred: yes(r, 7), ..Default::default() };
                m.who = if yes(r, 2) { ME.into() } else { members.get(&whole(r, 3)).map(|(_, n)| n.clone()).unwrap_or_else(|| if group { "Someone".into() } else { chat.name.clone() }) };
                let (path, caption, file) = (text(r, 8), text(r, 9), text(r, 10));
                // the path starts in the folder "Message", which some versions write down too
                let full = [dir.join("Message").join(&path), dir.join(&path)].into_iter().find(|p| !path.is_empty() && p.is_file());
                match (kind, full) {
                    (1 | 38, Some(p)) if is_picture(&p) => m.pictures.push((Media::File(p.to_string_lossy().into_owned()), if m.text.is_empty() { caption } else { std::mem::take(&mut m.text) })),
                    (0, _) => {}
                    _ => {
                        let what = match kind {
                            1 | 38 => "[picture]".into(),
                            2 | 11 | 39 | 54 => "[video]".into(),
                            3 | 53 => "[voice message]".into(),
                            4 => format!("[contact: {file}]"),
                            5 => "[location]".into(),
                            8 => format!("[file: {}]", if caption.is_empty() { &file } else { &caption }),
                            46 => "[poll]".into(),
                            _ => String::new(),
                        };
                        let words = if matches!(kind, 1 | 2 | 7 | 11 | 38 | 39) { caption } else { String::new() };
                        m.text = [m.text, words, what].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
                    }
                }
                messages.push(m);
            }
            hand_in(&chat, &mark, messages, how, &mut ledger, out)?;
        }
        Ok(ledger.close(out, !stopped))
    }
}
