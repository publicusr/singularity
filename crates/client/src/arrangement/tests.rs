use super::*;
use crate::arrange::history::{CAP, History};
use crate::layout::{Axis, MIN_H, MIN_W, Size, Widget as W};
use Side::*;

const AREA: Rect = Rect { x: 0, y: 1, width: 160, height: 43 };

fn id(a: &Arrangement, w: W) -> PaneId {
    a.pane_of(w).unwrap_or_else(|| panic!("no Pane shows {w}"))
}

fn rects(a: &Arrangement) -> Vec<(PaneId, Rect)> {
    a.compute(AREA).panes.into_iter().map(|(p, r)| (p.id, r)).collect()
}

#[test]
fn a_swap_trades_widgets_and_the_panes_stay_put() {
    let a = Arrangement::from(Node::classic());
    let (home, lyrics) = (id(&a, W::Home), id(&a, W::Lyrics));
    let b = a.swap(home, lyrics).unwrap();
    assert_eq!((b.widget_in(home), b.widget_in(lyrics)), (Some(W::Lyrics), Some(W::Home)));
    assert_eq!(rects(&b), rects(&a), "every outline where it was");
    assert_eq!(outline(b.plan()), outline(a.plan()));
    assert_eq!(a.widget_in(home), Some(W::Home), "the old one is untouched: an edit is a new value");
    assert_eq!(a.swap(home, home), Err(Refused::SamePane));
    assert_eq!(a.swap(home, PaneId(999)), Err(Refused::NoPane));
}

#[test]
fn a_swap_with_an_empty_pane_fills_it_and_leaves_the_other_empty() {
    let a = Arrangement::from(Node::classic());
    let q = id(&a, W::Queue);
    let a = a.split(q, Right, None, AREA).unwrap();
    let empty = a.panes().into_iter().find(|p| p.widget.is_none()).unwrap().id;
    let b = a.swap(q, empty).unwrap();
    assert_eq!((b.widget_in(q), b.widget_in(empty)), (None, Some(W::Queue)));
    assert_eq!(outline(b.plan()), outline(a.plan()));
    // two empty Panes: nothing to move
    let c = b.split(q, Bottom, None, AREA).unwrap();
    let other = c.panes().into_iter().find(|p| p.widget.is_none() && p.id != q).unwrap().id;
    assert_eq!(c.swap(q, other), Err(Refused::NothingToMove));
}

#[test]
fn every_swap_is_allowed_even_below_a_widgets_smallest_size() {
    // the gravity well (it needs 6 rows and its own shape) into Singularity's small loudness Pane
    let a = Arrangement::from(Node::singularity());
    let small = Rect::new(0, 1, 100, 25);
    assert!(a.fits(small));
    let b = a.swap(id(&a, W::Well), id(&a, W::Loudness)).unwrap();
    assert!(b.fits(small), "the floor plan is as valid as it was");
    assert_eq!(outline(b.plan()), outline(a.plan()));
}

/// The Widget picker on an empty Pane (a split's) fills it through `replace`, as on any other Pane.
#[test]
fn replace_puts_a_widget_not_on_screen_into_an_empty_pane() {
    let a = Arrangement::from(Node::classic());
    let a = a.split(id(&a, W::Queue), Bottom, None, AREA).unwrap();
    let empty = a.panes().into_iter().find(|p| p.widget.is_none()).unwrap().id;
    let b = a.replace(empty, W::Fft).unwrap();
    assert_eq!(b.widget_in(empty), Some(W::Fft));
    assert_eq!(outline(b.plan()), outline(a.plan()));
    assert_eq!(a.replace(empty, W::Home), Err(Refused::OnScreen(W::Home)), "each Widget at most once");
    assert_eq!(a.replace(PaneId(999), W::Rain), Err(Refused::NoPane));
}

#[test]
fn replace_shows_another_widget_and_home_is_never_replaced() {
    let a = Arrangement::from(Node::classic());
    let q = id(&a, W::Queue);
    let b = a.replace(q, W::Marquee).unwrap();
    assert_eq!(b.widget_in(q), Some(W::Marquee));
    assert!(!b.has(W::Queue), "the replaced Widget leaves the screen");
    assert_eq!(outline(b.plan()), outline(a.plan()));
    assert_eq!(a.replace(q, W::Lyrics), Err(Refused::OnScreen(W::Lyrics)));
    assert_eq!(a.replace(id(&a, W::Home), W::Rain), Err(Refused::Required(W::Home)));
}

#[test]
fn a_line_moved_past_its_limit_stops_at_the_furthest_fit() {
    let a = Arrangement::from(Node::classic());
    let d = a.compute(AREA).dividers[0].clone();
    let b = a.move_line(&d, 0, AREA);
    assert_eq!(b.compute(AREA).rect_of(W::Library).unwrap().width, MIN_W, "at the minimum, not short of it");
    assert!(b.fits(AREA));
    let c = a.move_line(&d, 40, AREA);
    assert_eq!(c.compute(AREA).rect_of(W::Library).unwrap().width, 40);
    // the gravity well's Pane goes down to the Pane minimum like any other (#48: what a Pane holds asks for nothing)
    let col = Node::split(Axis::Vertical, Size::Cells(10), Node::pane(W::Well), Node::pane(W::Queue));
    let a = Arrangement::from(Node::split(Axis::Horizontal, Size::Ratio(0.2), col, Node::pane(W::Home)));
    let d = a.compute(AREA).dividers.iter().find(|d| d.axis == Axis::Vertical).unwrap().clone();
    let b = a.move_line(&d, 0, AREA);
    assert_eq!(b.compute(AREA).rect_of(W::Well).unwrap().height, MIN_H);
}

/// Where the Pane holding `w` starts (its left column, `Horizontal`, or its top row), at `area`.
fn edge(a: &Arrangement, area: Rect, w: W, axis: Axis) -> u16 {
    let r = a.compute(area).rect_of(w).unwrap();
    if axis == Axis::Horizontal { r.x } else { r.y }
}

fn width(a: &Arrangement, area: Rect, w: W) -> u16 {
    a.compute(area).rect_of(w).unwrap().width
}

fn height(a: &Arrangement, area: Rect, w: W) -> u16 {
    a.compute(area).rect_of(w).unwrap().height
}

/// The sizes of the splits along `axis`, in the tree's order.
fn sizes(n: &Node, axis: Axis) -> Vec<Size> {
    match n {
        Node::Pane(_) => vec![],
        Node::Split { axis: own, first, a, b } => {
            let mut v = if *own == axis { vec![*first] } else { vec![] };
            v.extend(sizes(a, axis));
            v.extend(sizes(b, axis));
            v
        }
    }
}

#[test]
fn growing_a_left_pane_leaves_the_right_column_where_it_is() {
    // Q272: `+ +` on a Pane in the left column moved the right column's edge by a cell (pty tiling, #188); the
    // right column is a ratio of what the left one leaves, in both these Designs
    for (design, right) in [(Node::singularity(), W::Well), (Node::event_horizon(), W::Hole)] {
        for w in 100..=220 {
            let area = Rect { width: w, ..AREA };
            let a = Arrangement::from(design.clone());
            let (lib, wide, at) = (id(&a, W::Library), width(&a, area, W::Library), edge(&a, area, right, Axis::Horizontal));
            let (mut grown, mut shrunk) = (a.clone(), a.clone());
            for step in 1..=2 {
                grown = grown.step_line(lib, true, area, Axis::Horizontal).unwrap();
                shrunk = shrunk.step_line(lib, false, area, Axis::Horizontal).unwrap();
                assert_eq!(width(&grown, area, W::Library), wide + 2 * step, "{w} wide, after {step} × +");
                assert_eq!(width(&shrunk, area, W::Library), wide - 2 * step, "{w} wide, after {step} × -");
                assert_eq!(edge(&grown, area, right, Axis::Horizontal), at, "{w} wide, after {step} × +");
                assert_eq!(edge(&shrunk, area, right, Axis::Horizontal), at, "{w} wide, after {step} × -");
            }
        }
    }
}

#[test]
fn growing_a_pane_down_leaves_the_rows_below_where_they_are() {
    // the well over lyrics over the instruments: the well's line moves a row a step, the instruments' row stays
    for h in 30..=70 {
        let area = Rect { height: h, ..AREA };
        let a = Arrangement::from(Node::singularity());
        let (well, tall, at) = (id(&a, W::Well), height(&a, area, W::Well), edge(&a, area, W::Fft, Axis::Vertical));
        let (mut grown, mut shrunk) = (a.clone(), a.clone());
        for step in 1..=2 {
            grown = grown.step_line(well, true, area, Axis::Vertical).unwrap();
            shrunk = shrunk.step_line(well, false, area, Axis::Vertical).unwrap();
            assert_eq!(height(&grown, area, W::Well), tall + step, "{h} high, after {step} steps down");
            assert_eq!(height(&shrunk, area, W::Well), tall - step, "{h} high, after {step} steps up");
            assert_eq!(edge(&grown, area, W::Fft, Axis::Vertical), at, "{h} high, after {step} steps down");
            assert_eq!(edge(&shrunk, area, W::Fft, Axis::Vertical), at, "{h} high, after {step} steps up");
        }
    }
}

#[test]
fn growing_a_pane_beside_a_squeezed_one_grows_that_pane() {
    // the library | stream side by side in the left column, the stream at the Pane minimum: `+` on the library can't
    // move their line, so the column's line moves, and the library (on its near side) gets its share of the room
    let left = Node::split(Axis::Horizontal, Size::Ratio(0.7), Node::pane(W::Library), Node::pane(W::Stream));
    let a = Arrangement::from(Node::split(Axis::Horizontal, Size::Cells(40), left, Node::pane(W::Home)));
    assert_eq!(width(&a, AREA, W::Stream), MIN_W);
    let b = a.step_line(id(&a, W::Library), true, AREA, Axis::Horizontal).unwrap();
    assert!(width(&b, AREA, W::Library) > width(&a, AREA, W::Library), "the library grows: {:?}", rects(&b));
    assert!(width(&b, AREA, W::Stream) <= MIN_W + 1, "the stream doesn't take the step: {:?}", rects(&b));
}

#[test]
fn a_step_and_back_gives_the_floor_plan_back() {
    // lines that didn't have to move are left exactly as they were: Classic's right column is a fixed width, and no
    // row line is touched by a step across
    let a = Arrangement::from(Node::classic());
    let lib = id(&a, W::Library);
    let back = a.step_line(lib, true, AREA, Axis::Horizontal).unwrap().step_line(lib, false, AREA, Axis::Horizontal).unwrap();
    assert_eq!(back, a);
    // in Singularity the held line is a ratio, rewritten to keep its cell: the cells come back, the rows' sizes exactly
    let a = Arrangement::from(Node::singularity());
    let lib = id(&a, W::Library);
    let back = a.step_line(lib, true, AREA, Axis::Horizontal).unwrap().step_line(lib, false, AREA, Axis::Horizontal).unwrap();
    assert_eq!(rects(&back), rects(&a));
    assert_eq!(sizes(back.plan(), Axis::Vertical), sizes(a.plan(), Axis::Vertical));
}

#[test]
fn a_line_that_would_need_an_odd_ratio_moves_in_proportion_instead() {
    // the far column's line at the smallest ratio (0.05): held, `+` on the library would need less, so that line
    // moves in proportion as it did before Q272, and the step isn't refused
    let far = Node::split(Axis::Horizontal, Size::Ratio(0.05), Node::pane(W::Stream), Node::pane(W::Home));
    let a = Arrangement::from(Node::split(Axis::Horizontal, Size::Cells(30), Node::pane(W::Library), far));
    let area = Rect { width: 300, ..AREA };
    let b = a.step_line(id(&a, W::Library), true, area, Axis::Horizontal).unwrap();
    assert_eq!(width(&b, area, W::Library), 32);
    assert!(b.plan().sizes_sane() && b.fits(area));
}

#[test]
fn dragging_the_left_line_leaves_the_right_column_where_it_is() {
    for w in 100..=220 {
        let area = Rect { width: w, ..AREA };
        let a = Arrangement::from(Node::singularity());
        let at = edge(&a, area, W::Well, Axis::Horizontal);
        let d = a.compute(area).dividers[0].clone();
        // a cell, a few and ten either way from where the line is (each rounds the right column's share differently)
        for by in [-10, -3, -1, 1, 3, 10] {
            let pos = (d.cell() as i32 + by) as u16;
            assert_eq!(edge(&a.move_line(&d, pos, area), area, W::Well, Axis::Horizontal), at, "{w} wide, the line moved by {by}");
        }
    }
}

#[test]
fn split_close_and_steps_keep_the_floor_plan_valid_or_say_why() {
    let a = Arrangement::from(Node::classic());
    assert_eq!(a.split(id(&a, W::Queue), Left, Some(W::Home), AREA), Err(Refused::OnScreen(W::Home)));
    let tiny = Rect::new(0, 1, 60, 15);
    let mut b = Arrangement::from(Node::classic());
    let mut refused = None;
    for _ in 0..10 {
        match b.split(id(&b, W::Library), Bottom, None, tiny) {
            Ok(n) => b = n,
            Err(e) => {
                refused = Some(e);
                break;
            }
        }
    }
    assert_eq!(refused, Some(Refused::NoRoom), "split until there is no room");
    assert!(b.fits(tiny));
    // D87: only Home is required; the library, the queue and lyrics close and can be replaced
    assert_eq!(a.close(id(&a, W::Home), AREA), Err(Refused::Required(W::Home)));
    assert_eq!(a.replace(id(&a, W::Home), W::Fft), Err(Refused::Required(W::Home)));
    for w in [W::Library, W::Queue, W::Lyrics] {
        assert!(a.close(id(&a, w), AREA).is_ok_and(|b| !b.has(w)), "{w} closes");
        assert!(a.replace(id(&a, w), W::Starfield).is_ok_and(|b| !b.has(w) && b.has(W::Starfield)), "{w} is replaced");
    }
    let one = Arrangement::from(Node::pane(W::Fft));
    assert_eq!(one.close(PaneId(1), AREA), Err(Refused::LastPane));
    assert_eq!(a.step_line(PaneId(999), true, AREA, Axis::Horizontal), Err(Refused::NoPane));
    assert!(a.step_line(id(&a, W::Library), true, AREA, Axis::Horizontal).is_ok());
    assert_eq!(Refused::Required(W::Home).why(|w| w.name().to_string()), "home can be moved, but never removed");
}

// ── the property test ─────────────────────────────────────────────────

/// A small seeded generator (xorshift64*), so a failing sequence can be replayed from its seed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Widgets an edit may bring in (on screen or not: an edit must refuse the ones that are).
const POOL: [W; 18] = [W::Well, W::Hole, W::Fft, W::Loudness, W::Levels, W::Scope, W::Rain, W::Starfield, W::Stream, W::Top, W::Listening, W::Today, W::Marquee, W::Glow, W::Karaoke, W::Queue, W::Lyrics, W::Home];

/// What an Arrangement must always be, whatever got it there.
fn assert_sound(a: &Arrangement, body: Rect, file: bool, ctx: &str) {
    assert!(a.fits(body), "{ctx}: the floor plan isn't valid at {body:?}\n{a:?}");
    let mut names = a.widgets();
    names.extend(a.tray());
    let mut u = names.clone();
    u.sort();
    u.dedup();
    assert_eq!(u.len(), names.len(), "{ctx}: a Widget twice: {names:?}");
    assert!(names.contains(&W::Home), "{ctx}: Home is gone (from the Panes and the Tray)");
    assert!(a.tray().iter().all(|w| !a.has(*w)), "{ctx}: a Widget both on screen and in the Tray");
    let c = a.compute(body);
    let cells: u32 = c.panes.iter().map(|(_, r)| r.width as u32 * r.height as u32).sum();
    assert_eq!(cells, body.width as u32 * body.height as u32, "{ctx}: the Panes don't tile the screen");
    for (i, (p, r)) in c.panes.iter().enumerate() {
        assert!(r.width >= MIN_W && r.height >= MIN_H, "{ctx}: {p:?} is {r:?}");
        assert!(c.panes.iter().skip(i + 1).all(|(_, o)| r.intersection(*o).is_empty()), "{ctx}: overlap");
    }
    let doc = singularity_config::toml_edit::ser::to_document(a.plan()).unwrap();
    let back: Node = singularity_config::toml_edit::de::from_str(&doc.to_string()).unwrap();
    assert_eq!(&back, a.plan(), "{ctx}: TOML changed it");
    if file {
        let dir = tempfile::tempdir().unwrap();
        let saved = crate::layouts::save(dir.path(), "p", "singularity", "singularity", a).unwrap();
        assert_eq!(crate::layouts::load_dir(dir.path()).0, vec![saved], "{ctx}: a saved file changed it");
    }
}

/// Random 60-edit sequences of every kind of edit (swaps, fills, replacements, line moves and steps, splits with and
/// without a Widget, closes, undo and redo) on every built-in Design at terminal sizes from 60x20 to 300x90. Every
/// edit either keeps the Arrangement sound or is refused for the reason it should be; a contents edit never touches
/// the floor plan and a swap never loses or adds a Widget; undo and redo walk through exactly the states committed.
#[test]
fn random_edit_sequences_keep_every_arrangement_sound() {
    let sizes = [(60u16, 20u16), (80, 24), (100, 30), (120, 40), (160, 48), (200, 60), (300, 90)];
    let (mut sequences, mut committed, mut refused, mut skipped, mut undone, mut swaps) = (0, 0, 0, 0, 0, 0);
    for design in crate::design::DESIGNS {
        let base = Arrangement::from((design.layout)());
        for &(w, h) in &sizes {
            let body = Rect::new(0, 1, w, h - 5);
            for seed in 1..=40u64 {
                if !base.fits(body) {
                    skipped += 1;
                    continue;
                }
                sequences += 1;
                let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ ((w as u64) << 32 | h as u64));
                let mut now = base.clone();
                let mut hist: History<Arrangement> = Default::default();
                let (mut back, mut fwd): (Vec<Arrangement>, Vec<Arrangement>) = (vec![], vec![]);
                for step in 0..60 {
                    let ctx = format!("{} {w}x{h} seed {seed} step {step}", design.id);
                    let panes = now.panes();
                    let pick = |rng: &mut Rng| panes[rng.below(panes.len())].id;
                    let roll = rng.below(14);
                    if roll >= 12 {
                        let undo = roll == 12;
                        let ok = |a: &Arrangement| a.fits(body);
                        let got = if undo { hist.undo(now.clone(), ok) } else { hist.redo(now.clone(), ok) };
                        let want = if undo { back.pop() } else { fwd.pop() };
                        assert_eq!(got, want, "{ctx}: {}", if undo { "undo" } else { "redo" });
                        if let Some(a) = got {
                            if undo { fwd.push(now.clone()) } else { back.push(now.clone()) }
                            assert_sound(&a, body, false, &ctx);
                            now = a;
                            undone += 1;
                        }
                        continue;
                    }
                    let w_new = POOL[rng.below(POOL.len())];
                    let (contents, got) = match roll {
                        0..=2 => {
                            let (x, y) = (pick(&mut rng), pick(&mut rng));
                            let got = now.swap(x, y);
                            match &got {
                                Ok(n) => {
                                    let (mut a, mut b) = (now.widgets(), n.widgets());
                                    a.sort();
                                    b.sort();
                                    assert_eq!(a, b, "{ctx}: a swap changed what's on screen");
                                    assert_eq!((n.widget_in(x), n.widget_in(y)), (now.widget_in(y), now.widget_in(x)), "{ctx}: not swapped");
                                    assert_eq!(n.tray(), now.tray(), "{ctx}: a swap changed the Tray");
                                    swaps += 1;
                                }
                                Err(e) => assert!(x == y && *e == Refused::SamePane || now.widget_in(x).is_none() && now.widget_in(y).is_none() && *e == Refused::NothingToMove, "{ctx}: swap refused: {e:?}"),
                            }
                            (true, got)
                        }
                        // the Widget picker on an empty Pane
                        3 => {
                            let Some(p) = panes.iter().find(|p| p.widget.is_none()).map(|p| p.id) else { continue };
                            let got = now.replace(p, w_new);
                            match got {
                                Ok(ref n) => assert!(n.widget_in(p) == Some(w_new) && !n.tray().contains(&w_new), "{ctx}: an empty Pane filled"),
                                Err(e) => assert!(e == Refused::OnScreen(w_new) && now.has(w_new), "{ctx}: an empty Pane's fill refused: {e:?}"),
                            }
                            (true, got)
                        }
                        4 => {
                            let p = pick(&mut rng);
                            let got = now.replace(p, w_new);
                            match got {
                                Ok(ref n) => assert!(n.widget_in(p) == Some(w_new) && !now.has(w_new), "{ctx}"),
                                Err(e) => assert!(e == Refused::OnScreen(w_new) && now.has(w_new) || e == Refused::Required(W::Home) && now.widget_in(p) == Some(W::Home), "{ctx}: replace refused: {e:?}"),
                            }
                            (true, got)
                        }
                        5 | 6 => {
                            let ds = now.compute(body).dividers;
                            if ds.is_empty() {
                                continue;
                            }
                            let d = ds[rng.below(ds.len())].clone();
                            (false, Ok(now.move_line(&d, rng.below(w as usize + 20) as u16, body)))
                        }
                        7 => (false, now.step_line(pick(&mut rng), rng.below(2) == 0, body, [Axis::Horizontal, Axis::Vertical][rng.below(2)])),
                        8 => {
                            let side = [Left, Right, Top, Bottom][rng.below(4)];
                            let what = if rng.below(2) == 0 { None } else { Some(w_new) };
                            let got = now.split(pick(&mut rng), side, what, body);
                            if let Err(e) = got {
                                assert!(e == Refused::NoRoom || what.is_some_and(|x| e == Refused::OnScreen(x) && now.has(x)), "{ctx}: split refused: {e:?}");
                            }
                            (false, got)
                        }
                        // the Tray: a Pane's Widget set aside (Home too: it waits there)
                        10 => {
                            let p = pick(&mut rng);
                            let got = now.to_tray(p);
                            match &got {
                                Ok(n) => assert!(n.widget_in(p).is_none() && n.tray().last() == now.widget_in(p).as_ref() && n.tray().len() == now.tray().len() + 1, "{ctx}: to the Tray"),
                                Err(e) => assert!(*e == Refused::Empty && now.widget_in(p).is_none(), "{ctx}: to the Tray refused: {e:?}"),
                            }
                            (true, got)
                        }
                        // from the Tray onto a Pane, one removed, or Clear Tray: Home is never lost
                        11 => {
                            if now.tray().is_empty() {
                                continue;
                            }
                            let w = now.tray()[rng.below(now.tray().len())];
                            let got = match rng.below(3) {
                                0 => {
                                    let p = pick(&mut rng);
                                    let got = now.out_of_tray(w, p);
                                    match &got {
                                        Ok(n) => {
                                            assert_eq!(n.widget_in(p), Some(w), "{ctx}");
                                            // nothing lost: what the Pane showed waits where `w` was
                                            assert_eq!(n.tray().len(), now.tray().len() - usize::from(now.widget_in(p).is_none()), "{ctx}");
                                        }
                                        // one black hole on screen at a time
                                        Err(Refused::OneHole(o)) => assert!(crate::layout::is_hole(Some(w)) && now.has(*o) && now.widget_in(p) != Some(*o), "{ctx}"),
                                        Err(e) => panic!("{ctx}: out of the Tray refused: {e:?}"),
                                    }
                                    got
                                }
                                1 => {
                                    let got = now.remove_from_tray(w);
                                    assert!(got.is_ok() != required(Some(w)), "{ctx}: removing {w:?}: {got:?}");
                                    got
                                }
                                _ => {
                                    let n = now.clear_tray();
                                    assert_eq!(n.tray().contains(&W::Home), now.tray().contains(&W::Home), "{ctx}: Clear Tray lost Home");
                                    assert!(n.tray().iter().all(|w| required(Some(*w))), "{ctx}");
                                    Ok(n)
                                }
                            };
                            (true, got)
                        }
                        _ => {
                            let p = pick(&mut rng);
                            let got = now.close(p, body);
                            if let Ok(n) = &got {
                                assert_eq!(n.tray().len(), now.tray().len() + usize::from(now.widget_in(p).is_some()), "{ctx}: closing destroyed its Widget");
                            }
                            if let Err(e) = got {
                                let core = required(now.widget_in(p));
                                assert!(core && matches!(e, Refused::Required(_)) || !core && matches!(e, Refused::NoRoom | Refused::LastPane), "{ctx}: close refused: {e:?}");
                            }
                            (false, got)
                        }
                    };
                    match got {
                        Ok(n) if n != now => {
                            if contents {
                                assert_eq!(outline(n.plan()), outline(now.plan()), "{ctx}: a contents edit moved the floor plan");
                                // and where the Panes are drawn: no Widget (the gravity well included) reshapes them
                                let drawn = |a: &Arrangement| a.compute(body).panes.into_iter().map(|(p, r)| (p.id, r)).collect::<Vec<_>>();
                                assert_eq!(drawn(&n), drawn(&now), "{ctx}: a contents edit moved a Pane on screen");
                            }
                            assert_sound(&n, body, committed % 6 == 0, &ctx);
                            hist.push(now.clone());
                            back.push(now.clone());
                            if back.len() > CAP {
                                back.remove(0);
                            }
                            fwd.clear();
                            now = n;
                            committed += 1;
                        }
                        Ok(_) => {}
                        Err(_) => refused += 1,
                    }
                }
                // and it still lays out, without a panic or an overlap, at any other size
                for (w2, h2) in [(40, 10), (90, 30), (250, 80)] {
                    let c = now.compute(Rect::new(0, 1, w2, h2));
                    let cells: u32 = c.panes.iter().map(|(_, r)| r.width as u32 * r.height as u32).sum();
                    assert_eq!(cells, w2 as u32 * h2 as u32, "{} {w}x{h} seed {seed} shown at {w2}x{h2}", design.id);
                }
            }
        }
    }
    eprintln!("{sequences} sequences ({skipped} skipped: the Design itself doesn't fit), {committed} edits committed ({swaps} swaps), {refused} refused, {undone} undos and redos");
    assert!(sequences >= 1000 && committed >= 12_000 && swaps >= 3_000 && undone >= 3_000, "{sequences} {committed} {swaps} {undone}");
}

/// D87: a split divides only the Pane split; every other Pane keeps its rectangle exactly (a split that could only
/// happen by squeezing a neighbour is refused). Every Pane × every side × every built-in Design × sizes.
#[test]
fn a_split_never_moves_any_other_pane() {
    let sizes = [(80u16, 24u16), (100, 30), (120, 40), (160, 48), (200, 60), (300, 80)];
    let (mut accepted, mut refused) = (0, 0);
    for design in crate::design::DESIGNS {
        let a = Arrangement::from((design.layout)());
        for &(w, h) in &sizes {
            let body = Rect::new(0, 1, w, h - 5);
            if !a.fits(body) {
                continue;
            }
            let before: Vec<(PaneId, Rect)> = a.compute(body).panes.into_iter().map(|(p, r)| (p.id, r)).collect();
            for p in a.panes() {
                for side in [Left, Right, Top, Bottom] {
                    let Ok(b) = a.split(p.id, side, None, body) else {
                        refused += 1;
                        continue;
                    };
                    accepted += 1;
                    let after = b.compute(body).panes;
                    for (id, r) in before.iter().filter(|(id, _)| *id != p.id) {
                        let now = after.iter().find(|(q, _)| q.id == *id).map(|(_, r)| *r);
                        assert_eq!(now, Some(*r), "{} {w}x{h}: splitting {:?} {side:?} moved {id:?}", design.id, p.widget);
                    }
                }
            }
        }
    }
    assert!(accepted > 300 && refused > 0, "{accepted} accepted, {refused} refused");
}

/// Review of #41: the Tray keeps the one-black-hole rule (the two share the hole's state): the black hole waiting in
/// the Tray can't come out next to the gravity well, only in its place.
#[test]
fn a_black_hole_from_the_tray_never_joins_another_on_screen() {
    let a = Arrangement::new(Node::singularity(), vec![W::Hole]);
    let well = id(&a, W::Well);
    assert_eq!(a.out_of_tray(W::Hole, id(&a, W::Fft)), Err(Refused::OneHole(W::Well)));
    let b = a.out_of_tray(W::Hole, well).unwrap();
    assert_eq!((b.widget_in(well), b.tray()), (Some(W::Hole), &[W::Well][..]));
}

/// Review of #41: a file that has Home neither in a Pane nor in the Tray loads with Home waiting in the Tray.
#[test]
fn a_required_widget_missing_from_a_file_waits_in_the_tray() {
    let plan = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(W::Queue), Node::pane(W::Fft));
    assert_eq!(Arrangement::new(plan.clone(), vec![W::Lyrics]).tray(), [W::Lyrics, W::Home]);
    assert_eq!(Arrangement::new(plan, vec![W::Home, W::Home]).tray(), [W::Home], "once");
}

/// #42: the Tray's "+ Widget" adds a Widget that is neither on screen nor waiting, at the Tray's end; the floor plan
/// stays as it was.
#[test]
fn a_widget_added_to_the_tray_waits_at_its_end() {
    let a = Arrangement::new(Node::empty(), vec![]);
    assert_eq!(a.tray(), [W::Home]);
    let b = a.add_to_tray(W::Queue).unwrap();
    assert_eq!(b.tray(), [W::Home, W::Queue]);
    assert_eq!(b.plan(), a.plan());
    assert_eq!(b.add_to_tray(W::Queue), Ok(b.clone()), "once: it stays where it waits");
    let c = b.out_of_tray(W::Queue, b.panes()[0].id).unwrap();
    assert_eq!(c.add_to_tray(W::Queue), Err(Refused::OnScreen(W::Queue)));
}
