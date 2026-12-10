//! Big text on the pixel tier: a string drawn with a real font into RGBA pixels, sent as a kitty image and placed on
//! cells like a cover. The lyrics and Karaoke Widgets use it to fill a big Pane (a terminal draws every cell's text at
//! one size; Ghostty has no text-sizing protocol to ask for more).
//!
//! The font is the terminal's own (`termfont.rs`: the same lettering as the cells, only bigger); characters it lacks,
//! or no terminal font found, come from a bundled Noto Sans (`assets/fonts`).
//!
//! An image is keyed by everything that shows in it (`key`), so the terminal is sent each one once and steady frames
//! only place it again. Glyphs are rasterized with `fontdue` and kept per size (`GLYPHS`), so a new line costs a blit
//! of glyphs already drawn. A string with a character none of the fonts have is drawn as terminal text instead
//! (`covers`).

use crate::gfx::ImageKey;
use crate::theme::Rgb;
use fontdue::{Font, FontSettings, Metrics};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::OnceLock;

static REGULAR: &[u8] = include_bytes!("../assets/fonts/NotoSans-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../assets/fonts/NotoSans-Bold.ttf");
/// ♩♪♫♬♭♮♯ (an empty lyrics line shows a ♪)
static NOTES: &[u8] = include_bytes!("../assets/fonts/NotoSansMath-Notes.ttf");

struct Fonts {
    /// the terminal's regular and bold faces, and its family's name
    term: Option<(Font, Font)>,
    family: Option<String>,
    regular: Font,
    bold: Font,
    notes: Font,
    /// the main font's ascent and its ascent + descent, in ems
    ascent: f32,
    line: f32,
}

/// The fonts big text draws in, once found ([`fonts`]).
static FONTS: OnceLock<Fonts> = OnceLock::new();

/// The system fonts found for the `ANY_FONT` characters ([`any_font`]).
static FOUND: OnceLock<Vec<(char, Font)>> = OnceLock::new();

fn fonts() -> &'static Fonts {
    #[cfg(test)]
    assert!(!STILL_FINDING.with(|s| s.get()), "asked for the fonts while they are still being found: this waits for the scan");
    FONTS.get_or_init(|| {
        let load = |b: &[u8], index: u32| Font::from_bytes(b, FontSettings { collection_index: index, ..FontSettings::default() });
        let bundled = |b: &'static [u8]| load(b, 0).expect("bundled font");
        // tests measure with the bundled font only, so they don't depend on the PC's fonts
        let found = if cfg!(test) { None } else { crate::termfont::find() };
        let family = found.as_ref().map(|t| t.family.clone());
        let term = found.and_then(|t| Some((load(&t.regular.data, t.regular.index).ok()?, load(&t.bold.data, t.bold.index).ok()?)));
        let regular = bundled(REGULAR);
        let main = term.as_ref().map_or(&regular, |t| &t.0);
        // Noto Sans's ascent and descent when a font doesn't say
        let (ascent, line) = main.horizontal_line_metrics(1.0).map_or((1.069, 1.069 + 0.293), |m| (m.ascent, m.ascent - m.descent));
        Fonts { term, family, regular, bold: bundled(BOLD), notes: bundled(NOTES), ascent, line }
    })
}

/// Why finding the fonts failed, when it did (`warm`'s thread panicked): what it hadn't found stays in the cells for the
/// session (all big text, or only Home's ⌂), and the Client says so once it has given the terminal back ([`failed`]).
static FAILED: OnceLock<String> = OnceLock::new();

/// The thread [`warm`] looks on: a panic there is caught and reported at the end ([`failed`]), so the panic hook leaves
/// the terminal alone for it ([`spares`]).
const LOOK_THREAD: &str = "font-look";

/// Whether a panic on the thread named `thread` is the font look's: caught, the Client goes on, the terminal stays as
/// it is (every other thread's panic restores it, as `ratatui::init`'s hook does).
pub fn spares(thread: Option<&str>) -> bool {
    thread == Some(LOOK_THREAD)
}

/// A panic hook for the Client: `restore` (`ratatui::init`'s, which gives the terminal back), except for a panic on
/// the font look's thread ([`spares`]).
pub fn sparing_the_look(restore: impl Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync + 'static) -> Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync + 'static> {
    Box::new(move |info| {
        if !spares(std::thread::current().name()) {
            restore(info);
        }
    })
}

/// Find the fonts now, once, on a thread of their own, so the first big text doesn't wait for the scan (`ready`).
pub fn warm() {
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| {
        let look = std::thread::Builder::new().name(LOOK_THREAD.into()).spawn(|| {
            let found = std::panic::catch_unwind(|| {
                fonts();
                FOUND.get_or_init(find_any);
            });
            if let Err(e) = found {
                let why = e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned());
                let _ = FAILED.set(why.unwrap_or_else(|| "a panic".into()));
            }
        });
        if let Err(e) = look {
            let _ = FAILED.set(format!("no thread to look on: {e}"));
        }
    });
}

/// Why big text was off this session, if finding the fonts failed.
pub fn failed() -> Option<&'static str> {
    FAILED.get().map(String::as_str)
}

/// Whether big text can be drawn now: the terminal's font is found. Until then nothing draws big text, as asking for
/// the fonts would wait for the scan, a few hundred ms, and seconds when the font files aren't in memory (Q243: a start
/// that took 10–15 s). Starts [`warm`] if nothing has.
pub fn ready() -> bool {
    can_draw(None)
}

/// [`ready`] for text with `c` in it: one of `ANY_FONT` (Home's ⌂) also waits for the system font that has it.
pub fn ready_for(c: char) -> bool {
    can_draw(Some(c))
}

fn can_draw(c: Option<char>) -> bool {
    #[cfg(test)]
    {
        if STILL_FINDING.with(|s| s.get()) || c.is_some_and(|c| ANY_FONT.contains(&c)) && STILL_FINDING_ANY.with(|s| s.get()) {
            return false;
        }
        // (tests: the bundled fonts and no system ones, found at once)
        fonts();
        FOUND.get_or_init(Vec::new);
    }
    #[cfg(not(test))]
    warm();
    scanned(&FONTS, &FOUND, c)
}

/// Whether the scan has found what drawing `c` (or any text, for `None`) needs.
fn scanned(fonts: &OnceLock<Fonts>, found: &OnceLock<Vec<(char, Font)>>, c: Option<char>) -> bool {
    fonts.get().is_some() && c.is_none_or(|c| !ANY_FONT.contains(&c) || found.get().is_some())
}

/// Characters big text takes from any font on the system when the terminal's and the bundled ones lack them, as a
/// terminal falls back for a character its font lacks: Home's ⌂ in the library (#76). Other text keeps to those
/// fonts (a character they lack is drawn as terminal text).
const ANY_FONT: [char; 1] = ['⌂'];

#[cfg(test)]
thread_local! {
    /// tests: whether "the system" has the `ANY_FONT` characters (the bundled font stands in: `stand_in`)
    static SYSTEM_HAS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: pretend a system font has the `ANY_FONT` characters (`true`) or none does.
#[cfg(test)]
pub fn pretend_system_has(yes: bool) {
    SYSTEM_HAS.with(|s| s.set(yes));
}

#[cfg(test)]
thread_local! {
    /// tests: the fonts are still being found (`warm`'s scan): asking for them then would wait for it
    static STILL_FINDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: pretend the system's fonts are still being found (`true`): anything that asks for them panics, as it would
/// wait for the scan.
#[cfg(test)]
pub fn pretend_still_finding(yes: bool) {
    STILL_FINDING.with(|s| s.set(yes));
}

#[cfg(test)]
thread_local! {
    /// tests: the terminal's font is found, the system font for the `ANY_FONT` characters not yet
    static STILL_FINDING_ANY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: pretend the system font for the `ANY_FONT` characters is still being looked for (`true`).
#[cfg(test)]
pub fn pretend_still_finding_any(yes: bool) {
    STILL_FINDING_ANY.with(|s| s.set(yes));
}

/// The character whose glyph draws `c`: `c`, except in tests pretending a system font has the `ANY_FONT` characters,
/// where the bundled font's "A" stands in for them (its own box for them is empty).
fn stand_in(c: char) -> char {
    #[cfg(test)]
    if SYSTEM_HAS.with(|s| s.get()) && ANY_FONT.contains(&c) {
        return 'A';
    }
    c
}

/// A system font for `c`, one of `ANY_FONT`, once [`warm`] has found it (drawing never starts the look itself: text
/// with `c` waits for `ready_for`, other text draws `c` as missing meanwhile).
fn any_font(c: char) -> Option<&'static Font> {
    if cfg!(test) {
        #[cfg(test)]
        return SYSTEM_HAS.with(|s| s.get()).then(|| &fonts().regular);
    }
    FOUND.get()?.iter().find(|(k, _)| *k == c).map(|(_, f)| f)
}

/// The system fonts for the `ANY_FONT` characters, in the terminal's fallback order.
fn find_any() -> Vec<(char, Font)> {
    let family = fonts().family.as_deref();
    ANY_FONT
        .iter()
        .filter_map(|&c| {
            let f = crate::termfont::with_char(c, family)?;
            Some((c, Font::from_bytes(f.data, FontSettings { collection_index: f.index, ..FontSettings::default() }).ok()?))
        })
        .collect()
}

/// The main font's ascent, in ems: the baseline's depth in a line.
pub fn ascent() -> f32 {
    fonts().ascent
}

/// A line's height in ems (ascent + descent, no extra leading).
pub fn line() -> f32 {
    fonts().line
}

/// The font that draws `c`: the terminal's, else the bundled one, else the notes', else (for `ANY_FONT`) any on the
/// system.
fn font_for(c: char, bold: bool) -> Option<&'static Font> {
    let f = fonts();
    let term = f.term.as_ref().map(|t| if bold { &t.1 } else { &t.0 });
    let main = if bold { &f.bold } else { &f.regular };
    [term, Some(main), Some(&f.notes)].into_iter().flatten().find(|font| font.lookup_glyph_index(c) != 0).or_else(|| ANY_FONT.contains(&c).then(|| any_font(c)).flatten())
}

/// Whether the fonts draw every character of `s` (spaces and invisible marks aside).
pub fn covers(s: &str) -> bool {
    s.chars().all(|c| c.is_whitespace() || c.is_control() || c == '\u{200b}' || c == '\u{fe0f}' || font_for(c, false).is_some())
}

/// How far `c` moves the pen at `px` pixels to the em.
pub fn advance(c: char, px: f32, bold: bool) -> f32 {
    font_for(c, bold).map_or(0.0, |f| f.metrics(stand_in(c), px).advance_width)
}

/// The ink of `c` drawn at `px` in the regular face: its left edge from the pen, its bottom over the baseline, its
/// width and height. None when no font draws it.
pub fn ink(c: char, px: f32) -> Option<(f32, f32, f32, f32)> {
    let m = font_for(c, false)?.metrics(stand_in(c), px);
    Some((m.xmin as f32, m.ymin as f32, m.width as f32, m.height as f32))
}

/// `s`'s width at `px`.
pub fn width(s: &str, px: f32, bold: bool) -> f32 {
    s.chars().map(|c| advance(c, px, bold)).sum()
}

/// The width of the longer of `lines` (nine in ten are no wider, or the longest when it is only a little wider; at
/// most `stretch` times the middle one's), in ems of bold big text: big text that wide spans the Pane, longer lines
/// wrap.
pub fn typical<'a>(lines: impl Iterator<Item = &'a str>, stretch: f32) -> f32 {
    let mut w: Vec<f32> = lines.filter(|l| !l.trim().is_empty()).map(|l| width(l.trim(), 1.0, true)).collect();
    if w.is_empty() {
        return 1.0;
    }
    w.sort_by(f32::total_cmp);
    let (median, p90, max) = (w[w.len() / 2], w[(w.len() * 9 / 10).min(w.len() - 1)], w[w.len() - 1]);
    // a song with many long lines still gets text its middling lines fill most of the Pane with
    (if max <= p90 * 1.15 { max } else { p90 }).min(median * stretch)
}

/// `s` wrapped into rows: the first at most `max` wide, the rest `max - indent` (the indent not included), by words; a
/// word too wide for a row is broken. `measure` gives a string's width.
pub fn wrap(s: &str, max: f32, indent: f32, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let mut rows = vec![String::new()];
    let room = |n: usize| if n == 1 { max } else { (max - indent).max(1.0) };
    let space = measure(" ");
    let mut cur_w = 0.0;
    for word in s.split_whitespace() {
        let ww = measure(word);
        let need = if rows.last().unwrap().is_empty() { ww } else { cur_w + space + ww };
        if need <= room(rows.len()) {
            let cur = rows.last_mut().unwrap();
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
            cur_w = need;
            continue;
        }
        if !rows.last().unwrap().is_empty() {
            rows.push(String::new());
            cur_w = 0.0;
        }
        if ww <= room(rows.len()) {
            rows.last_mut().unwrap().push_str(word);
            cur_w = ww;
            continue;
        }
        // a word wider than a row is broken across rows
        let mut tmp = [0u8; 4];
        for c in word.chars() {
            let cw = measure(c.encode_utf8(&mut tmp));
            if !rows.last().unwrap().is_empty() && cur_w + cw > room(rows.len()) {
                rows.push(String::new());
                cur_w = 0.0;
            }
            rows.last_mut().unwrap().push(c);
            cur_w += cw;
        }
    }
    rows
}

/// A run of text in one colour and size, `x` pixels from the image's left, on the image's baseline.
#[derive(Debug, Clone, PartialEq)]
pub struct Span<'a> {
    pub x: f32,
    pub text: &'a str,
    pub rgb: Rgb,
    pub px: f32,
    pub bold: bool,
}

/// A band of colour across an image from pixel row `.1` to `.2`, under its text (the lyrics' current line).
pub type Band = Option<(Rgb, u32, u32)>;

/// An image of `spans`, `w`×`h` pixels, the baseline `baseline` pixels from its top: the key it is stored under.
pub fn key(spans: &[Span], w: u32, h: u32, baseline: f32) -> ImageKey {
    key_on(spans, w, h, baseline, None)
}

/// `key` for an image of `spans` on `band`.
pub fn key_on(spans: &[Span], w: u32, h: u32, baseline: f32, band: Band) -> ImageKey {
    let mut s = std::collections::hash_map::DefaultHasher::new();
    baseline.to_bits().hash(&mut s);
    band.map(|(c, y0, y1)| (c.0, c.1, c.2, y0, y1)).hash(&mut s);
    for sp in spans {
        (sp.x.to_bits(), sp.text, sp.rgb.0, sp.rgb.1, sp.rgb.2, sp.px.to_bits(), sp.bold).hash(&mut s);
    }
    ImageKey { source: format!("text:{:016x}", s.finish()), w, h }
}

type Glyph = Rc<(Metrics, Vec<u8>)>;

thread_local! {
    /// Rasterized glyphs by (character, size, bold). Cleared when it grows past a few thousand (sizes change only with
    /// the Pane, so that is rare).
    static GLYPHS: RefCell<HashMap<(char, u32, bool), Glyph>> = RefCell::new(HashMap::new());
    static RASTERIZED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many glyphs have been rasterized so far on this thread (the cache's misses; for tests).
#[cfg(test)]
pub fn rasterized() -> u64 {
    RASTERIZED.with(|r| r.get())
}

fn glyph(c: char, px: f32, bold: bool) -> Option<Glyph> {
    let font = font_for(c, bold)?;
    GLYPHS.with(|g| {
        let mut g = g.borrow_mut();
        if g.len() > 4096 {
            g.clear();
        }
        Some(
            g.entry((c, px.to_bits(), bold))
                .or_insert_with(|| {
                    RASTERIZED.with(|r| r.set(r.get() + 1));
                    Rc::new(font.rasterize(stand_in(c), px))
                })
                .clone(),
        )
    })
}

/// Coverage to alpha: a touch fuller than linear, so thin strokes hold up on a dark background.
fn alpha(cov: u8) -> u8 {
    static LUT: OnceLock<[u8; 256]> = OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| ((i as f32 / 255.0).powf(0.8) * 255.0).round() as u8))[cov as usize]
}

/// Draw `spans` into a transparent `w`×`h` RGBA image, on a baseline `baseline` pixels from the top.
pub fn render(spans: &[Span], w: u32, h: u32, baseline: f32) -> Vec<u8> {
    render_on(spans, w, h, baseline, None)
}

/// `render` on `band`: its rows opaque in its colour, the text blended over them.
pub fn render_on(spans: &[Span], w: u32, h: u32, baseline: f32, band: Band) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut px = vec![0u8; w * h * 4];
    if let Some((c, y0, y1)) = band {
        for p in px[(y0 as usize).min(h) * w * 4..(y1 as usize).min(h) * w * 4].chunks_mut(4) {
            p.copy_from_slice(&[c.0, c.1, c.2, 255]);
        }
    }
    for sp in spans {
        let mut pen = sp.x;
        for c in sp.text.chars() {
            let Some(g) = glyph(c, sp.px, sp.bold) else { continue };
            let (m, cov) = (&g.0, &g.1);
            // the bitmap's top-left: `ymin` is its bottom's height over the baseline
            let gx = (pen + m.xmin as f32).round() as i64;
            let gy = (baseline - m.ymin as f32 - m.height as f32).round() as i64;
            for row in 0..m.height {
                let y = gy + row as i64;
                if y < 0 || y >= h as i64 {
                    continue;
                }
                for col in 0..m.width {
                    let x = gx + col as i64;
                    let a = cov[row * m.width + col];
                    if a == 0 || x < 0 || x >= w as i64 {
                        continue;
                    }
                    let a = alpha(a);
                    let i = (y as usize * w + x as usize) * 4;
                    if px[i + 3] == 255 {
                        // over the band (or full ink): blended
                        let mix = |o: u8, n: u8| ((o as u32 * (255 - a as u32) + n as u32 * a as u32) / 255) as u8;
                        px[i] = mix(px[i], sp.rgb.0);
                        px[i + 1] = mix(px[i + 1], sp.rgb.1);
                        px[i + 2] = mix(px[i + 2], sp.rgb.2);
                    } else if a > px[i + 3] {
                        px[i..i + 4].copy_from_slice(&[sp.rgb.0, sp.rgb.1, sp.rgb.2, a]);
                    }
                }
            }
            pen += m.advance_width;
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Q243: what the scan has found decides what can be drawn, never waiting for the rest: any text once the
    /// terminal's font is in, Home's ⌂ once the system font that has it is in too.
    #[test]
    fn big_text_waits_only_for_what_it_draws() {
        let (fonts, found) = (OnceLock::new(), OnceLock::new());
        assert!(!scanned(&fonts, &found, None) && !scanned(&fonts, &found, Some('⌂')), "nothing found yet");
        let bundled = |b: &'static [u8]| Font::from_bytes(b, FontSettings::default()).unwrap();
        let _ = fonts.set(Fonts { term: None, family: None, regular: bundled(REGULAR), bold: bundled(BOLD), notes: bundled(NOTES), ascent: 1.0, line: 1.3 });
        assert!(scanned(&fonts, &found, None) && scanned(&fonts, &found, Some('a')), "the lyrics and Karaoke can go");
        assert!(!scanned(&fonts, &found, Some('⌂')), "the ⌂ waits for its system font");
        let _ = found.set(vec![]);
        assert!(scanned(&fonts, &found, Some('⌂')), "found (none has it: the dots, not a wait)");
    }

    /// A panic in the font look is caught and the Client goes on, so the hook must not give the terminal back for it;
    /// a panic on any other thread still does (`ratatui::init`'s hook, here a recorder standing in for it).
    #[test]
    fn only_the_font_looks_panic_keeps_the_terminal() {
        use std::sync::{Arc, Mutex};
        assert!(spares(Some(LOOK_THREAD)));
        assert!(!spares(None) && !spares(Some("main")) && !spares(Some("tokio-runtime-worker")));
        // the hook as the Client sets it, over a stand-in that notes which threads it restored for (and passes every
        // panic on to the test harness's own hook, so other tests' messages still show)
        let before: Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync> = Arc::from(std::panic::take_hook());
        let restored = Arc::new(Mutex::new(Vec::<String>::new()));
        let (seen, chained) = (restored.clone(), before.clone());
        std::panic::set_hook(sparing_the_look(move |info| {
            seen.lock().unwrap().push(std::thread::current().name().unwrap_or("").to_string());
            chained(info);
        }));
        for name in [LOOK_THREAD, "q243-other"] {
            let t = std::thread::Builder::new().name(name.into()).spawn(|| panic!("a test panic")).unwrap();
            assert!(t.join().is_err());
        }
        let back = before.clone();
        std::panic::set_hook(Box::new(move |info| back(info)));
        let restored = restored.lock().unwrap();
        assert!(restored.iter().any(|n| n == "q243-other"), "another thread's panic restores the terminal: {restored:?}");
        assert!(!restored.iter().any(|n| n == LOOK_THREAD), "the font look's doesn't: {restored:?}");
    }

    #[test]
    fn the_fonts_cover_latin_greek_cyrillic_and_the_note() {
        assert!(covers("Ünïcödé — “quotes” … żółw, ñandú, Ελλάδα, Москва ♪"));
        assert!(!covers("光が曲がる"), "no CJK: drawn as terminal text");
        assert!(!covers("emoji 🎤"));
    }

    #[test]
    fn widths_grow_with_size_and_text() {
        let a = width("hello world", 20.0, false);
        assert!(a > 0.0 && (width("hello world", 40.0, false) - 2.0 * a).abs() < 1.0);
        assert!(width("hello world", 20.0, true) > a, "bold is wider");
        assert!(width("hello world!", 20.0, false) > a);
    }

    #[test]
    fn wrapping_keeps_rows_inside_their_width() {
        let m = |s: &str| width(s, 30.0, false);
        let text = "Every line a slow orbit, and the long ones fold over onto the next row incomprehensibilities";
        for max in [40.0, 90.0, 200.0, 400.0, 2000.0] {
            let rows = wrap(text, max, 25.0, m);
            for (k, r) in rows.iter().enumerate() {
                let room = if k == 0 { max } else { max - 25.0 };
                assert!(m(r) <= room + 0.01 || r.chars().count() == 1, "{max}: {r:?}");
            }
            assert_eq!(rows.join(" ").split_whitespace().collect::<String>(), text.split_whitespace().collect::<String>(), "nothing lost at {max}");
        }
        assert_eq!(wrap("short", 1000.0, 10.0, m), ["short"]);
    }

    #[test]
    fn rendering_draws_inside_the_image_in_the_colour_given() {
        let spans = [Span { x: 2.0, text: "Hi ♪", rgb: Rgb(200, 100, 50), px: 30.0, bold: true }];
        let (w, h) = (80, 44);
        let px = render(&spans, w, h, 32.0);
        assert_eq!(px.len(), (w * h * 4) as usize);
        let lit: Vec<&[u8]> = px.chunks(4).filter(|p| p[3] > 0).collect();
        assert!(lit.len() > 100, "ink");
        assert!(lit.iter().all(|p| p[..3] == [200, 100, 50]));
        // the same picture, the same key; anything else, another
        assert_eq!(key(&spans, w, h, 32.0), key(&spans, w, h, 32.0));
        let mut other = spans.clone();
        other[0].rgb = Rgb(1, 2, 3);
        assert_ne!(key(&spans, w, h, 32.0), key(&other, w, h, 32.0));
        // glyphs are rasterized once per size
        let before = rasterized();
        let _ = render(&spans, w, h, 32.0);
        assert_eq!(rasterized(), before);
    }

    #[test]
    fn a_band_lies_under_the_text_across_its_rows() {
        let spans = [Span { x: 2.0, text: "Hi", rgb: Rgb(250, 250, 250), px: 30.0, bold: false }];
        let (w, h, band) = (60u32, 50u32, Some((Rgb(40, 30, 20), 5, 45)));
        let px = render_on(&spans, w, h, 32.0, band);
        let at = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..][..4];
        assert_eq!(at(59, 5), [40, 30, 20, 255], "the band, to the image's edge");
        assert_eq!(at(0, 44), [40, 30, 20, 255]);
        assert_eq!(at(30, 4)[3], 0, "above it, clear");
        assert_eq!(at(30, 45)[3], 0, "below it, clear");
        // the ink is blended over the band: opaque, between the band and the text's colour
        let ink: Vec<&[u8]> = px.chunks(4).filter(|p| p[0] > 40).collect();
        assert!(ink.len() > 50 && ink.iter().all(|p| p[3] == 255 && p[0] >= p[2]), "{}", ink.len());
        assert_ne!(key_on(&spans, w, h, 32.0, band), key(&spans, w, h, 32.0), "a band, another image");
    }
}
