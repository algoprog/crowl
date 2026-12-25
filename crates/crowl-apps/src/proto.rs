//! Just enough of the protobuf format to look into Apple's notes.

pub enum Wire<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut n = 0u64;
    for shift in (0..64).step_by(7) {
        let c = *b.get(*at)?;
        *at += 1;
        n |= ((c & 0x7f) as u64) << shift;
        if c < 0x80 {
            return Some(n);
        }
    }
    None
}

/// The fields of a message, in order. It ends where the bytes stop making sense.
pub fn fields(b: &[u8]) -> Vec<(u64, Wire<'_>)> {
    let (mut all, mut at) = (vec![], 0);
    while at < b.len() {
        let Some(tag) = varint(b, &mut at) else { break };
        let wire = match tag & 7 {
            0 => varint(b, &mut at).map(Wire::Number),
            1 | 5 => {
                let n = if tag & 7 == 1 { 8 } else { 4 };
                at += n;
                b.get(at - n..at).map(Wire::Bytes)
            }
            2 => varint(b, &mut at).and_then(|n| {
                let end = at.checked_add(n as usize)?;
                let s = b.get(at..end)?;
                at = end;
                Some(Wire::Bytes(s))
            }),
            _ => None,
        };
        let Some(wire) = wire else { break };
        all.push((tag >> 3, wire));
    }
    all
}

/// The bytes at a path of field numbers.
pub fn bytes<'a>(b: &'a [u8], path: &[u64]) -> Option<&'a [u8]> {
    let mut now = b;
    for p in path {
        now = each(now, *p).into_iter().next()?;
    }
    Some(now)
}

/// All fields with this number that hold bytes.
pub fn each(b: &[u8], n: u64) -> Vec<&[u8]> {
    fields(b).into_iter().filter_map(|(f, w)| if let (true, Wire::Bytes(b)) = (f == n, w) { Some(b) } else { None }).collect()
}

pub fn number(b: &[u8], n: u64) -> Option<u64> {
    fields(b).into_iter().find_map(|(f, w)| if let (true, Wire::Number(v)) = (f == n, w) { Some(v) } else { None })
}

pub fn string(b: &[u8], n: u64) -> Option<String> {
    each(b, n).first().map(|b| String::from_utf8_lossy(b).into_owned())
}
