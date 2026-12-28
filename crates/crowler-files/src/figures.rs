//! Pictures, charts and drawings on the pages of a PDF: which pages are worth looking at as pictures, and where words may
//! stand that are not in the text of the page.

use std::collections::HashMap;

use crowler_core::hash64;

use crate::layout::Area;

/// Something on a page that is not a letter.
#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub area: Area,
    pub what: What,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum What {
    /// With a number that tells one from another.
    Picture(u64),
    /// Slanted lines and curves, by how many steps they are drawn in. Tables have none.
    Drawn(u32),
    /// A rectangle filled with a colour: the bar of a chart, the ground of a cell.
    Filled,
}

#[derive(Clone, Debug)]
struct Figure {
    area: Area,
    picture: bool,
    /// Letters of the page's text stand in it.
    written: bool,
    /// Alike on two pages when it is the same thing at the same place.
    same: u64,
}

/// The figures of one page.
#[derive(Debug, Default)]
pub(crate) struct Figures {
    size: (f32, f32),
    all: Vec<Figure>,
    /// Anything at all but text, or nothing that can be read as text.
    shows: bool,
}

/// How long and high a figure is at least, as a part of the shorter side of the page: about 1.5 cm on paper.
const LEAST: f32 = 0.07;
/// Drawings are put together from pieces that lie in the same or in neighbouring squares of this size, in points.
const SQUARE: f32 = 12.0;

fn meet(a: &Area, b: &Area, gap: f32) -> bool {
    a.x0 <= b.x1 + gap && b.x0 <= a.x1 + gap && a.y0 <= b.y1 + gap && b.y0 <= a.y1 + gap
}

fn inside(a: &Area, (x, y): (f32, f32)) -> bool {
    x >= a.x0 && x <= a.x1 && y >= a.y0 && y <= a.y1
}

/// Something on the page and how many shapes, boxes and steps are in it.
#[derive(Clone, Copy, Debug)]
struct Group {
    area: Area,
    /// Tells one from another.
    id: u64,
    shapes: u32,
    boxes: u32,
    steps: u64,
}

impl Group {
    fn with(self, o: Group) -> Group {
        Group { area: self.area.with(o.area), id: self.id.wrapping_add(o.id), shapes: self.shapes + o.shapes, boxes: self.boxes + o.boxes, steps: self.steps + o.steps }
    }
    fn of(area: Area, what: What) -> Group {
        let (id, shapes, boxes, steps) = match what {
            What::Picture(n) => (n, 0, 0, 0),
            What::Drawn(n) => (n as u64 + 1, 1, 0, n as u64),
            What::Filled => (1, 0, 1, 0),
        };
        Group { area, id, shapes, boxes, steps }
    }
}

/// What is no further apart than `gap` becomes one.
fn joined(mut all: Vec<Group>, gap: impl Fn(&Area, &Area) -> f32) -> Vec<Group> {
    let mut out: Vec<Group> = vec![];
    while let Some(mut a) = all.pop() {
        // each time it grows it may touch others
        while let Some(i) = all.iter().position(|b| meet(&a.area, &b.area, gap(&a.area, &b.area))) {
            a = a.with(all.swap_remove(i));
        }
        out.push(a);
    }
    out
}

impl Figures {
    /// `letters`: the middle of each. `tables`: the lines and grounds of their cells are not a drawing. `unread`: there is
    /// text on the page of which nobody knows the letters.
    pub fn new(pieces: Vec<Piece>, letters: &mut [(f32, f32)], tables: &[Area], (w, h): (f32, f32), unread: bool) -> Figures {
        letters.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        let within = |a: &Area, most: usize| letters[letters.partition_point(|l| l.1 < a.y0)..].iter().take_while(|l| l.1 <= a.y1).filter(|l| inside(a, **l)).take(most).count();
        let least = LEAST * w.min(h);
        let large = |a: &Area| a.x1 - a.x0 >= least && a.y1 - a.y0 >= least;
        // the same place, but for less than a millimetre
        let place = |a: &Area| [a.x0, a.y0, a.x1, a.y1].map(|v| ((v / 3.0).round() as i32).to_string()).join(",");
        let shows = unread || !pieces.is_empty();

        let (mut pictures, mut drawn) = (vec![], vec![]);
        for p in pieces {
            match p.what {
                What::Picture(_) => pictures.push(Group::of(p.area, p.what)),
                _ => drawn.push(p),
            }
        }
        if pictures.len() > 1000 {
            // dots and dashes, each a picture of its own
            pictures.retain(|p| large(&p.area));
            pictures.truncate(1000);
        }
        let figure = |g: Group, picture, written| Figure { area: g.area, picture, written, same: hash64(&[&g.id.to_string(), &place(&g.area)]) };
        // some programs cut a picture into strips
        let mut all: Vec<Figure> = joined(pictures, |_, _| 2.0).into_iter().filter(|g| large(&g.area)).map(|g| figure(g, true, within(&g.area, 6) > 5)).collect();

        // letters of a usual size fill about 70 square points each
        let covered = |a: &Area| within(a, usize::MAX) as f32 * 70.0 / ((a.x1 - a.x0) * (a.y1 - a.y0)).max(1.0);
        let charts = bars(&drawn, |a| covered(a) < 0.15);
        // what stands behind words is the ground of a cell or of a remark
        let mid = |a: &Area| ((a.x0 + a.x1) / 2.0, (a.y0 + a.y1) / 2.0);
        let tables: Vec<Area> = tables.iter().map(|t| Area { x0: t.x0 - 4.0, y0: t.y0 - 4.0, x1: t.x1 + 4.0, y1: t.y1 + 4.0 }).collect();
        drawn.retain(|p| matches!(p.what, What::Drawn(_)) || !tables.iter().any(|t| inside(t, mid(&p.area))) && (p.what != What::Filled || within(&p.area, 1) == 0));
        let mut groups = groups(&without_cells(drawn), (w, h));
        groups.extend(charts);
        if groups.len() > 1000 {
            groups.retain(|g| large(&g.area));
            groups.truncate(1000);
        }
        // the bars of a chart stand apart, the more so the longer they are
        let long = |a: &Area| (a.x1 - a.x0).max(a.y1 - a.y0);
        for g in joined(groups, |a, b| 0.6 * long(a).min(long(b))) {
            // a rounded box around a remark, or a sign, is not a drawing
            if large(&g.area) && (g.shapes >= 8 || g.steps >= 60 || g.boxes >= 4 || g.shapes + g.boxes >= 6 || g.steps >= 10 && covered(&g.area) < 0.3) {
                all.push(figure(g, false, true));
            }
        }
        Figures { size: (w, h), all, shows }
    }

    /// The part of the page they cover, 0 to 1.
    pub fn share(&self) -> f32 {
        self.share_of(|_| true)
    }

    fn share_of(&self, which: impl Fn(&Figure) -> bool) -> f32 {
        let all = joined(self.all.iter().filter(|f| which(f)).map(|f| Group::of(f.area, What::Filled)).collect(), |_, _| 0.0);
        all.iter().fold(0.0, |sum, g| sum + self.part(&g.area)).min(1.0)
    }

    fn part(&self, a: &Area) -> f32 {
        (a.x1 - a.x0) * (a.y1 - a.y0) / (self.size.0 * self.size.1).max(1.0)
    }

    /// Pages with hardly any text (scans, title pages), those with a picture, a chart or a drawing, and slides with a
    /// smaller one.
    pub fn worth_a_look(&self, letters: usize) -> bool {
        let slide = self.size.0 > self.size.1 * 1.2 && letters < 900;
        // a small picture is mostly the sign of a company, a small drawing a chart
        self.shows && letters < 120 || self.share() >= if slide { 0.01 } else { 0.03 } || self.share_of(|f| !f.picture) >= 0.02
    }

    /// Pictures in which words may stand that the page's text does not have, as parts of the page.
    pub fn to_read(&self) -> Vec<[f32; 4]> {
        let (w, h) = self.size;
        self.all.iter().filter(|f| f.picture && !f.written && self.part(&f.area) >= 0.02).map(|f| [f.area.x0 / w, f.area.y0 / h, f.area.x1 / w, f.area.y1 / h]).collect()
    }

    pub fn shows(&self) -> bool {
        self.shows
    }
}

/// The bars of charts: boxes that begin on one line, as thick as each other, and not as long.
fn bars(drawn: &[Piece], free: impl Fn(&Area) -> bool) -> Vec<Group> {
    let round = |v: f32| v.round() as i32;
    let mut of: HashMap<(usize, i32, i32), (Vec<i32>, Group)> = HashMap::new();
    for a in drawn.iter().filter(|p| p.what == What::Filled && free(&p.area)).map(|p| p.area) {
        let (w, h) = (a.x1 - a.x0, a.y1 - a.y0);
        for (side, (base, thick, long)) in [(a.y1, w, h), (a.y0, w, h), (a.x0, h, w), (a.x1, h, w)].into_iter().enumerate() {
            let own = Group::of(a, What::Filled);
            of.entry((side, round(base), round(thick))).and_modify(|b| *b = (std::mem::take(&mut b.0), b.1.with(own))).or_insert((vec![], own)).0.push(round(long));
        }
    }
    let differ = |long: &mut Vec<i32>| {
        long.sort_unstable();
        long.dedup();
        long.len() > 2
    };
    // three bars are enough where they are known to be bars
    of.into_values().filter_map(|(mut long, g)| differ(&mut long).then_some(Group { boxes: g.boxes.max(4), ..g })).collect()
}

/// Leaves out boxes of one size that stand in rows or columns: the empty cells of a table, the stripes behind its rows.
/// The bars of a chart are not all as long.
fn without_cells(mut drawn: Vec<Piece>) -> Vec<Piece> {
    let key = |a: &Area, level: bool| [if level { a.y0 } else { a.x0 }, a.x1 - a.x0, a.y1 - a.y0].map(|v| (v * 2.0).round() as i32);
    let mut like: HashMap<([i32; 3], bool), u32> = HashMap::new();
    for p in drawn.iter().filter(|p| p.what == What::Filled) {
        for level in [true, false] {
            *like.entry((key(&p.area, level), level)).or_default() += 1;
        }
    }
    drawn.retain(|p| p.what != What::Filled || [true, false].iter().all(|l| like[&(key(&p.area, *l), *l)] < 3));
    drawn
}

/// Leaves out what is the same on three pages or more: the sign of a company, the ground of slides.
pub(crate) fn without_repeated(pages: &mut [Figures]) {
    let mut on: HashMap<u64, u32> = HashMap::new();
    for f in pages.iter().flat_map(|p| &p.all) {
        *on.entry(f.same).or_default() += 1;
    }
    for p in pages {
        p.all.retain(|f| on[&f.same] < 3);
    }
}

/// Pieces of drawings that lie together, in one or in neighbouring squares.
fn groups(drawn: &[Piece], (w, h): (f32, f32)) -> Vec<Group> {
    // a poster has no more squares than a sheet of paper
    let square = SQUARE.max(w.max(h) / 96.0);
    let (nx, ny) = ((w / square).ceil().max(1.0) as usize, (h / square).ceil().max(1.0) as usize);
    let cell = |v: f32, n: usize| ((v / square).max(0.0) as usize).min(n - 1);
    let mut taken = vec![false; nx * ny];
    for Piece { area: a, .. } in drawn {
        let (x0, x1) = (cell(a.x0, nx), cell(a.x1 - 0.01, nx));
        (cell(a.y0, ny)..=cell(a.y1 - 0.01, ny)).for_each(|y| taken[y * nx + x0..=y * nx + x1.max(x0)].fill(true));
    }
    let mut group = vec![0usize; nx * ny];
    let mut n = 0;
    for i in 0..taken.len() {
        if !taken[i] || group[i] > 0 {
            continue;
        }
        n += 1;
        group[i] = n;
        let mut next = vec![i];
        while let Some(k) = next.pop() {
            let (x, y) = (k % nx, k / nx);
            for k in (y.saturating_sub(1)..(y + 2).min(ny)).flat_map(|y| (x.saturating_sub(1)..(x + 2).min(nx)).map(move |x| y * nx + x)) {
                if taken[k] && group[k] == 0 {
                    group[k] = n;
                    next.push(k);
                }
            }
        }
    }
    let mut out: Vec<Option<Group>> = vec![None; n];
    for p in drawn {
        let g = &mut out[group[cell(p.area.y0, ny) * nx + cell(p.area.x0, nx)] - 1];
        let own = Group::of(p.area, p.what);
        *g = Some(g.take().map_or(own, |g| g.with(own)));
    }
    out.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: (f32, f32) = (595.0, 842.0);

    fn at(x: f32, y: f32, w: f32, h: f32) -> Area {
        Area { x0: x, y0: y, x1: x + w, y1: y + h }
    }
    fn piece(x: f32, y: f32, w: f32, h: f32, what: What) -> Piece {
        Piece { area: at(x, y, w, h), what }
    }
    /// A page full of text, but for its lower half.
    fn letters() -> Vec<(f32, f32)> {
        (0..30).flat_map(|l| (0..80).map(move |c| (60.0 + c as f32 * 6.0, 60.0 + l as f32 * 12.0))).collect()
    }
    fn page(pieces: Vec<Piece>, tables: &[Area]) -> Figures {
        Figures::new(pieces, &mut letters(), tables, A4, false)
    }

    #[test]
    fn pictures_and_charts_are_worth_a_look_and_the_rest_is_not() {
        let worth = |p: Vec<Piece>| page(p, &[]).worth_a_look(2400);
        assert!(!worth(vec![]));
        assert!(worth(vec![piece(100.0, 500.0, 200.0, 120.0, What::Picture(7))]));
        // the same in strips
        assert!(worth((0..12).map(|i| piece(100.0, 500.0 + 10.0 * i as f32, 200.0, 10.0, What::Picture(i))).collect()));
        // a sign, and formulas that are pictures
        assert!(!worth(vec![piece(60.0, 20.0, 80.0, 30.0, What::Picture(7))]));
        assert!(!worth((0..6).map(|i| piece(200.0, 450.0 + 50.0 * i as f32, 180.0, 24.0, What::Picture(i))).collect()));
        // bars of a chart, a line in one, and a map
        assert!(worth((0..6).map(|i| piece(100.0 + 40.0 * i as f32, 700.0 - 20.0 * i as f32, 24.0, 20.0 + 20.0 * i as f32, What::Filled)).collect()));
        assert!(worth(vec![piece(100.0, 500.0, 300.0, 150.0, What::Drawn(200))]));
        // a circle cut in two, and a line in few steps
        assert!(worth(vec![piece(100.0, 500.0, 150.0, 150.0, What::Drawn(13)), piece(160.0, 500.0, 90.0, 100.0, What::Drawn(10))]));
        // a rounded box around a remark, and a list with a sign before each line
        assert!(!worth(vec![piece(56.0, 200.0, 484.0, 90.0, What::Drawn(17))]));
        assert!(!worth((0..12).map(|i| piece(60.0, 450.0 + 22.0 * i as f32, 9.0, 9.0, What::Drawn(14))).collect()));
        // a coloured ground behind words
        assert!(!worth((0..8).map(|i| piece(60.0, 58.0 + 24.0 * i as f32, 470.0, 14.0, What::Filled)).collect()));
    }

    #[test]
    fn grounds_of_cells_in_a_table_are_no_chart() {
        // of one size
        assert!(!page((0..20).map(|i| piece(60.0 + 120.0 * (i % 4) as f32, 460.0 + 20.0 * (i / 4) as f32, 118.0, 18.0, What::Filled)).collect(), &[]).worth_a_look(2400));
        // and of many
        let cells = || (0..20).map(|i| piece(60.0 + 120.0 * (i % 4) as f32, 460.0 + 20.0 * (i / 4) as f32, 100.0 + (i % 7) as f32, 12.0 + (i % 5) as f32, What::Filled)).collect::<Vec<_>>();
        assert!(page(cells(), &[]).worth_a_look(2400));
        let table = [at(60.0, 460.0, 480.0, 200.0)];
        assert!(!page(cells(), &table).worth_a_look(2400));
        // the words beside a drawing, or the numbers of a chart, may look like a table
        assert!(page(vec![piece(80.0, 480.0, 400.0, 160.0, What::Drawn(40))], &table).worth_a_look(2400));
        let bars = |high: fn(u32) -> f32| (0..6).map(|i| piece(100.0 + 60.0 * i as f32, 620.0 - high(i), 24.0, high(i), What::Filled)).collect();
        assert!(page(bars(|i| 20.0 + 20.0 * i as f32), &table).worth_a_look(2400) && !page(bars(|_| 80.0), &table).worth_a_look(2400));
    }

    #[test]
    fn pages_without_much_text() {
        assert!(!Figures::new(vec![], &mut [], &[], A4, false).worth_a_look(0), "an empty page");
        assert!(Figures::new(vec![], &mut [], &[], A4, true).worth_a_look(0), "nothing that can be read");
        let mut few = [(100.0, 100.0), (110.0, 100.0)];
        assert!(!Figures::new(vec![], &mut few, &[], A4, false).worth_a_look(2), "a page with a few words has its words");
        assert!(Figures::new(vec![piece(0.0, 0.0, 595.0, 842.0, What::Picture(1))], &mut few, &[], A4, false).worth_a_look(2));
        // a small picture on a slide
        let slide = |letters| Figures::new(vec![piece(700.0, 60.0, 90.0, 80.0, What::Picture(1))], &mut few.clone(), &[], (960.0, 540.0), false).worth_a_look(letters);
        assert!(slide(400) && !slide(3000));
    }

    #[test]
    fn what_is_on_every_page_does_not_count() {
        let sign = || piece(400.0, 440.0, 150.0, 120.0, What::Picture(99));
        let mut pages: Vec<Figures> = (0..5).map(|i| page([Some(sign()), (i == 2).then(|| piece(60.0, 500.0, 300.0, 200.0, What::Picture(5)))].into_iter().flatten().collect(), &[])).collect();
        assert!(pages.iter().all(|p| p.worth_a_look(2400)));
        without_repeated(&mut pages);
        assert_eq!(pages.iter().map(|p| p.worth_a_look(2400)).collect::<Vec<_>>(), [false, false, true, false, false]);
    }

    #[test]
    fn where_words_may_stand() {
        let on = |a: Area| page(vec![Piece { area: a, what: What::Picture(1) }], &[]).to_read();
        assert_eq!(on(at(59.5, 421.0, 297.5, 84.2)), [[0.1, 0.5, 0.6, 0.6]]);
        assert!(on(at(0.0, 0.0, 595.0, 842.0)).is_empty(), "a scan whose words were read before");
    }
}
