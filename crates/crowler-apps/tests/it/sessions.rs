use std::io::Write;

use crowler_apps::Os;
use crowler_core::Kind;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done};
use rusqlite::params;
use serde_json::{Value, json};

use crate::kit::*;

fn iso(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).unwrap().to_string()
}
fn lines(all: &[Value]) -> String {
    all.iter().map(|v| format!("{v}\n")).collect()
}
fn add(h: &Home, p: &str, more: &str) {
    std::fs::OpenOptions::new().append(true).open(h.path(p)).unwrap().write_all(more.as_bytes()).unwrap();
}
fn code(h: &Home) -> String {
    h.here().home.join("code/shop").to_string_lossy().into_owned()
}
fn first(s: &mut Shelf, h: &Home, id: &str) {
    let r = h.reader(id);
    assert_eq!(r.access(), Access::Ready, "{id}");
    assert!(!r.watch().is_empty());
    assert_eq!(s.read(&*r, &AppSource::default()), Done::Whole);
    assert_eq!(s.tray.warnings, Vec::<String>::new());
    s.quiet(&*r, &AppSource::default());
}

/// After a change, what was handed in and what is gone; and then nothing more to do.
#[track_caller]
fn then(s: &mut Shelf, h: &Home, id: &str, put: &[&str], gone: &[&str]) {
    let r = h.reader(id);
    s.read(&*r, &AppSource::default());
    s.did(put, gone);
    s.quiet(&*r, &AppSource::default());
}

fn claude(at: i64, who: &str, content: Value, cwd: &str) -> Value {
    json!({"type": who, "timestamp": iso(at), "cwd": cwd, "sessionId": "s", "message": {"role": who, "content": content}})
}

#[test]
fn claude_code() {
    let h = Home::new();
    let cwd = code(&h);
    let f = ".claude/projects/-code-shop/11111111-aaaa.jsonl";
    let mut hidden = claude(T, "user", json!("do not keep me"), &cwd);
    hidden["isMeta"] = json!(true);
    let mut helper = claude(T, "user", json!("nor me"), &cwd);
    helper["isSidechain"] = json!(true);
    h.write(
        f,
        lines(&[
            json!({"type": "file-history-snapshot", "snapshot": {}}),
            hidden,
            helper,
            claude(T, "user", json!("<command-name>/clear</command-name>\n<command-args></command-args>"), &cwd),
            claude(T, "user", json!([{"type": "text", "text": "<system-reminder>be good</system-reminder>\nThe basket is empty after login 🧺"}]), &cwd),
            claude(T + 1000, "assistant", json!([{"type": "thinking", "thinking": "secret thoughts"}, {"type": "text", "text": "I will look."}]), &cwd),
            claude(T + 2000, "assistant", json!([{"type": "tool_use", "name": "Bash", "input": {"command": "cargo test basket"}}, {"type": "tool_use", "name": "Edit", "input": {"file_path": format!("{cwd}/src/basket.rs")}}]), &cwd),
            claude(T + 3000, "user", json!([{"type": "tool_result", "tool_use_id": "x", "content": "5000 lines of output"}]), &cwd),
            claude(T + 4000, "assistant", json!([{"type": "text", "text": "Fixed: the basket is now kept.\nשלום"}]), &cwd),
        ]),
    );
    h.write(".claude/projects/-code-shop/agent-1.jsonl", lines(&[claude(T, "user", json!("a helper's own file"), &cwd)]));
    h.write(".claude/projects/-code-shop/22222222-bbbb.jsonl", lines(&[json!({"type": "summary", "summary": "nobody asked"})]));
    let mut s = Shelf::default();
    first(&mut s, &h, "claude-code");
    assert_eq!(s.names(), ["11111111-aaaa"]);
    let i = s.get("11111111-aaaa");
    assert_eq!((i.kind, i.title.as_str(), i.place.as_str(), i.open.as_str(), &i.extra["resume"]), (Some(Kind::Session), "The basket is empty after login 🧺", "~/code/shop", cwd.as_str(), &json!("claude --resume 11111111-aaaa")));
    assert_eq!((i.created, i.modified), (Some(T), Some(T + 4000)));
    assert_eq!(words(i), "Me: The basket is empty after login 🧺\nClaude: I will look.\n$ cargo test basket\nchanged src/basket.rs\nFixed: the basket is now kept.\nשלום");

    // it goes on, with a line that is still being written
    add(&h, f, &lines(&[claude(T + 9000, "user", json!("thanks, now the prices"), &cwd)]));
    add(&h, f, "{\"type\":\"assistant\",\"message\":{\"content\":\"half");
    let r = h.reader("claude-code");
    s.read(&*r, &AppSource::default());
    s.did(&["11111111-aaaa"], &[]);
    assert!(words(s.get("11111111-aaaa")).ends_with("now the prices"));
    add(&h, f, " a line, now whole\"}}\n");
    s.read(&*r, &AppSource::default());
    assert!(words(s.get("11111111-aaaa")).ends_with("half a line, now whole"));
    // its own title, then left out by its folder, then deleted
    add(&h, f, &lines(&[json!({"type": "custom-title", "customTitle": "Basket", "sessionId": "s"})]));
    s.read(&*r, &AppSource::default());
    assert_eq!(s.get("11111111-aaaa").title, "Basket");
    s.read(&*r, &AppSource { skip: vec!["~/code/*".into()], ..Default::default() });
    assert!(s.names().is_empty());
    s.read(&*r, &AppSource::default());
    assert_eq!(s.names().len(), 1);
    std::fs::remove_file(h.path(f)).unwrap();
    s.read(&*r, &AppSource::default());
    s.did(&[], &["11111111-aaaa"]);
}

#[test]
fn a_long_session_is_in_parts_and_only_the_last_is_read_again() {
    let h = Home::new();
    let cwd = code(&h);
    let f = ".claude/projects/-code-shop/long.jsonl";
    let talk = |from: i64, to: i64| lines(&(from..to).flat_map(|i| [claude(T + i * 1000, "user", json!(format!("Question {i}")), &cwd), claude(T + i * 1000 + 500, "assistant", json!([{"type": "text", "text": format!("Answer {i}: {}", "word ".repeat(200))}]), &cwd)]).collect::<Vec<_>>());
    h.write(f, talk(0, 100));
    let mut s = Shelf::default();
    first(&mut s, &h, "claude-code");
    assert_eq!(s.names(), ["long", "long#2", "long#3"]);
    assert_eq!((s.get("long#2").title.as_str(), s.get("long").title.as_str()), ("Question 0 (part 2)", "Question 0"));
    assert!(s.get("long").parts.len() < 60);
    let whole = s.tray.items.clone();
    // grown a little: the last part only; grown much: a new part too
    add(&h, f, &talk(100, 101));
    let r = h.reader("claude-code");
    s.read(&*r, &AppSource::default());
    s.did(&["long#3"], &[]);
    add(&h, f, &talk(101, 150));
    s.read(&*r, &AppSource::default());
    s.did(&["long#3", "long#4"], &[]);
    // what was read bit by bit is the same as what is read at once
    let mut other = Shelf::default();
    other.read(&*r, &AppSource::default());
    assert_eq!(other.names(), s.names());
    for (k, i) in &other.tray.items {
        assert_eq!((&i.version, &i.title, words(i)), (&s.get(k).version, &s.get(k).title, words(s.get(k))), "{k}");
    }
    assert_eq!(whole["long"].version, s.get("long").version);
    // a new title is on every part; a file written anew is read anew
    add(&h, f, &lines(&[json!({"type": "custom-title", "customTitle": "Words"})]));
    s.read(&*r, &AppSource::default());
    assert_eq!((s.put.len(), s.get("long#2").title.as_str()), (4, "Words (part 2)"));
    h.write(f, talk(500, 502));
    s.read(&*r, &AppSource::default());
    s.did(&["long"], &["long#2", "long#3", "long#4"]);
}

fn codex(at: i64, payload: Value) -> Value {
    json!({"timestamp": iso(at), "type": "response_item", "payload": payload})
}

#[test]
fn codex_sessions_and_archived_ones() {
    let h = Home::new();
    let cwd = code(&h);
    let id = "0199a213-81c0-7800-8aa1-bbab2a035a53";
    let f = format!(".codex/sessions/2026/03/01/rollout-2026-03-01T12-00-00-{id}.jsonl");
    let meta = |source: Value| json!({"timestamp": iso(T), "type": "session_meta", "payload": {"id": id, "cwd": cwd, "source": source}});
    h.write(
        &f,
        lines(&[
            meta(json!("cli")),
            codex(T, json!({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "rules"}]})),
            codex(T, json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "# AGENTS.md instructions for /x\n<INSTRUCTIONS>a</INSTRUCTIONS>"}, {"type": "input_text", "text": "<environment_context>\n<cwd>/x</cwd></environment_context>"}]})),
            codex(T, json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Make the prices round"}]})),
            json!({"timestamp": iso(T), "type": "event_msg", "payload": {"type": "user_message", "message": "Make the prices round"}}),
            codex(T, json!({"type": "reasoning", "summary": []})),
            codex(T, json!({"type": "function_call", "name": "exec_command", "arguments": "{\"cmd\":\"rg price\"}"})),
            codex(T, json!({"type": "function_call_output", "output": "lots"})),
            codex(T, json!({"type": "custom_tool_call", "name": "apply_patch", "input": format!("*** Begin Patch\n*** Update File: {cwd}/price.py\n")})),
            codex(T + 5000, json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "They are round now."}]})),
        ]),
    );
    h.write(".codex/archived_sessions/rollout-2026-02-01T12-00-00-0199a213-81c0-7800-8aa1-000000000000.jsonl", lines(&[meta(json!("cli")), codex(T, json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "An old one"}]}))]));
    h.write(".codex/sessions/2026/03/01/rollout-2026-03-01T13-00-00-0199a213-81c0-7800-8aa1-111111111111.jsonl", lines(&[meta(json!({"subagent": "review"})), codex(T, json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "a helper"}]}))]));
    h.write(".codex/session_index.jsonl", lines(&[json!({"id": id, "thread_name": "Prices"}), json!({"id": id, "thread_name": "Round prices"})]));
    let mut s = Shelf::default();
    first(&mut s, &h, "codex");
    assert_eq!(s.names(), ["0199a213-81c0-7800-8aa1-000000000000", id]);
    let i = s.get(id);
    assert_eq!((i.title.as_str(), i.place.as_str(), &i.extra["resume"]), ("Round prices", "~/code/shop", &json!(format!("codex resume {id}"))));
    assert_eq!(words(i), "Me: Make the prices round\n$ rg price\nchanged price.py\nCodex: They are round now.");
    // it goes on; another starts; the archived one is deleted
    let say = |words: &str| codex(T + 9000, json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": words}]}));
    add(&h, &f, &lines(&[say("And the taxes 🧾")]));
    let new = "0199a213-81c0-7800-8aa1-222222222222";
    h.write(&format!(".codex/sessions/2026/03/02/rollout-2026-03-02T12-00-00-{new}.jsonl"), lines(&[meta(json!("vscode")), say("مرحبا")]));
    std::fs::remove_file(h.path(".codex/archived_sessions/rollout-2026-02-01T12-00-00-0199a213-81c0-7800-8aa1-000000000000.jsonl")).unwrap();
    then(&mut s, &h, "codex", &[id, new], &["0199a213-81c0-7800-8aa1-000000000000"]);
    // a new name in the list
    add(&h, ".codex/session_index.jsonl", &lines(&[json!({"id": id, "thread_name": "Taxes"})]));
    then(&mut s, &h, "codex", &[id], &[]);
    // archived: the same session at another place
    let old = h.path(&f);
    std::fs::rename(&old, h.path(&format!(".codex/archived_sessions/{}", old.file_name().unwrap().to_string_lossy()))).unwrap();
    then(&mut s, &h, "codex", &[], &[]);
}

#[test]
fn hydor_takes_only_what_the_other_two_do_not_have() {
    let h = Home::new();
    let cwd = code(&h);
    let talk = |q: &str| lines(&[claude(T, "user", json!(q), &cwd), claude(T, "assistant", json!([{"type": "text", "text": "Yes."}]), &cwd)]);
    let own = h.write(".naget-agent/accounts/two/projects/-code-shop/s1.jsonl", talk("In Hydor's own folder?"));
    let shared = h.write(".claude/projects/-code-shop/s2.jsonl", talk("In the shared folder?"));
    let codex_one = h.write(".naget-agent/accounts/cx/sessions/2026/03/01/rollout-2026-03-01T12-00-00-s3.jsonl", lines(&[codex(T, json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "With Codex?"}]}))]));
    h.write(".config/hydor.env", "A=1\nPORT=9001\n");
    let c = h.db(".naget-agent/naget-agent.db", "CREATE TABLE sessions(key TEXT, agent TEXT, id TEXT, path TEXT, title TEXT, cwd TEXT, first_prompt TEXT, created_at INT, updated_at INT, parent_key TEXT, hidden INT); CREATE TABLE app_sessions(key TEXT, title TEXT, archived INT);");
    for (key, agent, path, hidden) in [("claude:s1", "claude", &own, 0), ("claude:s2", "claude", &shared, 0), ("codex:s3", "codex", &codex_one, 0), ("claude:s4", "claude", &own, 1)] {
        c.execute("INSERT INTO sessions VALUES (?1, ?2, ?1, ?3, 'a title', '', '', 1, 1772366400000, NULL, ?4)", params![key, agent, path.to_str().unwrap(), hidden]).unwrap();
    }
    c.execute_batch("INSERT INTO app_sessions VALUES ('claude:s1', 'My name for it', 1)").unwrap();
    let mut s = Shelf::default();
    first(&mut s, &h, "hydor");
    assert_eq!(s.names(), ["claude:s1", "codex:s3"]);
    let i = s.get("claude:s1");
    assert_eq!((i.title.as_str(), i.open.as_str(), &i.extra["archived"], words(i).as_str()), ("My name for it", "http://127.0.0.1:9001/s/claude:s1", &json!(true), "Me: In Hydor's own folder?\nClaude: Yes."));
    // a new name counts as a change
    c.execute_batch("UPDATE app_sessions SET title = 'Another name'").unwrap();
    let r = h.reader("hydor");
    s.read(&*r, &AppSource::default());
    s.did(&["claude:s1"], &[]);
    std::fs::remove_file(&codex_one).unwrap();
    add(&h, own.strip_prefix(h.here().home).unwrap().to_str().unwrap(), &talk("And more?"));
    let codex_two = h.write(".naget-agent/accounts/cx/sessions/2026/03/02/rollout-2026-03-02T12-00-00-s5.jsonl", lines(&[codex(T, json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "A new one"}]}))]));
    c.execute("INSERT INTO sessions VALUES ('codex:s5', 'codex', 's5', ?1, 'a title', '', '', 1, 1772366400000, NULL, 0)", [codex_two.to_str().unwrap()]).unwrap();
    then(&mut s, &h, "hydor", &["claude:s1", "codex:s5"], &["codex:s3"]);
    s.read(&*r, &AppSource { with: json!({"all": true, "port": 1234}).as_object().unwrap().clone(), ..Default::default() });
    assert_eq!((s.names(), s.get("claude:s2").open.as_str()), (vec!["claude:s1", "claude:s2", "codex:s5"], "http://127.0.0.1:1234/s/claude:s2"));
}

#[test]
fn cursor_talks_of_old_and_new_versions() {
    let h = Home::new();
    let cwd = code(&h);
    let base = "Library/Application Support/Cursor/User";
    let c = h.db(&format!("{base}/globalStorage/state.vscdb"), "CREATE TABLE ItemTable(key TEXT UNIQUE, value BLOB); CREATE TABLE cursorDiskKV(key TEXT UNIQUE, value BLOB);");
    let put = |k: &str, v: Value| {
        c.execute("INSERT OR REPLACE INTO cursorDiskKV VALUES (?1, ?2)", params![k, v.to_string().into_bytes()]).unwrap();
    };
    put("composerData:n1", json!({"name": "Cart bug", "createdAt": T, "lastUpdatedAt": T + 9000, "workspaceIdentifier": {"id": "w1", "uri": {"fsPath": cwd}}, "fullConversationHeadersOnly": [{"bubbleId": "b2", "type": 1}, {"bubbleId": "b1", "type": 2}, {"bubbleId": "b3", "type": 2}]}));
    put("bubbleId:n1:b1", json!({"type": 2, "text": "Looking.", "createdAt": iso(T + 1000), "toolFormerData": {"name": "run_terminal_command_v2", "params": "{\"command\":\"npm test\"}"}}));
    put("bubbleId:n1:b2", json!({"type": 1, "text": "The cart is empty", "createdAt": iso(T)}));
    put("bubbleId:n1:b3", json!({"type": 2, "text": "Done ✅", "createdAt": iso(T + 2000), "thinking": {"text": "hm"}}));
    put("bubbleId:n1:b9", json!({"type": 1, "text": "taken back", "createdAt": iso(T)}));
    put("composerData:o1", json!({"createdAt": T, "lastUpdatedAt": T, "conversation": [{"type": 1, "text": "An older talk"}, {"type": 2, "text": "Indeed."}]}));
    put("composerData:empty", json!({"createdAt": T, "lastUpdatedAt": T, "conversation": []}));
    c.execute("INSERT INTO cursorDiskKV VALUES ('composerData:broken', 'not json')", []).unwrap();
    h.write(&format!("{base}/workspaceStorage/w0/workspace.json"), json!({"folder": "file:///Users/x/old%20shop"}).to_string());
    let w = h.db(&format!("{base}/workspaceStorage/w0/state.vscdb"), "CREATE TABLE ItemTable(key TEXT UNIQUE, value BLOB)");
    w.execute("INSERT INTO ItemTable VALUES ('composer.composerData', ?1)", [json!({"allComposers": [{"composerId": "o1"}]}).to_string()]).unwrap();
    let mut s = Shelf::default();
    first(&mut s, &h, "cursor");
    assert_eq!(s.names(), ["n1", "o1"]);
    assert_eq!((s.get("n1").title.as_str(), s.get("n1").place.as_str(), words(s.get("n1")).as_str()), ("Cart bug", "~/code/shop", "Me: The cart is empty\nCursor: Looking.\n$ npm test\nDone ✅"));
    assert_eq!((s.get("o1").title.as_str(), s.get("o1").place.as_str()), ("An older talk", "/Users/x/old shop"));
    c.execute_batch("DELETE FROM cursorDiskKV WHERE key = 'composerData:o1'").unwrap();
    put("composerData:n2", json!({"createdAt": T, "lastUpdatedAt": T, "conversation": [{"type": 1, "text": "New"}]}));
    put("bubbleId:n1:b4", json!({"type": 1, "text": "And the total?", "createdAt": iso(T + 60_000)}));
    put("composerData:n1", json!({"name": "Cart bug", "createdAt": T, "lastUpdatedAt": T + 60_000, "workspaceIdentifier": {"id": "w1", "uri": {"fsPath": cwd}}, "fullConversationHeadersOnly": [{"bubbleId": "b2", "type": 1}, {"bubbleId": "b1", "type": 2}, {"bubbleId": "b3", "type": 2}, {"bubbleId": "b4", "type": 1}]}));
    then(&mut s, &h, "cursor", &["n1", "n2"], &["o1"]);
    assert!(words(s.get("n1")).ends_with("Me: And the total?"));
}

#[test]
fn copilot_chat_in_both_forms() {
    let h = Home::of(Os::Linux);
    let dir = ".config/Code/User/workspaceStorage/w1";
    h.write(&format!("{dir}/workspace.json"), json!({"folder": format!("file://{}/code/shop", h.in_address())}).to_string());
    let ask = |q: &str, a: Value| json!({"requestId": q, "timestamp": T, "message": {"text": q}, "response": a});
    h.write(&format!("{dir}/chatSessions/a.json"), json!({"sessionId": "a", "creationDate": T, "lastMessageDate": T + 5, "customTitle": "Names", "requests": [ask("Rename it?", json!([{"value": "In "}, {"kind": "inlineReference", "inlineReference": {"path": "/x/names.ts"}}, {"value": " I did."}, {"kind": "thinking", "value": "hm"}]))]}).to_string());
    let f = format!("{dir}/chatSessions/b.jsonl");
    h.write(
        &f,
        lines(&[
            json!({"kind": 0, "v": {"sessionId": "b", "creationDate": T, "requests": []}}),
            json!({"kind": 2, "k": ["requests"], "v": [ask("Run the tests", json!([]))]}),
            json!({"kind": 2, "k": ["requests", 0, "response"], "v": [{"kind": "toolInvocationSerialized", "toolSpecificData": {"kind": "terminal", "commandLine": {"original": "npm test"}}}, {"value": "All pass."}]}),
        ]),
    );
    let mut s = Shelf::default();
    first(&mut s, &h, "copilot-chat");
    assert_eq!((s.get("a").title.as_str(), s.get("a").place.as_str(), words(s.get("a")).as_str()), ("Names", "~/code/shop", "Me: Rename it?\nCopilot: In names.ts I did."));
    assert_eq!(words(s.get("b")), "Me: Run the tests\n$ npm test\nCopilot: All pass.");
    add(&h, &f, &lines(&[json!({"kind": 1, "k": ["customTitle"], "v": "Tests"}), json!({"kind": 1, "k": ["requests", 9999999, "x"], "v": 1})]));
    s.read(&*h.reader("copilot-chat"), &AppSource::default());
    s.did(&["b"], &[]);
    assert_eq!(s.get("b").title, "Tests");
    h.write(&format!("{dir}/chatSessions/c.json"), json!({"sessionId": "c", "creationDate": T, "requests": [ask("", json!([])), ask("New", json!([]))]}).to_string());
    std::fs::remove_file(h.path(&format!("{dir}/chatSessions/a.json"))).unwrap();
    then(&mut s, &h, "copilot-chat", &["c"], &["a"]);
}

#[test]
fn gemini_cli_in_both_forms() {
    let h = Home::new();
    h.write(".gemini/projects.json", json!({"projects": {code(&h): "shop"}}).to_string());
    let m = |id: &str, kind: &str, text: Value| json!({"id": id, "timestamp": iso(T), "type": kind, "content": text});
    h.write(".gemini/tmp/shop/chats/session-1.json", json!({"sessionId": "g1", "startTime": iso(T), "lastUpdated": iso(T), "summary": "Shop talk", "messages": [m("1", "user", json!([{"text": "Hello"}])), m("2", "gemini", json!("Hi there")), m("3", "info", json!("update available"))]}).to_string());
    h.write(
        ".gemini/tmp/shop/chats/session-2.jsonl",
        lines(&[
            json!({"sessionId": "g2", "projectHash": "h", "startTime": iso(T), "kind": "main"}),
            m("1", "user", json!("First")),
            m("2", "gemini", json!("draft")),
            m("2", "gemini", json!("Answer")),
            m("3", "user", json!("wrong question")),
            json!({"$rewindTo": "3"}),
            json!({"id": "4", "timestamp": iso(T), "type": "gemini", "content": "", "toolCalls": [{"name": "run_shell_command", "args": {"command": "ls"}}]}),
            json!({"$set": {"summary": "Second"}}),
        ]),
    );
    h.write(".gemini/tmp/shop/chats/session-3.json", json!({"sessionId": "g3", "kind": "subagent", "messages": [m("1", "user", json!("helper"))]}).to_string());
    let mut s = Shelf::default();
    first(&mut s, &h, "gemini-cli");
    assert_eq!(s.names(), ["g1", "g2"]);
    assert_eq!((s.get("g1").title.as_str(), s.get("g1").place.as_str(), words(s.get("g1")).as_str()), ("Shop talk", "~/code/shop", "Me: Hello\nGemini: Hi there"));
    assert_eq!((s.get("g2").title.as_str(), words(s.get("g2")).as_str()), ("Second", "Me: First\nGemini: Answer\n$ ls"));
    add(&h, ".gemini/tmp/shop/chats/session-2.jsonl", &lines(&[m("5", "user", json!("Second question"))]));
    h.write(".gemini/tmp/shop/chats/session-4.json", json!({"sessionId": "g4", "startTime": iso(T), "messages": [m("1", "user", json!("New"))]}).to_string());
    std::fs::remove_file(h.path(".gemini/tmp/shop/chats/session-1.json")).unwrap();
    then(&mut s, &h, "gemini-cli", &["g2", "g4"], &["g1"]);
}

#[test]
fn opencode_in_its_three_forms() {
    let h = Home::new();
    let c = h.db(
        ".local/share/opencode/opencode.db",
        "CREATE TABLE session_v2(id TEXT, parent_id TEXT, directory TEXT, title TEXT, time_created INT, time_updated INT); CREATE TABLE session_message(id TEXT, session_id TEXT, type TEXT, seq INT, time_created INT, time_updated INT, data TEXT);
         CREATE TABLE session(id TEXT, parent_id TEXT, directory TEXT, title TEXT, time_created INT, time_updated INT); CREATE TABLE message(id TEXT, session_id TEXT, time_created INT, data TEXT); CREATE TABLE part(id TEXT, message_id TEXT, session_id TEXT, data TEXT);",
    );
    for (table, id, title) in [("session_v2", "ses_1", "New session - 2026"), ("session", "ses_1", "older copy"), ("session", "ses_2", "Middle"), ("session_v2", "ses_h", "helper")] {
        c.execute(&format!("INSERT INTO {table} VALUES (?1, ?2, ?3, ?4, {T}, {T})"), params![id, (id == "ses_h").then_some("ses_1"), code(&h), title]).unwrap();
    }
    for (seq, kind, data) in [
        (1, "user", json!({"text": "Add a test"})),
        (2, "synthetic", json!({"text": "not me"})),
        (3, "assistant", json!({"content": [{"type": "reasoning", "text": "hm"}, {"type": "text", "text": "Added."}, {"type": "tool", "name": "shell", "state": {"input": {"command": "make test"}}}]})),
    ] {
        c.execute(&format!("INSERT INTO session_message VALUES (?1, 'ses_1', ?2, ?1, {T}, {T}, ?3)"), params![seq, kind, data.to_string()]).unwrap();
    }
    c.execute_batch(&format!(r#"INSERT INTO message VALUES ('m1', 'ses_2', {T}, '{{"role":"user"}}'); INSERT INTO part VALUES ('p1', 'm1', 'ses_2', '{{"type":"text","text":"In tables"}}'), ('p2', 'm1', 'ses_2', '{{"type":"text","text":"injected","synthetic":true}}')"#)).unwrap();
    let st = ".local/share/opencode/storage";
    h.write(&format!("{st}/session/p/ses_3.json"), json!({"id": "ses_3", "directory": code(&h), "title": "Files", "time": {"created": T, "updated": T}}).to_string());
    h.write(&format!("{st}/message/ses_3/msg_1.json"), json!({"id": "msg_1", "role": "user", "time": {"created": T}}).to_string());
    h.write(&format!("{st}/part/msg_1/prt_1.json"), json!({"type": "text", "text": "In files"}).to_string());
    let mut s = Shelf::default();
    first(&mut s, &h, "opencode");
    assert_eq!(s.names(), ["ses_1", "ses_2", "ses_3"]);
    assert_eq!((s.get("ses_1").title.as_str(), words(s.get("ses_1")).as_str()), ("Add a test", "Me: Add a test\nOpenCode: Added.\n$ make test"));
    assert_eq!((words(s.get("ses_2")), words(s.get("ses_3"))), ("Me: In tables".into(), "Me: In files".into()));
    c.execute_batch(&format!("UPDATE session_v2 SET title = 'Tests', time_updated = {T} + 1 WHERE id = 'ses_1'; DELETE FROM session WHERE id = 'ses_2'; INSERT INTO session_v2 VALUES ('ses_4', NULL, '/x', NULL, {T}, {T}); INSERT INTO session_message VALUES ('n', 'ses_4', 'user', 1, {T}, {T}, '{{\"text\":\"New\"}}')")).unwrap();
    then(&mut s, &h, "opencode", &["ses_1", "ses_4"], &["ses_2"]);
}

#[test]
fn zed_threads() {
    let h = Home::new();
    let c = h.db("Library/Application Support/Zed/threads/threads.db", "CREATE TABLE threads(id TEXT PRIMARY KEY, summary TEXT, updated_at TEXT, data_type TEXT, data BLOB, parent_id TEXT, folder_paths TEXT, created_at TEXT)");
    let v = json!({"messages": [{"User": {"id": "1", "content": [{"Text": "Why slow?"}, {"Mention": {}}]}}, "Resume", {"Agent": {"content": [{"Thinking": {"text": "hm"}}, {"Text": "It sorts twice."}, {"ToolUse": {"name": "terminal", "input": {"command": "time ./run"}}}]}}]});
    let packed = ruzstd::encoding::compress_to_vec(v.to_string().as_bytes(), ruzstd::encoding::CompressionLevel::Fastest);
    c.execute("INSERT INTO threads VALUES ('t1', 'Slow sort', ?1, 'zstd', ?2, NULL, ?3, NULL)", params![iso(T), packed, code(&h)]).unwrap();
    let old = json!({"messages": [{"role": "user", "segments": [{"type": "text", "text": "Older form"}]}, {"role": "assistant", "segments": [{"type": "thinking", "text": "x"}, {"type": "text", "text": "Yes"}]}]});
    c.execute("INSERT INTO threads VALUES ('t2', '', ?1, 'json', ?2, NULL, NULL, NULL)", params![iso(T), old.to_string().into_bytes()]).unwrap();
    let mut s = Shelf::default();
    first(&mut s, &h, "zed");
    assert_eq!((s.get("t1").title.as_str(), s.get("t1").place.as_str(), words(s.get("t1")).as_str()), ("Slow sort", "~/code/shop", "Me: Why slow?\nZed: It sorts twice.\n$ time ./run"));
    assert_eq!((s.get("t2").title.as_str(), words(s.get("t2")).as_str()), ("Older form", "Me: Older form\nZed: Yes"));
    // one that cannot be read is told, and does not take the others along
    c.execute("INSERT INTO threads VALUES ('t3', 'Bad', ?1, 'zstd', x'00', NULL, NULL, NULL)", [iso(T)]).unwrap();
    s.read(&*h.reader("zed"), &AppSource::default());
    assert_eq!((s.names().len(), s.tray.warnings.len()), (2, 1));
    c.execute("DELETE FROM threads WHERE id IN ('t2', 't3')", []).unwrap();
    c.execute("UPDATE threads SET updated_at = ?1, data_type = 'json', data = ?2 WHERE id = 't1'", params![iso(T + 1000), old.to_string().into_bytes()]).unwrap();
    c.execute("INSERT INTO threads VALUES ('t4', 'New', ?1, 'json', ?2, NULL, NULL, NULL)", params![iso(T), old.to_string().into_bytes()]).unwrap();
    then(&mut s, &h, "zed", &["t1", "t4"], &["t2"]);
}

#[test]
fn continue_lm_studio_and_aider() {
    let h = Home::new();
    h.write(".continue/sessions/sessions.json", "[]");
    h.write(".continue/sessions/c1.json", json!({"sessionId": "c1", "title": "New Session", "workspaceDirectory": format!("file://{}/code/shop", h.in_address()), "history": [{"message": {"role": "user", "content": [{"type": "text", "text": "Explain"}, {"type": "imageUrl"}]}}, {"message": {"role": "thinking", "content": "hm"}}, {"message": {"role": "assistant", "content": "It adds.", "toolCalls": [{"function": {"name": "run_terminal_command", "arguments": "{\"command\":\"ls\"}"}}]}}]}).to_string());
    let mut s = Shelf::default();
    first(&mut s, &h, "continue");
    assert_eq!((s.get("c1").title.as_str(), s.get("c1").place.as_str(), words(s.get("c1")).as_str()), ("Explain", "~/code/shop", "Me: Explain\nContinue: It adds.\n$ ls"));
    let one = |id: &str, title: &str, words: &str| h.write(&format!(".continue/sessions/{id}.json"), json!({"sessionId": id, "title": title, "history": [{"message": {"role": "user", "content": words}}]}).to_string());
    one("c1", "Adding", "Explain more");
    one("c2", "", "New");
    then(&mut s, &h, "continue", &["c1", "c2"], &[]);
    std::fs::remove_file(h.path(".continue/sessions/c2.json")).unwrap();
    then(&mut s, &h, "continue", &[], &["c2"]);

    h.write(
        ".lmstudio/conversations/work/17.conversation.json",
        json!({"name": "Poem", "createdAt": T, "messages": [{"currentlySelected": 1, "versions": [{"role": "user", "content": [{"type": "text", "text": "old"}]}, {"role": "user", "type": "singleStep", "content": [{"type": "text", "text": "A poem"}]}]},
            {"currentlySelected": 0, "versions": [{"role": "assistant", "type": "multiStep", "steps": [{"type": "contentBlock", "style": {"type": "thinking"}, "content": [{"type": "text", "text": "hm"}]}, {"type": "contentBlock", "content": [{"type": "text", "text": "Roses"}]}]}]}]})
        .to_string(),
    );
    let mut s = Shelf::default();
    first(&mut s, &h, "lm-studio");
    assert_eq!((s.get("lm 17").title.as_str(), s.get("lm 17").created, words(s.get("lm 17")).as_str()), ("Poem", Some(T), "Me: A poem\nAssistant: Roses"));
    let one = |id: &str, words: &str| h.write(&format!(".lmstudio/conversations/{id}.conversation.json"), json!({"name": "", "createdAt": T, "messages": [{"versions": [{"role": "user", "content": [{"type": "text", "text": words}]}]}]}).to_string());
    one("work/17", "Another poem");
    one("18", "قصيدة");
    then(&mut s, &h, "lm-studio", &["lm 17", "lm 18"], &[]);
    std::fs::remove_file(h.path(".lmstudio/conversations/18.conversation.json")).unwrap();
    then(&mut s, &h, "lm-studio", &[], &["lm 18"]);

    let f = "code/shop/.aider.chat.history.md";
    h.write(f, "\n# aider chat started at 2026-03-01 12:00:00\n\n> Aider v0.80\n> Main model: x\n\n#### add a price\n#### in euros\n\nI added it:\n\n```py\nprice = 1\n```\n\n> Applied edit to shop.py\n\n# aider chat started at 2026-03-02 12:00:00\n\n#### and tax\n");
    let mut s = Shelf::default();
    first(&mut s, &h, "aider");
    assert_eq!(s.names().len(), 2);
    assert_eq!((words(s.titled("add a price")).as_str(), s.titled("add a price").place.as_str()), ("Me: add a price\nin euros\nAider: I added it:\n\n```py\nprice = 1\n```", "~/code/shop"));
    add(&h, f, "\nTax is 19%.\n");
    s.read(&*h.reader("aider"), &AppSource::default());
    assert_eq!((s.put.len(), s.same.len(), s.gone.len()), (1, 1, 0));
    add(&h, f, "\n# aider chat started at 2026-03-03 12:00:00\n\n#### a third\n");
    s.read(&*h.reader("aider"), &AppSource::default());
    assert_eq!((s.put.len(), s.gone.len()), (1, 0));
    std::fs::remove_file(h.path(f)).unwrap();
    s.read(&*h.reader("aider"), &AppSource::default());
    assert_eq!((s.put.len(), s.gone.len(), s.names().len()), (0, 3, 0));
}
