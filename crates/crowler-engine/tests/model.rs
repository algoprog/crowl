//! What needs the real model, so only when asked for:
//! CROWLER_MODEL=/where/it/is.gguf cargo test -p crowler-engine --test model -- --ignored

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn say(to: &mut impl Write, what: &Value) {
    let h = serde_json::to_vec(what).unwrap();
    to.write_all(&(h.len() as u32).to_le_bytes()).unwrap();
    to.write_all(&h).unwrap();
    to.write_all(&0u64.to_le_bytes()).unwrap();
    to.flush().unwrap();
}
fn hear(from: &mut impl Read) -> Value {
    let mut some = |n: usize| {
        let mut b = vec![0; n];
        from.read_exact(&mut b).unwrap();
        b
    };
    let n = u32::from_le_bytes(some(4).try_into().unwrap()) as usize;
    let head = serde_json::from_slice(&some(n)).unwrap();
    let n = u64::from_le_bytes(some(8).try_into().unwrap()) as usize;
    some(n);
    head
}

#[test]
#[ignore]
fn the_helper_ends_quietly_when_the_engine_is_gone() {
    let model = std::env::var("CROWLER_MODEL").expect("CROWLER_MODEL says where the model is");
    let text = |words: usize| "the ferry leaves at noon ".repeat(words / 5);
    // before it learned anything, after that, in the middle of it, and when nobody reads its answers either
    for (learned, busy, deaf) in [(false, false, false), (true, false, false), (true, true, false), (true, true, true)] {
        for _ in 0..3 {
            let mut c = Command::new(env!("CARGO_BIN_EXE_crowler-engine")).arg("--crowler-meaning").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
            let (mut to, mut from) = (c.stdin.take().unwrap(), c.stdout.take().unwrap());
            say(&mut to, &json!({"model": model, "vision": null, "gpu": true}));
            assert_eq!(hear(&mut from)["error"], Value::Null);
            if learned {
                say(&mut to, &json!({"id": 1, "what": {"Texts": [text(40), text(60)]}}));
                assert_eq!(hear(&mut from)["error"], Value::Null);
            }
            if busy {
                say(&mut to, &json!({"id": 2, "what": {"Texts": vec![text(300); 32]}}));
                std::thread::sleep(Duration::from_millis(150));
            }
            if deaf {
                drop(from);
            }
            drop(to);
            let since = Instant::now();
            let how = loop {
                match c.try_wait().unwrap() {
                    Some(s) => break s,
                    None if since.elapsed() > Duration::from_secs(30) => {
                        c.kill().unwrap();
                        panic!("it is still there (learned {learned}, busy {busy}, deaf {deaf})");
                    }
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            };
            assert!(how.success(), "{how} (learned {learned}, busy {busy}, deaf {deaf})");
        }
    }
}
