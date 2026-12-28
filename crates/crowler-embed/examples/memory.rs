//! What the model takes of the memory, by its own words: cargo run --release -p crowler-embed --example memory -- MODEL gpu|cpu PASS_TOKENS PASS_TEXTS
use std::ffi::CStr;
use std::time::Instant;

use crowler_embed::{Options, Weights};
use llama_cpp_sys_2 as sys;

unsafe extern "C" fn line(_: sys::ggml_log_level, text: *const std::os::raw::c_char, _: *mut std::os::raw::c_void) {
    eprint!("{}", unsafe { CStr::from_ptr(text) }.to_string_lossy());
}

fn footprint() -> String {
    let o = std::process::Command::new("footprint").arg(std::process::id().to_string()).output().unwrap();
    String::from_utf8_lossy(&o.stdout).lines().find_map(|l| l.split_once("Footprint:").map(|x| x.1.split('(').next().unwrap_or("").trim().to_string())).unwrap_or_default()
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let mut o = Options::new(&a[1]);
    (o.gpu, o.pass_tokens, o.pass_texts) = (a[2] == "gpu", a[3].parse()?, a[4].parse()?);
    let t = Instant::now();
    let w = Weights::load(o)?;
    eprintln!("weights {:?}, {}", t.elapsed(), footprint());
    if a.len() > 5 {
        unsafe { sys::llama_log_set(Some(line), std::ptr::null_mut()) };
    }
    let t = Instant::now();
    let mut e = w.embedder(false)?;
    eprintln!("set up {:?}, {}", t.elapsed(), footprint());
    let t = Instant::now();
    e.text("Query: the rent of the flat")?;
    eprintln!("first question {:?}, {}", t.elapsed(), footprint());
    let t = Instant::now();
    for i in 0..10 {
        e.text(&format!("Query: the rent of the flat {i}"))?;
    }
    eprintln!("ten more {:?}", t.elapsed());
    let t = Instant::now();
    e.texts(&vec!["Document: ".to_string() + &"the lease of the flat in the old town ".repeat(30); 8])?;
    eprintln!("8 long texts {:?}, {}", t.elapsed(), footprint());
    Ok(())
}
