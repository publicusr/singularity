//! Designs (#18, D8, D102): each is a Layout preset, a simpler one for a small window, and the Themes made for it,
//! shipped together. A fresh config.toml starts with Golden Hour; Singularity is what shows before config.toml is read.

use crate::layout::{Node, Widget};
use ratatui::layout::Rect;
use singularity_config::OscLook;

pub struct Design {
    /// `ui.design` in config.toml
    pub id: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    pub layout: fn() -> Node,
    /// its Panes in a small window ([`small`]): fewer, so none only says it is too small
    pub compact: fn() -> Node,
    /// its palette variants (`t` cycles them); the first is its own
    pub themes: &'static [&'static str],
    /// the black hole's Disk look it starts with
    pub look: usize,
    /// the oscilloscope's look, unless config.toml names one
    pub osc: OscLook,
    /// the player bar's prompt (`singularity:~$`); None: a plain "from …" line
    pub prompt: Option<&'static str>,
    /// how it words the Panes' titles; `titles` has the exceptions
    pub voice: Voice,
    /// Pane titles that differ from its voice's
    pub titles: &'static [(Widget, &'static str)],
}

/// How a Design words its Panes' titles: one voice each, never two on a screen (the house style, D99).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Voice {
    /// the Widgets' own names, some of them shell commands (`~/library`)
    Shell,
    /// plain words in lower case
    Plain,
    /// plain words, capitalised
    Capitalised,
    /// plain words in capitals, like engraved plates
    Capitals,
}

/// Is `window` small enough for a Design's compact layout?
pub fn small(window: Rect) -> bool {
    window.width > 0 && (window.width < 96 || window.height < 28)
}

impl Design {
    /// Its layout for `window` (one not sized yet: the full one).
    pub fn layout_in(&self, window: Rect) -> Node {
        if small(window) { (self.compact)() } else { (self.layout)() }
    }
}

pub const DESIGNS: [Design; 7] = [
    Design {
        id: "singularity",
        name: "Singularity",
        blurb: "the black hole in the middle",
        layout: Node::singularity,
        compact: Node::singularity_compact,
        themes: &["singularity", "event-horizon"],
        look: 0,
        osc: OscLook::Trace,
        prompt: Some("singularity"),
        voice: Voice::Shell,
        titles: &[(Widget::Home, "~/home")],
    },
    Design {
        id: "golden-hour",
        name: "Golden Hour",
        blurb: "the last hour of sun",
        layout: Node::golden_hour,
        compact: Node::golden_hour_compact,
        themes: &["golden-hour", "terracotta"],
        look: 3,
        osc: OscLook::Ridge,
        prompt: None,
        voice: Voice::Plain,
        titles: &[],
    },
    Design {
        id: "cockpit",
        name: "Cockpit",
        blurb: "glass instruments, amber lamps",
        layout: Node::cockpit,
        compact: Node::cockpit_compact,
        themes: &["cockpit", "cockpit-btop", "cockpit-ice", "cockpit-amber", "cockpit-violet", "cockpit-mono"],
        look: 4,
        osc: OscLook::Phosphor,
        prompt: None,
        voice: Voice::Capitals,
        titles: &[],
    },
    Design {
        id: "atlas",
        name: "Atlas",
        blurb: "the song as a landscape",
        layout: Node::atlas,
        compact: Node::atlas_compact,
        themes: &["atlas", "moss"],
        look: 0,
        osc: OscLook::Trace,
        prompt: None,
        voice: Voice::Capitalised,
        titles: &[(Widget::Contour, "Tonight's terrain"), (Widget::Queue, "Next stops"), (Widget::Lyrics, "Field notes")],
    },
    Design {
        id: "karaoke",
        name: "Karaoke",
        blurb: "sing along, the ball keeps time",
        layout: Node::karaoke,
        compact: Node::karaoke_compact,
        themes: &["neon", "sunset", "lagoon"],
        look: 3,
        osc: OscLook::Trace,
        prompt: None,
        voice: Voice::Plain,
        titles: &[(Widget::Karaoke, "♪ on stage"), (Widget::Lyrics, "the whole song")],
    },
    Design {
        id: "terminal",
        name: "Terminal",
        blurb: "phosphor on black, rain",
        layout: Node::terminal,
        compact: Node::terminal_compact,
        themes: &["terminal-green", "terminal-amber", "terminal-ice"],
        look: 1,
        osc: OscLook::Trace,
        prompt: Some("you@singularity"),
        voice: Voice::Shell,
        titles: &[
            (Widget::Library, "tree ~/library"),
            (Widget::Home, "ls ~/home"),
            (Widget::Queue, "cat queue"),
            (Widget::Fft, "fft --live"),
            (Widget::Rain, "rain --audio"),
            (Widget::Top, "top"),
        ],
    },
    Design {
        id: "classic",
        name: "Classic+",
        blurb: "the desktop app, on black",
        layout: Node::classic,
        compact: Node::classic_compact,
        themes: &["classic"],
        look: 0,
        osc: OscLook::Trace,
        prompt: None,
        voice: Voice::Capitalised,
        titles: &[],
    },
];

/// The built-in Designs in the order they are offered: the one a new user starts with first.
pub fn offered() -> impl Iterator<Item = &'static Design> {
    let first = |d: &&Design| d.id == "golden-hour";
    DESIGNS.iter().filter(first).chain(DESIGNS.iter().filter(move |d| !first(d)))
}

/// A Design that is now another's second Theme (D102): config.toml and saved Designs may still name it.
const EVENT_HORIZON: &str = "event-horizon";

pub fn by_id(id: &str) -> Option<usize> {
    let id = if id == EVENT_HORIZON { "singularity" } else { id };
    DESIGNS.iter().position(|d| d.id == id)
}

/// The Theme meant by `theme` in a file that names Design `design`, where "" is the Design's own: Event Horizon's
/// colours for a file from when it was a Design.
pub fn theme_meant<'a>(design: &str, theme: &'a str) -> &'a str {
    if theme.is_empty() && design == EVENT_HORIZON { EVENT_HORIZON } else { theme }
}

/// A Widget's name in plain words, where its usual title is a command or says more than its name.
fn plain(w: Widget, usual: &'static str) -> &'static str {
    match w {
        Widget::Library => "library",
        Widget::Lyrics => "lyrics",
        Widget::Queue => "up next",
        Widget::Fft => "spectrum",
        Widget::Scope => "scope",
        Widget::Contour => "terrain",
        Widget::NowPlaying => "now playing",
        Widget::Listening => "listening",
        Widget::Top => "top",
        _ => usual,
    }
}

/// A Pane's title in design `d`.
pub fn title(d: usize, w: Widget, usual: &'static str) -> String {
    let d = &DESIGNS[d];
    match d.titles.iter().find(|(s, _)| *s == w) {
        Some((_, t)) => t.to_string(),
        None if d.voice == Voice::Shell => usual.to_string(),
        None => say(d, plain(w, usual)),
    }
}

/// One of the app's own words (a page's name) in `d`'s voice.
pub fn say(d: &Design, words: &str) -> String {
    match d.voice {
        Voice::Shell | Voice::Plain => words.to_string(),
        Voice::Capitals => words.to_uppercase(),
        Voice::Capitalised => {
            let mut c = words.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        }
    }
}

/// A new user's config.toml, but with the Singularity design, for tests that count on its Panes.
#[cfg(test)]
pub fn config_of_singularity() -> String {
    singularity_config::DEFAULT_CONFIG.replace("design = \"golden-hour\"", "design = \"singularity\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_design_has_a_home_pane_and_real_themes() {
        for d in &DESIGNS {
            for (tree, w, h) in [((d.layout)(), 200, 60), ((d.compact)(), 80, 24)] {
                let slots = tree.compute(Rect::new(0, 0, w, h)).panes;
                for needed in [Widget::Home, Widget::Library, Widget::Queue, Widget::Lyrics] {
                    assert!(slots.iter().any(|(p, _)| p.holds(needed)), "{}: {needed:?} at {w}x{h}", d.id);
                }
            }
            for t in d.themes {
                assert!(crate::theme::builtin(t).is_some(), "{}: {t}", d.id);
            }
        }
        assert_eq!(DESIGNS[0].id, "singularity", "a config.toml that names no Design keeps it");
        assert_eq!(offered().next().unwrap().id, "golden-hour");
        assert_eq!(offered().count(), DESIGNS.len());
    }

    #[test]
    fn a_new_user_starts_with_golden_hour_and_an_old_file_keeps_what_it_had() {
        let fresh: singularity_config::Config = singularity_config::toml_edit::de::from_str(singularity_config::DEFAULT_CONFIG).unwrap();
        assert_eq!((fresh.ui.design.as_str(), fresh.osc.look), ("golden-hour", None));
        assert_eq!(singularity_config::Config::default().ui.design, "singularity");
    }

    #[test]
    fn one_voice_per_design() {
        let t = |id: &str, w: Widget, usual: &'static str| title(by_id(id).unwrap(), w, usual);
        assert_eq!(t("golden-hour", Widget::Queue, "queue"), "up next");
        assert_eq!(t("cockpit", Widget::Lyrics, "tail -f lyrics.log"), "LYRICS");
        assert_eq!(t("classic", Widget::NowPlaying, "now playing"), "Now playing");
        assert_eq!(t("singularity", Widget::Lyrics, "tail -f lyrics.log"), "tail -f lyrics.log");
        assert_eq!(t("terminal", Widget::Library, "~/library"), "tree ~/library");
    }
}
