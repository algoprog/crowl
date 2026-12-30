//! Stands in for Naget's program in the tests: it makes, changes and reads an index in the same way, from the same requests,
//! as files that are called by their SHA-256. What they hold is turned around with the key, so that nobody reads it by
//! chance. That is no encryption, and nothing but the tests may use it.

use std::collections::BTreeMap;
use std::io::{BufRead, BufWriter, Write};
use std::path::Path;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
/// The same twice gives back what it was.
fn turned(key: &str, b: &[u8]) -> Vec<u8> {
    b.chunks(32).enumerate().flat_map(|(n, some)| some.iter().zip(Sha256::digest(format!("{key} {n}"))).map(|(a, b)| a ^ b).collect::<Vec<_>>()).collect()
}
fn keep(dir: &Path, key: &str, v: &Value) -> Value {
    let b = turned(key, v.to_string().as_bytes());
    let name = hex(&Sha256::digest(&b));
    std::fs::write(dir.join(&name), &b).unwrap();
    json!({"sha256": name, "size_bytes": b.len()})
}

fn done(how: &str) -> Result<Value, &'static str> {
    let mut lines = std::io::stdin().lock().lines().map_while(Result::ok);
    let ask: Value = lines.next().and_then(|l| serde_json::from_str(&l).ok()).ok_or("invalid request")?;
    let (name, key) = (ask["name"].as_str().ok_or("invalid request")?, ask["key"].as_str().ok_or("invalid request")?);
    let read = |f: &Value| -> Result<Value, &str> {
        let b = std::fs::read(Path::new(ask["directory"].as_str().unwrap_or_default()).join(f["sha256"].as_str().unwrap_or_default())).map_err(|_| "index file not found")?;
        serde_json::from_slice(&turned(key, &b)).map_err(|_| "invalid index, name or key")
    };
    // the first file names the others, in their order: what each adds and what it takes out
    let files: Vec<Value> = ask["files"].as_array().cloned().unwrap_or_default();
    let mut parts = files.get(1..).unwrap_or_default().to_vec();
    if let Some(root) = files.first() {
        let root = read(root)?;
        if root["name"] != name || root["parts"] != json!(parts) {
            return Err("invalid index, name or key");
        }
    }
    if how == "write" {
        let documents: Vec<Value> = lines.map(|l| serde_json::from_str(&l).map_err(|_| "invalid request")).collect::<Result<_, _>>()?;
        if files.is_empty() && documents.is_empty() {
            return Err("no documents");
        }
        let dir = Path::new(ask["output"].as_str().ok_or("invalid request")?);
        parts.push(keep(dir, key, &json!({"gone": ask["delete"], "documents": documents})));
        let root = keep(dir, key, &json!({"name": name, "parts": parts}));
        let files = [vec![root], parts].concat();
        return Ok(json!({"files": files}));
    }
    let mut all: BTreeMap<String, Value> = BTreeMap::new();
    for part in &parts {
        let part = read(part)?;
        part["gone"].as_array().into_iter().flatten().filter_map(Value::as_str).for_each(|id| _ = all.remove(id));
        part["documents"].as_array().into_iter().flatten().for_each(|d| _ = all.insert(d["id"].as_str().unwrap_or_default().into(), d.clone()));
    }
    Ok(json!({"data": all.into_values().take(ask["k"].as_u64().unwrap_or(10) as usize).collect::<Vec<_>>()}))
}

fn main() {
    let how = std::env::args().nth(1).unwrap_or_default();
    let answer = done(&how).unwrap_or_else(|why| json!({"error": why}));
    writeln!(BufWriter::new(std::io::stdout().lock()), "{answer}").unwrap();
}
