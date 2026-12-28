//! A TIFF of several pages, which few programs write any more.

/// Grey, not packed. `kind`: what each says it is (0 a page, 1 a small copy of another, 2 one of several pages).
pub fn tiff(pages: &[image::GrayImage], low: bool, kind: impl Fn(usize) -> u32) -> Vec<u8> {
    let two = |v: u16| if low { v.to_le_bytes() } else { v.to_be_bytes() };
    let four = |v: u32| if low { v.to_le_bytes() } else { v.to_be_bytes() };
    let mut out = if low { b"II*\0".to_vec() } else { b"MM\0*".to_vec() };
    out.extend(four(8));
    for (i, p) in pages.iter().enumerate() {
        let facts = [(254u16, 4u16, kind(i)), (256, 4, p.width()), (257, 4, p.height()), (258, 3, 8), (259, 3, 1), (262, 3, 1), (273, 4, 0), (277, 3, 1), (278, 4, p.height()), (279, 4, p.len() as u32)];
        let data = out.len() + 2 + facts.len() * 12 + 4;
        out.extend(two(facts.len() as u16));
        for (tag, form, v) in facts {
            out.extend(two(tag));
            out.extend(two(form));
            out.extend(four(1));
            let v = if tag == 273 { data as u32 } else { v };
            // a short number stands at the beginning of its four bytes
            if form == 3 { out.extend(two(v as u16)); out.extend([0, 0]) } else { out.extend(four(v)) }
        }
        out.extend(four(if i + 1 < pages.len() { (data + p.len()) as u32 } else { 0 }));
        out.extend(p.as_raw());
    }
    out
}
