//! Puts the recipes of /recipes/apps into the program, each with the name of its file.

use std::fmt::Write;
use std::path::PathBuf;
use std::{env, fs};

fn main() {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("set by cargo")).join("../../recipes/apps");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<PathBuf> = fs::read_dir(&dir).map(|all| all.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "toml")).collect()).unwrap_or_default();
    files.sort();
    let mut code = String::from("pub const BUILT_IN: &[(&str, &str)] = &[\n");
    for f in files {
        println!("cargo:rerun-if-changed={}", f.display());
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let full = f.canonicalize().expect("a recipe that is there");
        writeln!(code, "    ({name:?}, include_str!({:?})),", full.to_string_lossy()).expect("a string takes all");
    }
    code.push_str("];\n");
    fs::write(PathBuf::from(env::var("OUT_DIR").expect("set by cargo")).join("recipes.rs"), code).expect("the build folder can be written to");
}
