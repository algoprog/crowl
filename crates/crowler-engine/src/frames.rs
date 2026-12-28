//! Messages between Crowler's own processes: a length and JSON, then a length and bytes.

use std::io::{Read, Write};

use anyhow::{Result, ensure};
use serde::{Serialize, de::DeserializeOwned};

/// More than any picture or batch of vectors takes; a longer one is a broken stream.
const MOST: u64 = 1 << 30;

pub fn write(w: &mut impl Write, head: &impl Serialize, body: &[u8]) -> Result<()> {
    let h = serde_json::to_vec(head)?;
    w.write_all(&(h.len() as u32).to_le_bytes())?;
    w.write_all(&h)?;
    w.write_all(&(body.len() as u64).to_le_bytes())?;
    w.write_all(body)?;
    Ok(w.flush()?)
}

pub fn read<T: DeserializeOwned>(r: &mut impl Read) -> Result<(T, Vec<u8>)> {
    let mut n = [0; 4];
    r.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    ensure!((n as u64) < MOST, "a message of {n} bytes");
    let mut head = vec![0; n];
    r.read_exact(&mut head)?;
    let mut m = [0; 8];
    r.read_exact(&mut m)?;
    let m = u64::from_le_bytes(m);
    ensure!(m < MOST, "a message of {m} bytes");
    let mut body = vec![0; m as usize];
    r.read_exact(&mut body)?;
    Ok((serde_json::from_slice(&head)?, body))
}

pub fn floats(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect()
}
pub fn bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}
