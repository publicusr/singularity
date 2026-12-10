//! The font the terminal draws its text with, found on the system, so big text (`bigtext.rs`) is the same lettering
//! as the cells, only bigger (the owner, 2026-11-08: the bundled Noto Sans looked "basic"; "the font I have worked
//! really well for the smaller lyrics widgets").
//!
//! Which family: `SINGULARITY_BIG_FONT` when set, else the terminal's own setting (Ghostty's first `font-family`
//! across its config files and their `config-file` includes, or in Ghostty with none set its built-in JetBrains Mono,
//! as installed or as a Nerd Font build; kitty's `font_family`), else the system's monospace (`fc-match monospace`, where fontconfig is), else a few common monospace families.
//! The face files are found through fontconfig's cache (`fc-match`, a few ms) where it is installed, else (macOS, or
//! none of the families there) by a scan of the system font folders (`fontdb`, which opens every font file: seconds
//! when they aren't in memory, #194); a family that isn't installed is skipped. None found: big text keeps the bundled
//! font.

use std::path::{Path, PathBuf};

/// A face's bytes and its index in a collection file.
pub struct Face {
    pub data: Vec<u8>,
    pub index: u32,
}

/// The terminal font's regular and bold faces (bold is the regular one again when the family has no bold).
pub struct TermFont {
    /// its family's name
    pub family: String,
    pub regular: Face,
    pub bold: Face,
}

/// The families to try, best first.
fn candidates() -> Vec<String> {
    let mut out = vec![];
    if let Ok(f) = std::env::var("SINGULARITY_BIG_FONT")
        && !f.trim().is_empty()
    {
        out.push(f.trim().to_string());
    }
    let kitty = std::env::var_os("KITTY_WINDOW_ID").is_some() || std::env::var("TERM").is_ok_and(|t| t.contains("kitty"));
    let in_ghostty = std::env::var("TERM_PROGRAM").is_ok_and(|t| t.eq_ignore_ascii_case("ghostty"))
        || std::env::var("TERM").is_ok_and(|t| t.contains("ghostty"))
        || std::env::var_os("GHOSTTY_RESOURCES_DIR").is_some();
    let (ghostty, kitty_font) = (ghostty_fonts(ghostty_family(), in_ghostty), kitty_family());
    if kitty {
        out.extend(kitty_font);
        out.extend(ghostty);
    } else {
        out.extend(ghostty);
        out.extend(kitty_font);
    }
    out.extend(fc_monospace());
    out.extend(["JetBrains Mono", "Menlo", "DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono"].map(String::from));
    out
}

/// The config folders a terminal reads from: `$XDG_CONFIG_HOME` (or `~/.config`), and on macOS also
/// `~/Library/Application Support/<app id>`.
fn config_files(dir: &str, mac_id: &str, names: &[&str]) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg = singularity_config::app_folders::xdg_config_home();
    let mut dirs: Vec<PathBuf> = xdg.into_iter().map(|x| x.join(dir)).collect();
    dirs.extend(home.map(|h| h.join("Library/Application Support").join(mac_id)));
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).filter(|p| p.is_file()).collect()
}

/// Ghostty's own font when its config names none: the JetBrains Mono built into it, which the system may have under its
/// own name or a Nerd Font build's (the same letters). Without this, big text took fontconfig's monospace while Ghostty
/// drew the cells in JetBrains Mono: another font beside the app's (#53).
const GHOSTTY_DEFAULT: [&str; 3] = ["JetBrains Mono", "JetBrainsMono Nerd Font Mono", "JetBrainsMono Nerd Font"];

/// The families Ghostty draws with: the configured one, else (running in Ghostty) its built-in default's.
fn ghostty_fonts(configured: Option<String>, in_ghostty: bool) -> Vec<String> {
    match configured {
        Some(f) => vec![f],
        None if in_ghostty => GHOSTTY_DEFAULT.map(String::from).to_vec(),
        None => vec![],
    }
}

fn ghostty_family() -> Option<String> {
    let files = config_files("ghostty", "com.mitchellh.ghostty", &["config", "config.ghostty"]);
    ghostty_font(&ghostty_conf(&files, std::env::var_os("HOME").map(PathBuf::from).as_deref()))
}

/// At most this many `config-file` entries are looked at, read or not (a guard besides the cycle check, #160).
const GHOSTTY_MAX_INCLUDES: usize = 64;

/// Ghostty's config lines in the order it applies them (its `Config.zig`, #160): every default file that exists, in
/// order, then the `config-file` includes they name, in the order named, each read once; an included file's own
/// includes join the end of that list. A relative path is relative to the file naming it, with its links resolved (an
/// absolute or `~/` one keeps the folder as written, the one its own relative includes start from), `~/` is `home`, a
/// leading `?` only makes a missing file quiet (a missing one is skipped either way), and an empty `config-file =`
/// clears the list. A UTF-8 BOM at a file's start is skipped.
fn ghostty_conf(files: &[PathBuf], home: Option<&Path>) -> String {
    let mut text = String::new();
    let mut includes: Vec<PathBuf> = vec![];
    let mut read = |path: &Path, includes: &mut Vec<PathBuf>| {
        let Ok(conf) = std::fs::read_to_string(path) else { return };
        let conf = conf.strip_prefix('\u{feff}').unwrap_or(&conf);
        ghostty_includes(conf, path.parent().unwrap_or(Path::new("/")), home, includes);
        text.push_str(conf);
        text.push('\n');
    };
    for f in files {
        read(f, &mut includes);
    }
    let mut loaded = std::collections::HashSet::new();
    let mut i = 0;
    while i < includes.len() && i < GHOSTTY_MAX_INCLUDES {
        let path = includes[i].clone();
        i += 1;
        if path.is_file() && loaded.insert(path.clone()) {
            read(&path, &mut includes);
        }
    }
    text
}

/// Adds the files `conf`'s `config-file` lines name to `list`, resolved against `base` (the folder of the file). As in
/// Ghostty, the line's quotes come off first (so `"?x"` is an optional `x` and `""` clears the list), then the `?`, then
/// a second pair of quotes (`?"x"`); only a relative path has its links resolved (`path.zig`).
fn ghostty_includes(conf: &str, base: &Path, home: Option<&Path>, list: &mut Vec<PathBuf>) {
    for line in conf.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        if k.trim() != "config-file" {
            continue;
        }
        let v = unquote(v.trim());
        if v.is_empty() {
            list.clear();
            continue;
        }
        let v = unquote(v.strip_prefix('?').unwrap_or(v));
        if v.is_empty() {
            continue;
        }
        match (v.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => list.push(home.join(rest)),
            (Some(_), None) => {}
            (None, _) if Path::new(v).is_absolute() => list.push(PathBuf::from(v)),
            (None, _) => list.push(base.join(v).canonicalize().unwrap_or_else(|_| base.join(v))),
        }
    }
}

/// Ghostty's primary font from its config: the first `font-family` after the last one set empty (each further line
/// adds a fallback; an empty value clears the list).
pub fn ghostty_font(conf: &str) -> Option<String> {
    let mut list: Vec<String> = vec![];
    for line in conf.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        if k.trim() != "font-family" {
            continue;
        }
        let v = unquote(v.trim());
        if v.is_empty() {
            list.clear();
        } else {
            list.push(v.to_string());
        }
    }
    list.into_iter().next()
}

fn kitty_family() -> Option<String> {
    config_files("kitty", "kitty", &["kitty.conf"]).iter().find_map(|p| kitty_font(&std::fs::read_to_string(p).ok()?))
}

/// kitty's `font_family` (the last one set wins): a family name, or `family="Name" …` in newer kittys; `monospace`
/// and `auto` leave it to fontconfig.
pub fn kitty_font(conf: &str) -> Option<String> {
    let mut found = None;
    for line in conf.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("font_family") else { continue };
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim();
        let name = match rest.split_once("family=") {
            Some((_, v)) => {
                let v = v.trim_start();
                match v.chars().next() {
                    Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or("").to_string(),
                    _ => v.split_whitespace().next().unwrap_or("").to_string(),
                }
            }
            None => unquote(rest).to_string(),
        };
        found = (!name.is_empty() && name != "monospace" && name != "auto").then_some(name);
    }
    found
}

fn unquote(v: &str) -> &str {
    v.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(v)
}

/// fontconfig's monospace family, where `fc-match` is installed.
fn fc_monospace() -> Option<String> {
    fc_family(std::process::Command::new("fc-match"))
}

/// What `fc` (an `fc-match`) names as the monospace family.
fn fc_family(fc: std::process::Command) -> Option<String> {
    let s = fc_run(fc, &["-f", "%{family[0]}", "monospace"])?;
    (!s.trim().is_empty()).then(|| s.trim().to_string())
}

/// How long an `fc-match` may take before it counts as no answer (it answers in ms from fontconfig's cache; one that
/// hangs mustn't keep big text in the cells for the whole session).
const FC_DEADLINE: std::time::Duration = std::time::Duration::from_secs(3);

/// What `fc` (an `fc-match`) prints with `args`; None when it isn't installed, fails or takes longer than
/// `FC_DEADLINE`. It runs without the Soloist key (audit S10, #112).
fn fc_run(fc: std::process::Command, args: &[&str]) -> Option<String> {
    fc_run_within(fc, args, FC_DEADLINE)
}

/// [`fc_run`], given up on (killed) after `deadline`.
fn fc_run_within(mut fc: std::process::Command, args: &[&str], deadline: std::time::Duration) -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = fc.env_remove(singularity_config::host::SECRET_ENV).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    // read as it comes, so a long answer (`with_char`'s sorted list) can't fill the pipe and stall it
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = vec![];
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let end = std::time::Instant::now() + deadline;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < end => std::thread::sleep(std::time::Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let out = reader.join().ok()?;
    status.success().then(|| String::from_utf8_lossy(&out).into_owned())
}

/// `s` (a family's name) as a fontconfig pattern needs it: `\`, `-`, `:` and `,` escaped with a `\` (unescaped, `TX-02`
/// is the family `TX` at size 2).
fn fc_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '-' | ':' | ',') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A variable font's file (Google's `Name[wght].ttf`, `…-VF`): fontdue draws only its default instance, so a static
/// face of the same weight is better.
fn variable(p: &Path) -> bool {
    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    n.contains('[') || n.contains("-VF") || n.contains("VF.")
}

/// The face of `family` nearest `weight` in normal width and upright, a static file before a variable one.
fn pick(db: &fontdb::Database, family: &str, weight: u16) -> Option<fontdb::ID> {
    db.faces()
        .filter(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(family)) && f.style == fontdb::Style::Normal)
        .min_by_key(|f| {
            let path_variable = match &f.source {
                fontdb::Source::File(p) | fontdb::Source::SharedFile(p, _) => variable(p),
                fontdb::Source::Binary(_) => false,
            };
            ((f.stretch != fontdb::Stretch::Normal) as u32, f.weight.0.abs_diff(weight), path_variable as u32)
        })
        .map(|f| f.id)
}

/// One face as fontconfig's cache describes it (`FC_FORMAT`), without opening the font file.
struct FcFace {
    families: Vec<String>,
    file: PathBuf,
    /// the face's index in its file; a variable font's named instance has its number in the upper 16 bits
    index: u32,
    /// fontconfig's scale: 80 regular, 180 semibold, 200 bold
    weight: f32,
    /// upright (fontconfig's slant 0, roman)
    upright: bool,
    /// fontconfig would thicken a lighter face to make it bold (`embolden`, its 90-synthetic.conf): no bold face
    embolden: bool,
}

impl FcFace {
    /// The face's index in its file, as fontdue takes it (a named instance's number left out: it draws the default).
    fn face_index(&self) -> u32 {
        self.index & 0xffff
    }

    /// A variable font's named instance, not a face of its own.
    fn named_instance(&self) -> bool {
        self.index >> 16 != 0
    }

    /// A real bold face: bold enough, not one fontconfig would thicken, not a named instance (drawn as its default).
    fn bold(&self) -> bool {
        self.weight >= FC_SEMIBOLD && !self.embolden && !self.named_instance()
    }
}

/// The least weight that counts as bold, on fontdb's scale (OpenType's, 600 semibold) and on fontconfig's (its
/// `FC_WEIGHT_DEMIBOLD`, the same weight): the same threshold either way.
const SEMIBOLD: u16 = 600;
const FC_SEMIBOLD: f32 = 180.0;

/// What `fc-match` prints of a face: index, weight, slant, embolden (empty or `True`), its families (comma-separated),
/// then the file (last, so a `|` in a path is kept).
const FC_FORMAT: &str = "%{index}|%{weight}|%{slant}|%{embolden}|%{family}|%{file}";

fn fc_face(answer: &str) -> Option<FcFace> {
    let mut f = answer.splitn(6, '|');
    let (index, weight, slant, embolden, families, file) = (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
    Some(FcFace {
        index: index.trim().parse().ok()?,
        weight: weight.trim().parse().ok()?,
        upright: slant.trim().parse::<f32>().ok()? == 0.0,
        embolden: embolden.trim().eq_ignore_ascii_case("true"),
        families: families.split(',').map(|n| n.trim().to_string()).collect(),
        file: PathBuf::from(file),
    })
}

/// `family`'s regular and bold faces as fontconfig has them (`fc` makes an `fc-match`): an answer from its cache in a
/// few ms, where fontdb's scan opens every font file on the system. None when fontconfig isn't there, or names another
/// family (it always names some font: a substitute when `family` isn't installed). Any of a face's family names counts
/// (also its legacy and style ones, `JetBrainsMono NFM`, `… Light`), as the terminal itself resolves them the same way.
///
/// Like `pick`: upright, normal width, nearest the weight, and the variable font's own entry (whose weight is a range)
/// left out (`variable=false`). Between a static face and a variable font's named instance of the same weight,
/// fontconfig's order decides (`pick` takes the static one). fontdue draws only a variable font's default instance, so
/// a named instance is read as its file's face and is no bold, as fontdb sees such a file.
fn fc_find(family: &str, fc: impl Fn() -> std::process::Command) -> Option<TermFont> {
    let ask = |weight: &str| {
        let pattern = format!("{}:weight={weight}:slant=roman:width=normal:variable=false", fc_escape(family));
        let f = fc_face(&fc_run(fc(), &["-f", FC_FORMAT, &pattern])?)?;
        (f.upright && f.families.iter().any(|n| n.eq_ignore_ascii_case(family))).then_some(f)
    };
    let read = |f: &FcFace| Some(Face { data: std::fs::read(&f.file).ok()?, index: f.face_index() });
    let regular = read(&ask("regular")?)?;
    let bold = ask("bold").filter(FcFace::bold).and_then(|b| read(&b));
    let bold = bold.unwrap_or_else(|| Face { data: regular.data.clone(), index: regular.index });
    Some(TermFont { family: family.to_string(), regular, bold })
}

fn face(db: &fontdb::Database, id: fontdb::ID) -> Option<Face> {
    db.with_face_data(id, |data, index| Face { data: data.to_vec(), index })
}

/// The system's fonts, scanned at most once for [`find`] and [`with_char`] when fontconfig can't answer: every face in
/// the system's font folders is opened and read (thousands on a Linux desktop). A few hundred ms when the files are in
/// memory; seconds when they aren't, which is why nothing that draws waits for it (`bigtext::ready`).
fn system_fonts() -> &'static fontdb::Database {
    static DB: std::sync::OnceLock<fontdb::Database> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// The terminal's font: the first candidate family fontconfig has (`fc_find`), else, where there is no fontconfig
/// (macOS) or it has none of them, the first one fontdb's scan finds. `None` when no candidate family is installed.
pub fn find() -> Option<TermFont> {
    let families = candidates();
    families.iter().find_map(|f| fc_find(f, || std::process::Command::new("fc-match"))).or_else(|| {
        let db = system_fonts();
        families.iter().find_map(|family| {
            let r = pick(db, family, 400)?;
            let b = pick(db, family, 700).filter(|b| db.face(*b).is_some_and(|f| f.weight.0 >= SEMIBOLD)).unwrap_or(r);
            Some(TermFont { family: family.clone(), regular: face(db, r)?, bold: face(db, b)? })
        })
    })
}

/// A system font that draws `c`, the way a terminal falls back for a character its font (`family`) lacks: fontconfig's
/// order for that family and character where `fc-match` is installed, else any installed face (monospaced, upright
/// and regular weight first). None when no font has it.
pub fn with_char(c: char, family: Option<&str>) -> Option<Face> {
    let has = |data: &[u8], index: u32| ttf_parser::Face::parse(data, index).is_ok_and(|f| f.glyph_index(c).is_some());
    let pattern = format!("{}:charset={:x}", fc_escape(family.unwrap_or("monospace")), c as u32);
    if let Some(out) = fc_run(std::process::Command::new("fc-match"), &["-s", "-f", "%{file}|%{index}\\n", &pattern]) {
        for line in out.lines().take(64) {
            let Some((file, index)) = line.rsplit_once('|') else { continue };
            let index = index.trim().parse().unwrap_or(0);
            if let Ok(data) = std::fs::read(file)
                && has(&data, index)
            {
                return Some(Face { data, index });
            }
        }
    }
    // (the scan `find` made, if it needed one: no second one)
    let db = system_fonts();
    let mut faces: Vec<&fontdb::FaceInfo> = db.faces().collect();
    faces.sort_by_key(|f| (!f.monospaced, f.style != fontdb::Style::Normal, f.weight.0.abs_diff(400)));
    faces.into_iter().find_map(|f| db.with_face_data(f.id, |data, index| has(data, index).then(|| Face { data: data.to_vec(), index })).flatten())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghosttys_primary_font_is_the_first_after_the_last_reset() {
        assert_eq!(ghostty_font("font-size = 11\nfont-family = Noto Sans Mono\nfont-family-bold = X\n"), Some("Noto Sans Mono".into()));
        assert_eq!(ghostty_font("font-family = \"Fira Code\"\nfont-family = Symbols\n"), Some("Fira Code".into()));
        assert_eq!(ghostty_font("font-family = A\nfont-family = \"\"\nfont-family = B\n"), Some("B".into()));
        assert_eq!(ghostty_font("# font-family = A\nfont-size = 3\n"), None);
    }

    /// #160: Ghostty's `config-file` includes, read in its order.
    #[test]
    fn ghosttys_font_is_found_through_its_includes() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let write = |name: &str, body: &str| {
            let p = d.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
            p
        };
        let font = |files: &[PathBuf]| ghostty_font(&ghostty_conf(files, Some(d)));

        // a relative include, and an optional one that is missing
        let main = write("a/config", "font-size = 11\nconfig-file = ?missing\nconfig-file = os\n");
        write("a/os", "font-family = Fake Mono\n");
        assert_eq!(font(&[main]), Some("Fake Mono".into()));

        // nested: the include's own include, relative to the include's folder; `~/` and a quoted path
        let main = write("b/config", "config-file = \"sub/one\"\n");
        write("b/sub/one", "config-file = two\nconfig-file = ~/home-inc\n");
        write("b/sub/two", "font-family = Nested Mono\n");
        write("home-inc", "font-family = Home Mono\n");
        assert_eq!(font(std::slice::from_ref(&main)), Some("Nested Mono".into()), "the first font-family in load order is the primary");
        write("home-inc", "font-family =\nfont-family = Home Mono\n");
        assert_eq!(font(&[main]), Some("Home Mono".into()), "`~/` is the home folder");

        // the line's quotes come off before the `?`: `"?x"` is an optional `x`, `""` clears the list
        let main = write("q/config", "config-file = \"?inc\"\nconfig-file = ?\"other\"\n");
        write("q/inc", "font-family = Quoted Mono\n");
        write("q/other", "font-family =\nfont-family = Other Mono\n");
        assert_eq!(font(&[main]), Some("Other Mono".into()));
        let main = write("q/config", "config-file = \"?inc\"\nconfig-file = \"\"\n");
        assert_eq!(font(&[main]), None);

        // a BOM at a file's start is skipped
        let main = write("bom/config", "\u{feff}font-family = Bom Mono\n");
        assert_eq!(font(&[main]), Some("Bom Mono".into()));

        // a cycle ends
        let main = write("c/config", "config-file = loop\n");
        write("c/loop", "config-file = config\nconfig-file = loop\nfont-family = Loop Mono\n");
        assert_eq!(font(&[main]), Some("Loop Mono".into()));

        // includes load after the file naming them: the main file's font comes first, an include's reset replaces it
        let main = write("d/config", "config-file = over\nfont-family = Main Mono\n");
        write("d/over", "font-family = Fallback Mono\n");
        assert_eq!(font(std::slice::from_ref(&main)), Some("Main Mono".into()), "a further font-family only adds a fallback");
        write("d/over", "font-family = \"\"\nfont-family = Over Mono\n");
        assert_eq!(font(&[main]), Some("Over Mono".into()), "an empty value resets the list");

        // every default file is read, in order, and their includes after all of them
        let first = write("e/config", "config-file = inc\n");
        let second = write("e/config.ghostty", "font-family = Second Mono\n");
        write("e/inc", "font-family = \"\"\nfont-family = Inc Mono\n");
        assert_eq!(font(&[first.clone(), second.clone()]), Some("Inc Mono".into()));
        write("e/inc", "font-size = 3\n");
        assert_eq!(font(&[first, second]), Some("Second Mono".into()), "not only the first file");

        // only a relative include has its links resolved: its own relative includes start from the link's target, an
        // absolute or `~/` one's from the folder as written
        write("g/real/os", "config-file = next\n");
        write("g/real/next", "font-family = Real Mono\n");
        write("g/next", "font-family = Written Mono\n");
        std::os::unix::fs::symlink(d.join("g/real/os"), d.join("g/os")).unwrap();
        let main = write("g/config", "config-file = os\n");
        assert_eq!(font(&[main]), Some("Real Mono".into()));
        let main = write("h/config", &format!("config-file = {}\n", d.join("g/os").display()));
        assert_eq!(font(&[main]), Some("Written Mono".into()));
        let main = write("h/config", "config-file = ~/g/os\n");
        assert_eq!(font(&[main]), Some("Written Mono".into()));

        // an empty `config-file =` clears the includes named so far
        let main = write("f/config", "config-file = inc\nconfig-file =\n");
        write("f/inc", "font-family = Cleared Mono\n");
        assert_eq!(font(&[main]), None);
    }

    #[test]
    fn ghostty_with_no_font_set_draws_its_built_in_jetbrains_mono() {
        assert_eq!(ghostty_fonts(Some("Fira Code".into()), true), ["Fira Code"]);
        assert_eq!(ghostty_fonts(None, true)[0], "JetBrains Mono");
        assert!(ghostty_fonts(None, true).iter().all(|f| f.replace(' ', "").starts_with("JetBrainsMono")));
        assert!(ghostty_fonts(None, false).is_empty(), "another terminal: its own font, or fontconfig's");
    }

    #[test]
    fn kittys_font_family_in_both_spellings() {
        assert_eq!(kitty_font("font_family      Fira Code\nfont_size 11\n"), Some("Fira Code".into()));
        assert_eq!(kitty_font("font_family family=\"JetBrains Mono\" style=Light\n"), Some("JetBrains Mono".into()));
        assert_eq!(kitty_font("font_family monospace\n"), None);
        assert_eq!(kitty_font("font_family_bold X\n"), None);
    }

    #[test]
    fn variable_files_are_told_by_their_names() {
        assert!(variable(Path::new("NotoSansMono[wght].ttf")));
        assert!(variable(Path::new("NotoSansMonoCJK-VF.ttc")));
        assert!(!variable(Path::new("NotoSansMono-Bold.ttf")));
    }

    /// A stand-in `fc-match` with `body` as its script, in a scratch folder to put on `PATH`, and the command that runs
    /// it, with the Soloist key in its environment when `key`.
    fn fake_fc_match(body: &str) -> (tempfile::TempDir, impl Fn(bool) -> std::process::Command + use<>) {
        use singularity_config::host::SECRET_ENV;
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fc-match");
        // written by a child process, so no other test's child can hold it open for writing when it runs
        // ("Text file busy")
        assert!(std::process::Command::new("/bin/sh").args(["-c", "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh", body]).arg(&fake).status().unwrap().success());
        let path = dir.path().to_path_buf();
        let fc = move |key: bool| {
            let mut c = std::process::Command::new("fc-match");
            c.env("PATH", &path);
            if key {
                c.env(SECRET_ENV, "fake-key");
            }
            c
        };
        (dir, fc)
    }

    /// #112: `fc-match` is found on `PATH` and never sees the Soloist key (audit S10). The stand-in prints the key it
    /// was handed, or a family name when it has none.
    #[test]
    fn fc_match_runs_without_the_soloist_key() {
        use singularity_config::host::SECRET_ENV;
        let (_dir, fc) = fake_fc_match(&format!("#!/bin/sh\nprintf '%s' \"${{{SECRET_ENV}:-Fake Mono}}\"\n"));
        assert_eq!(fc_family(fc(false)), Some("Fake Mono".into()), "the stand-in on the scratch PATH answers");
        assert_eq!(fc_family(fc(true)), Some("Fake Mono".into()), "a key in the environment is not passed on");
    }

    /// #194: the terminal's font from fontconfig's answer (no scan of every font), used only when it is the family
    /// asked for: `fc-match` always names some font, another family when the one asked for isn't installed. The
    /// stand-in answers from the pattern it is given (the last argument); the bundled Noto Sans files stand in for the
    /// faces.
    #[test]
    fn fc_matches_answer_is_used_only_when_it_is_the_family_asked_for() {
        use singularity_config::host::SECRET_ENV;
        let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts");
        let (reg, bold) = (fonts.join("NotoSans-Regular.ttf"), fonts.join("NotoSans-Bold.ttf"));
        let (reg_data, bold_data) = (std::fs::read(&reg).unwrap(), std::fs::read(&bold).unwrap());
        let (reg, bold) = (reg.display(), bold.display());
        // (fontconfig prints `embolden` only when one of its rules sets it: empty, or True; the patterns it is asked
        // for are escaped, `\-` for `-`)
        let (_dir, fc) = fake_fc_match(&format!(
            "#!/bin/sh\nfor a; do p=$a; done\n[ -n \"${SECRET_ENV}\" ] && {{ printf '0|80|0||Leaked Mono|{reg}'; exit 0; }}\ncase \"$(printf '%s' \"$p\" | PATH=/usr/bin:/bin tr A-Z a-z)\" in\n\
             'fake mono:'*weight=regular*|'fake mono alias:'*weight=regular*) printf '0|80|0||Fake Mono,Fake Mono Alias|{reg}';;\n\
             'fake mono:'*weight=bold*|'fake mono alias:'*weight=bold*) printf '0|200|0||Fake Mono,Fake Mono Alias|{bold}';;\n\
             'light mono:'*weight=regular*) printf '0|80|0||Light Mono|{reg}';;\n\
             'light mono:'*) printf '0|80|0||Light Mono|{bold}';;\n\
             'medium mono:'*weight=regular*) printf '0|80|0||Medium Mono|{reg}';;\n\
             'medium mono:'*) printf '0|200|0|True|Medium Mono|{bold}';;\n\
             'instance mono:'*weight=regular*) printf '262144|80|0||Instance Mono|{reg}';;\n\
             'instance mono:'*) printf '458752|200|0||Instance Mono|{bold}';;\n\
             'slanted mono:'*) printf '0|80|100||Slanted Mono|{reg}';;\n\
             'tx\\-02:'*weight=regular*) printf '0|80|0||TX-02|{reg}';;\n\
             'tx\\-02:'*) printf '0|200|0||TX-02|{bold}';;\n\
             'odd\\\\mono\\:co 1:'*) printf '0|80|0||Odd\\\\Mono:Co 1|{reg}';;\n\
             *) printf '0|80|0||DejaVu Sans|{bold}';;\nesac\n"
        ));
        let find = |family: &str| fc_find(family, || fc(false));
        // which of the stand-in files a face was read from
        let file = |f: &Face| if f.data == reg_data { "regular" } else if f.data == bold_data { "bold" } else { "another" };

        let f = find("Fake Mono").expect("the family asked for is used");
        assert_eq!((f.family.as_str(), file(&f.regular), file(&f.bold)), ("Fake Mono", "regular", "bold"));
        assert!(find("fake mono").is_some(), "the family's name in any case, as fontdb's");
        assert!(find("Fake Mono Alias").is_some(), "any of the face's family names");

        assert!(find("Missing Mono").is_none(), "fontconfig substituted another family: the next candidate is tried");
        assert!(find("Slanted Mono").is_none(), "only an upright face, as fontdb's");

        let f = find("Light Mono").unwrap();
        assert_eq!(file(&f.bold), "regular", "a family without a bold face: bold is the regular one");
        let f = find("Medium Mono").unwrap();
        assert_eq!(file(&f.bold), "regular", "a lighter face fontconfig would embolden (weight 200 and embolden): no bold");
        let f = find("Instance Mono").unwrap();
        assert_eq!((f.regular.index, file(&f.bold)), (0, "regular"), "a variable font's named instance draws as its default: no bold, the face's own index");

        // unescaped, `TX-02` reads as the family `TX` at size 2, and the font isn't found
        let f = find("TX-02").expect("a name with a hyphen");
        assert_eq!((file(&f.regular), file(&f.bold)), ("regular", "bold"));
        assert!(find("Odd\\Mono:Co 1").is_some(), "a name with a backslash and a colon");

        assert!(fc_find("Leaked Mono", || fc(true)).is_none(), "fc-match runs without the Soloist key (#112)");
        assert!(fc_find("Fake Mono", || fc(true)).is_some(), "and answers all the same");
    }

    #[test]
    fn family_names_are_escaped_for_fontconfig() {
        assert_eq!(fc_escape("Noto Sans Mono"), "Noto Sans Mono");
        assert_eq!(fc_escape("Inconsolata-g"), "Inconsolata\\-g");
        assert_eq!(fc_escape("a\\b:c,d-e"), "a\\\\b\\:c\\,d\\-e");
    }

    /// A hung `fc-match` is given up on (no answer), so it can't hold big text back for good.
    #[test]
    fn a_hung_fc_match_is_given_up_on() {
        let (_dir, fc) = fake_fc_match("#!/bin/sh\nexec /bin/sleep 30\n");
        let t = std::time::Instant::now();
        assert_eq!(fc_run_within(fc(false), &[], std::time::Duration::from_millis(200)), None);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "gave up after {:?}", t.elapsed());
    }
}
