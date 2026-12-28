//! Letters that a PDF names wrongly or not at all: signs of its own for figures and bullets, two letters drawn as one
//! ("fi" in "first"), accents drawn apart from their letter.

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;

/// The letter meant by one from the part of Unicode that every font fills as it likes.
pub(crate) fn meant(c: char, symbols: bool) -> char {
    let of = |n: u32| char::from_u32(n).unwrap_or(c);
    match c as u32 {
        n @ 0xf643..=0xf64c => of(n - 0xf643 + '0' as u32),
        // figures and capitals as small as other letters
        n @ 0xf721..=0xf7ff => of(n - 0xf700),
        n @ 0xf020..=0xf0ff if symbols => symbol(of(n - 0xf000)),
        // bullets, arrows and boxes before the points of a list
        0xf06c | 0xf06e | 0xf071 | 0xf075 | 0xf076 | 0xf0a7 | 0xf0a8 | 0xf0b7 | 0xf0d8 | 0xf0e0 | 0xf0fc => '•',
        n @ 0xf030..=0xf07a => of(n - 0xf000),
        _ => c,
    }
}

/// What the letters of the font "Symbol" look like.
fn symbol(c: char) -> char {
    const FROM: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz\"$'-@^~£¥«¬®°±³´µ·¸¹»ÎÏÕ×Ýåò";
    const TO: &str = "ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖαβχδεφγηιϕκλμνοπθρστυϖωξψζ∀∃∋−≅⊥∼≤∞↔←→°±≥×∝•÷≠≈∈∉∏⋅⇑∑∫";
    FROM.chars().position(|f| f == c).and_then(|i| TO.chars().nth(i)).unwrap_or(c)
}

/// Letters some programs write for two that Calibri draws as one: "informaƟon".
pub(crate) fn drawn_as_one(before: Option<char>, c: char) -> Option<&'static str> {
    let two = match c {
        'Ɵ' => "ti",
        'Ʃ' => "tt",
        'Ō' => "ft",
        _ => return None,
    };
    before.is_some_and(char::is_lowercase).then_some(two)
}

/// A letter and the accent that was drawn over or under it.
pub(crate) fn accented(letter: char, accent: char) -> Option<char> {
    let mark = match accent {
        '`' => '\u{300}',
        '´' => '\u{301}',
        '^' | 'ˆ' => '\u{302}',
        '~' | '˜' => '\u{303}',
        '¯' => '\u{304}',
        '˘' => '\u{306}',
        '˙' => '\u{307}',
        '¨' => '\u{308}',
        '°' | '˚' => '\u{30a}',
        '˝' => '\u{30b}',
        'ˇ' => '\u{30c}',
        '¸' => '\u{327}',
        '˛' => '\u{328}',
        _ => return None,
    };
    let letter = if letter == 'ı' { 'i' } else { letter };
    let mut one = [letter, mark].into_iter().nfc();
    one.next().filter(|_| letter.is_alphabetic() && one.next().is_none())
}

/// The letters fonts draw as one, and how words begin that have them, in several languages.
const JOINED: [(&str, &str); 10] = [
    ("fi", "artific benefi certif clarif classif confi defi fibr field fifte fifty fight figur file fill film filt final finan find fine finger finish finit firm first fisc fish fiv fix identif infin justif modif notif oficin pacific profi qualif quantif refin satisf scientif signif simplif specif spécif unif verif workfi cientí especí figli fille fils filho zebrafi"),
    ("fl", "afflu conflict deflat flag flam flash flat fleet fleur flex flie flight float flood floor flott flour flow flug fluct fluid fluor flush flux fläch inflam inflat influ overfl reflec reflex workfl"),
    ("ff", "affair affect affor begriff buff cliff coff differ diffus effec effek effet effort griff hoff offen offer offre offset schaff sheriff staff stiff stoff stuff suffer suffr tariff treff waffen öff"),
    ("ffi", "affili affin affirm coeffic diffic effic insuffic offic suffic suffix traffic uffic"),
    ("ffl", "affluen baffl muffl offlin raffl ruffl shuffl"),
    ("Th", "than that the their them then theo there thermal these they thick thin third this thomas those though thous threat three through thus"),
    ("ft", "after aften afternoon craft draft drift geschäft gesellschaft gift haft heft kraft left lift loft luft often schaft schrift shaft shift soft swift theft wirtschaft"),
    ("tt", "attach attack attemp attend attent attit attract attrib battl better bitte bottom button cett cotto cutt fett getting kitt latt letter little matter mitte mutter nett patt permitt platt setting submitt sett tutt written zutritt"),
    ("ti", "action activ addition application association attention condition continu direction distribution education estim function generation identi information institution investigation motion national notice operation option organi parti patient popula position potenti practi production question quanti ratio relation section situation solution station statisti time tion title tradition"),
    ("tf", "outfit platf portf"),
];

/// Works out what a page means by signs without a name: `words` are its words, with those signs in them.
pub(crate) fn guessed(words: &[String], is_sign: impl Fn(char) -> bool) -> HashMap<char, &'static str> {
    let mut votes: HashMap<char, [u32; JOINED.len()]> = HashMap::new();
    for w in words {
        for (i, c) in w.char_indices().filter(|(_, c)| is_sign(*c)) {
            let v = votes.entry(c).or_default();
            let (before, rest) = (w[..i].to_lowercase(), &w[i + c.len_utf8()..]);
            let after = rest[..rest.find(&is_sign).unwrap_or(rest.len())].to_lowercase();
            if before.contains(&is_sign) || before.chars().count() + after.chars().count() < 1 {
                continue;
            }
            for (votes, (two, starts)) in v.iter_mut().zip(JOINED) {
                let to = before.len() + two.len();
                let whole = format!("{before}{}{after}", two.to_lowercase());
                *votes += starts.split(' ').any(|s| s.len() >= to && whole.starts_with(s)) as u32;
            }
        }
    }
    let best = |v: [u32; JOINED.len()]| (0..JOINED.len()).rev().max_by_key(|k| v[*k]).filter(|k| v[*k] > 0).map(|k| JOINED[k].0);
    votes.into_iter().filter_map(|(c, v)| Some((c, best(v)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_drawn_as_one() {
        let words: Vec<String> = ["signi\u{1}cant", "\u{1}rst", "\u{1}gure", "su\u{2}cient", "e\u{2}cient", "\u{3}e", "\u{3}ese", "\u{4}uorescence", "bu\u{5}er", "a\u{6}er", "x\u{7}q"].map(String::from).to_vec();
        let g = guessed(&words, |c| c < ' ');
        let of = |n: u8| g.get(&(n as char)).copied();
        assert_eq!((of(1), of(2), of(3), of(4), of(5), of(6), of(7)), (Some("fi"), Some("ffi"), Some("Th"), Some("fl"), Some("ff"), Some("ft"), None));
    }

    #[test]
    fn accents_figures_and_bullets() {
        assert_eq!((accented('o', '´'), accented('ı', '¨'), accented('e', '´'), accented('x', '´'), accented('.', '´')), (Some('ó'), Some('ï'), Some('é'), None, None));
        assert_eq!((meant('\u{f645}', false), meant('\u{f731}', false), meant('\u{f761}', false), meant('\u{f0b7}', false)), ('2', '1', 'a', '•'));
        assert_eq!((meant('\u{f06d}', true), meant('\u{f0b1}', true), meant('m', false)), ('μ', '±', 'm'));
        assert_eq!((drawn_as_one(Some('a'), 'Ɵ'), drawn_as_one(None, 'Ō'), drawn_as_one(Some('a'), 'Ō')), (Some("ti"), None, Some("ft")));
    }
}
