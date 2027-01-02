//! Designs and themes in the running Client (#18): switching, `t` for the next palette, the user's theme files
//! (re-read when they change), and the pickers, which preview as you move and put things back on Esc.

use crate::app::{App, Hit};
use crate::layout::{PaneId, Widget};
use crate::house;
use crate::theme::{self, Theme};
use crate::ui::{centered, popup, text, blank};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerKind {
    Design,
    Theme,
}

pub struct Picker {
    pub kind: PickerKind,
    /// id, name, what it is
    pub items: Vec<(String, String, String)>,
    pub sel: usize,
    /// what to go back to on Esc: design, theme id, layout and the saved layout's file
    before: Before,
    /// the Design of the user's deleted last while it's open, which Undo brings back (Q151); it goes with the picker
    pub(crate) undo: Option<Undelete>,
}

/// What the Design picker's Esc goes back to: design, theme id, layout and the saved layout's file.
type Before = (usize, String, crate::arrangement::Arrangement, crate::shown::Mark);

/// A Design of the user's just deleted, while its undo is offered (#80, owner Q151): its file, kept in memory only
/// (`shown::Deleted`), and the screen it was on.
pub struct Undelete {
    pub(crate) file: crate::shown::Deleted,
    /// the Theme and layout on screen as it was deleted (a ◂ ▸ swap isn't in its file)
    pub(crate) theme: String,
    pub(crate) layout: crate::arrangement::Arrangement,
    /// what the delete left on screen: Ctrl+K's undo (Ctrl+Z) brings it back only while that is still there
    pub(crate) left: Left,
    /// (the Design picker's) what Esc went back to before the delete, if it was the Design deleted
    pub(crate) before: Option<Before>,
}

/// The screen a delete left: its built-in Design, the Design of the user's on it (if any), Theme and layout.
#[derive(PartialEq)]
pub struct Left {
    pub(crate) design: usize,
    pub(crate) file: Option<String>,
    pub(crate) theme: String,
    pub(crate) layout: crate::arrangement::Arrangement,
}

/// Delete design's yes/no (#80): the Design on screen it asks about (its file and name), and the Design picker it was
/// asked from, which comes back once it's answered.
pub struct DeleteAsk {
    pub file: String,
    pub name: String,
    pub back: Option<Picker>,
}

/// The user's themes folder and what it held last time we looked.
pub struct ThemeDir {
    pub path: PathBuf,
    stamp: Option<(SystemTime, usize)>,
    polled: Instant,
}

impl ThemeDir {
    pub fn new(path: PathBuf) -> ThemeDir {
        ThemeDir { path, stamp: None, polled: Instant::now() }
    }
}

/// Newest change and number of files: a save, a new file or a deleted one all change it.
fn stamp(dir: &std::path::Path) -> Option<(SystemTime, usize)> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut newest = std::fs::metadata(dir).ok()?.modified().ok()?;
    let mut n = 0;
    for e in rd.flatten() {
        n += 1;
        if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
            newest = newest.max(t);
        }
    }
    Some((newest, n))
}

impl App {
    /// Switch design: its layout, its own palette (unless `theme` says otherwise), its Disk look.
    pub fn set_design(&mut self, d: usize) {
        // a divider held meanwhile is let go first, on the Design it moved (Q103)
        self.gesture_interrupted();
        self.shown.show_built_in(d);
        let d = self.shown.built_in();
        self.set_layout(d.layout_in(self.window));
        self.hole.look = d.look;
        self.focus_on(Widget::Home);
        self.theme = theme::builtin(d.themes[0]).expect("built in").into();
        self.want_widget_data();
    }

    /// Use theme `id` (built-in or the user's); false if there's no such theme.
    pub fn set_theme(&mut self, id: &str) -> bool {
        let t = self.user_themes.iter().find(|t| t.id == id).cloned().or_else(|| theme::builtin(id));
        match t {
            Some(t) => {
                self.theme = t.into();
                true
            }
            None => false,
        }
    }

    /// A built-in Design's own Panes follow the window: the compact ones in a small one (D102). Only while they are
    /// exactly as it made them: a Design of the user's, a swap by ◂ ▸ and a layout being arranged keep their Panes.
    pub(crate) fn fit_design(&mut self) {
        if self.shown.file().is_some() || self.arrange.is_on() {
            return;
        }
        let d = self.shown.built_in();
        let (fits, other) = if crate::design::small(self.window) { ((d.compact)(), (d.layout)()) } else { ((d.layout)(), (d.compact)()) };
        if self.layout == other {
            self.set_layout(fits);
            self.want_widget_data();
        }
    }

    /// `ui.design`, `ui.layout` and `ui.theme` from the config, if they differ from what's on screen.
    pub fn apply_ui(&mut self, ui: &singularity_config::Ui) {
        match crate::design::by_id(&ui.design) {
            Some(d) if d != self.shown.design() || self.theme.id.is_empty() => self.set_design(d),
            Some(_) => {}
            None => self.say(format!("config.toml: no design called {:?}", ui.design)),
        }
        let want = (!ui.layout.is_empty()).then_some(ui.layout.as_str());
        if want != self.shown.file() {
            match want {
                Some(id) => match self.shown.find(id).cloned() {
                    Some(s) => self.use_layout(&s),
                    None => self.say(format!("config.toml: no saved layout called {id:?} in layouts/")),
                },
                None => self.set_design(self.shown.design()),
            }
        }
        let theme = crate::design::theme_meant(&ui.design, &ui.theme);
        let want = if theme.is_empty() { self.shown.built_in().themes[0] } else { theme };
        if want != self.theme.id && !self.set_theme(want) {
            self.say(format!("config.toml: no theme called {want:?} (built-in, or a file in themes/)"));
        }
    }

    /// What config.toml says is on screen: the Design picked last.
    pub(crate) fn kept_ui(&self) -> crate::shown::Remembered {
        let ui = &self.config.ui;
        crate::shown::Remembered { design: ui.design.clone(), theme: ui.theme.clone(), layout: ui.layout.clone() }
    }

    /// Put on screen the Design `r` says, as config.toml would (a file that has gone: its built-in Design; no Theme:
    /// the Design's own, not the one in its file).
    pub(crate) fn show_kept(&mut self, r: &crate::shown::Remembered) {
        self.set_design(crate::design::by_id(&r.design).unwrap_or(0));
        if let Some(s) = self.shown.find(&r.layout).cloned() {
            self.use_layout(&s);
        }
        let theme = match crate::design::theme_meant(&r.design, &r.theme) {
            "" => self.shown.built_in().themes[0],
            t => t,
        }
        .to_string();
        self.set_theme(&theme);
    }

    /// Remember the design, theme and layout in config.toml (so they survive a restart).
    pub fn save_ui(&mut self) {
        // (while a New design… is built, the Design it began from: it is still the one you have)
        let now = self.shown.remembered(&self.theme.id, self.building_from().as_deref());
        self.shown.remember_shown(self.kept_ui(), &now);
        let crate::shown::Remembered { design, theme, layout } = now;
        self.config.ui.design = design.clone();
        self.config.ui.theme = theme.clone();
        self.config.ui.layout = layout.clone();
        if let Some(path) = self.config_path() {
            let set = |k: &str, v: &str| singularity_config::set(&path, singularity_config::DEFAULT_CONFIG, k, v.into());
            let r = set("ui.design", &design).and_then(|_| set("ui.theme", &theme)).and_then(|_| set("ui.layout", &layout));
            if let Err(e) = r {
                self.say(format!("Couldn't save to config.toml: {e}"));
            }
        }
    }

    /// `t`: the design's next palette, then the shared ones, then the user's themes, round again.
    pub fn next_variant(&mut self) {
        let mut ids: Vec<String> = self.shown.built_in().themes.iter().map(|s| s.to_string()).collect();
        ids.extend(theme::extra_ids().map(String::from));
        ids.extend(self.user_themes.iter().map(|t| t.id.clone()));
        if ids.len() < 2 {
            return self.say(format!("{} has one palette · Ctrl+K → Pick a theme for the others", self.shown.built_in().name));
        }
        let i = ids.iter().position(|id| *id == self.theme.id).map(|i| (i + 1) % ids.len()).unwrap_or(0);
        self.set_theme(&ids[i]);
        let name = self.theme.name.clone();
        self.save_ui();
        self.say(format!("Theme: {name}"));
    }

    /// Read the user's themes again if the folder changed (about once a second); a theme being edited applies live.
    pub fn poll_themes(&mut self, force: bool) {
        let Some(dir) = self.theme_dir.as_mut() else { return };
        if !force && dir.polled.elapsed().as_secs_f32() < 1.0 {
            return;
        }
        dir.polled = Instant::now();
        let now = stamp(&dir.path);
        if !force && now == dir.stamp {
            return;
        }
        dir.stamp = now;
        let (themes, problems) = theme::load_dir(&dir.path);
        self.user_themes = themes;
        if let Some(t) = self.user_themes.iter().find(|t| t.id == self.theme.id).cloned() {
            self.theme = t.into();
        }
        let items = theme_items(&self.user_themes);
        if let Some(p) = self.picker_mut().filter(|p| p.kind == PickerKind::Theme) {
            let sel = p.items.get(p.sel).map(|i| i.0.clone());
            p.items = items;
            p.sel = sel.and_then(|s| p.items.iter().position(|i| i.0 == s)).unwrap_or(p.sel.min(p.items.len() - 1));
        }
        if !problems.is_empty() {
            self.say(problems.join(" · "));
        }
    }

    /// Make the themes folder with an example the first time.
    pub fn init_theme_dir(&mut self, path: PathBuf) {
        if !path.exists() && std::fs::create_dir_all(&path).is_ok() {
            let _ = std::fs::write(path.join("_example.toml"), theme::EXAMPLE_THEME);
        }
        self.theme_dir = Some(ThemeDir::new(path));
        self.poll_themes(true);
    }

    pub fn open_picker(&mut self, kind: PickerKind) {
        self.poll_themes(true);
        self.reload_layouts();
        let items = match kind {
            // the built-in designs, then the user's saved layouts
            PickerKind::Design => self.shown.picker_items(),
            PickerKind::Theme => theme_items(&self.user_themes),
        };
        let current = match kind {
            PickerKind::Design => self.shown.picker_current(),
            PickerKind::Theme => self.theme.id.clone(),
        };
        let sel = items.iter().position(|(id, ..)| *id == current).unwrap_or(0);
        // (a delete from Ctrl+K is final once the Design picker opens: its Undo is for its own deletes)
        if kind == PickerKind::Design {
            self.undelete = None;
        }
        self.open_popup(crate::app::Popup::Picker(Picker { kind, items, sel, before: (self.shown.design(), self.theme.id.clone(), self.layout.clone(), self.shown.mark()), undo: None }));
    }

    /// Put saved layout `s` on screen (with the colours it was saved with, or its design's).
    pub fn use_layout(&mut self, s: &crate::layouts::Saved) {
        // a divider held meanwhile is let go first, on the Design it moved (Q103)
        self.gesture_interrupted();
        let d = crate::design::by_id(&s.design).unwrap_or(self.shown.design());
        if d != self.shown.design() {
            self.set_design(d);
        }
        // the colours it was saved with (a theme that has since gone keeps the design's own)
        let theme = crate::design::theme_meant(&s.design, s.theme.as_deref().unwrap_or(""));
        if !theme.is_empty() {
            self.set_theme(theme);
        }
        self.set_layout(s.arrangement());
        self.shown.open(s);
        self.focus_on(Widget::Home);
        self.want_widget_data();
    }

    /// Read the user's Designs again (what couldn't be read, the bar says).
    pub fn reload_layouts(&mut self) {
        if let Some(p) = self.shown.reload() {
            self.say(p);
        }
    }

    /// What a change to the Shown Design asks for, in its order: config.toml follows, the bar says it.
    pub(crate) fn shown_did(&mut self, o: crate::shown::Outcome) {
        for step in o.steps() {
            match step {
                crate::shown::Step::SaveUi => self.save_ui(),
                crate::shown::Step::Say(s) => self.say(s),
            }
        }
    }

    /// Save what's on screen under `name`; it shows up in the Design picker. False: another Design of the user's is
    /// called that, and it's left alone (the bar says so).
    pub fn save_layout(&mut self, name: &str) -> bool {
        let saved = self.shown.save_named(name, &self.layout, &self.theme.id);
        let ok = saved.is_ok();
        self.shown_did(saved.unwrap_or_else(|o| o));
        ok
    }

    /// Discard new design (Ctrl+D on its name prompt, or the palette's, owner Q78): the build is thrown away and the
    /// Design you had comes back, untouched; the bar says so.
    pub fn discard_new_design(&mut self) {
        if !self.building() {
            return;
        }
        if self.naming().is_some() {
            self.take_naming();
        }
        self.cancel_new_design();
        self.say("New design discarded".to_string());
    }

    /// Typing a name: for "Save design as…" (#19) or a new playlist (#51).
    pub fn naming_key(&mut self, k: KeyEvent) {
        let Some(purpose) = self.naming().map(|n| n.purpose) else { return };
        let max = if matches!(purpose, crate::app::NameFor::Layout | crate::app::NameFor::Fork | crate::app::NameFor::NewDesign) { 40 } else { 100 };
        // the changes Done's prompt names can still be undone (or, undone, redone) from it
        if purpose == crate::app::NameFor::Fork && k.modifiers.contains(KeyModifiers::CONTROL) {
            match self.keymap.action(k) {
                Some(crate::app::Action::UndoLayout) if !k.modifiers.contains(KeyModifiers::SHIFT) => return self.undo_layout(),
                Some(crate::app::Action::UndoLayout | crate::app::Action::RedoLayout) => return self.redo_layout(),
                _ => {}
            }
        }
        // a New design… thrown away (owner, after #42): the Design that was on screen comes back, untouched
        if purpose == crate::app::NameFor::NewDesign && k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('d' | 'D')) {
            return self.discard_new_design();
        }
        match k.code {
            KeyCode::Esc => {
                // the first edit of a built-in Design, left unnamed: kept as its one "(edited)" Design
                if self.take_naming().is_some_and(|n| n.purpose == crate::app::NameFor::Fork) {
                    self.keep_edited();
                }
            }
            KeyCode::Enter => {
                let Some(n) = self.take_naming() else { return };
                match n.purpose {
                    // never over another Design of the user's: the prompt stays
                    crate::app::NameFor::Layout => {
                        if !n.text.trim().is_empty() && !self.save_layout(&n.text) {
                            self.open_popup(crate::app::Popup::Naming(n));
                        }
                    }
                    crate::app::NameFor::Fork if n.text.trim().is_empty() => self.keep_edited(),
                    // never over another Design of the user's
                    crate::app::NameFor::Fork => match self.shown.name_edit(&n.text, &self.layout, &self.theme.id) {
                        Ok(o) => self.shown_did(o),
                        Err(o) => {
                            self.shown_did(o);
                            self.open_popup(crate::app::Popup::Naming(n));
                        }
                    },
                    crate::app::NameFor::NewPlaylist => {
                        if !self.create_playlist(&n.text) {
                            self.open_popup(crate::app::Popup::Naming(n));
                        }
                    }
                    // a New design… (#42): never over a Design of the user's, nor where a built-in Design's unnamed
                    // "(edited)" copy goes (that would later be written over it); a name that can't be saved (one that
                    // makes no file name) keeps the prompt, saying why
                    crate::app::NameFor::NewDesign => {
                        if !self.save_new_design(&n.text) {
                            self.open_popup(crate::app::Popup::Naming(n));
                        }
                    }
                }
            }
            KeyCode::Backspace => {
                if let Some(n) = self.naming_mut() {
                    n.text.pop();
                }
            }
            KeyCode::Char(c) if crate::keymap::types(k) => {
                if let Some(n) = self.naming_mut().filter(|n| n.text.chars().count() < max) {
                    n.text.push(c);
                }
            }
            _ => {}
        }
    }

    /// Swap the Widget in Pane `id` for the next one in its group (the Pane, and the focus on it, stay). False if
    /// that Pane's Widget can't swap.
    pub fn swap_widget(&mut self, id: PaneId, dir: i32) -> bool {
        let Some(from) = self.layout.widget_in(id) else { return false };
        // (not one waiting in the Tray: ◂ ▸ aren't an edit, and would take it out unrecorded)
        let mut taken = self.layout.widgets();
        taken.extend(self.layout.tray());
        let Some(to) = crate::layouts::next(from, &taken, dir) else { return false };
        // a divider held meanwhile is let go first: the swap isn't part of its move (Q103)
        self.gesture_interrupted();
        match self.layout.replace(id, to) {
            Ok(a) => self.layout = a,
            Err(_) => return false,
        }
        self.want_widget_data();
        true
    }

    /// Show item `i` (the preview).
    pub fn picker_select(&mut self, i: usize) {
        let Some(p) = self.picker_mut() else { return };
        p.sel = i.min(p.items.len().saturating_sub(1));
        let (kind, id) = (p.kind, p.items[p.sel].0.clone());
        match kind {
            PickerKind::Design => {
                if let Some(l) = id.strip_prefix("layout:") {
                    if let Some(s) = self.shown.find(l).cloned() {
                        self.use_layout(&s);
                    }
                } else if let Some(d) = crate::design::by_id(&id).filter(|d| *d != self.shown.design() || self.shown.file().is_some()) {
                    self.set_design(d);
                }
            }
            PickerKind::Theme => {
                self.set_theme(&id);
            }
        }
    }

    /// Enter: keep what's shown.
    pub fn picker_keep(&mut self) {
        if let Some(p) = self.take_picker() {
            // another Design: the layout undo history was the last one's
            if p.before.0 != self.shown.design() || p.before.2 != self.layout || p.before.3.file() != self.shown.file() {
                self.arrange.forget_history();
            }
            self.save_ui();
        }
    }

    /// Esc: put back what was there.
    pub fn picker_cancel(&mut self) {
        let Some(p) = self.take_picker() else { return };
        if p.before.0 != self.shown.design() {
            self.set_design(p.before.0);
        }
        self.set_theme(&p.before.1);
        self.set_layout(p.before.2);
        self.shown.resume(p.before.3);
        self.want_widget_data();
        // (a Design deleted meanwhile wrote config.toml: it follows back)
        let r = self.shown.remembered(&self.theme.id, self.building_from().as_deref());
        if (&r.design, &r.theme, &r.layout) != (&self.config.ui.design, &self.config.ui.theme, &self.config.ui.layout) {
            self.save_ui();
        }
    }

    /// Ctrl+K → Delete design… (or its key, `reset_layout`'s too): a Design of the user's is deleted at once, and
    /// Ctrl+Z brings it back while the screen still shows what the delete left (Q151, `App::undo_layout`); an
    /// "(edited)" copy is asked about first. A built-in Design has nothing to delete.
    pub fn ask_delete_design(&mut self) {
        if self.shown.file().is_none() {
            return self.say(format!("{} is built in: nothing to delete", self.shown.built_in().name));
        }
        if self.shown.on_edited_copy() {
            return self.ask_delete(None);
        }
        let key = self.keymap.label(crate::app::Action::UndoLayout);
        if let Some(u) = self.delete_design(true, Some(key.as_str()).filter(|k| !k.is_empty())) {
            self.undelete = Some(u);
        }
    }

    /// The Design picker's delete key on a Design of the user's (the one on screen): deleted at once, and the picker
    /// stays, without it and on the Design now on screen, offering Undo until it closes (Q151).
    fn picker_delete(&mut self) {
        let Some(mut p) = self.take_picker() else { return };
        let Some(file) = self.shown.file().map(str::to_string) else { return self.open_popup(crate::app::Popup::Picker(p)) };
        // the undo history is the Design the picker opened on: it goes only if that's the one deleted
        let opened_on = p.before.3.file() == Some(file.as_str());
        if let Some(mut u) = self.delete_design(opened_on, None) {
            u.before = self.picker_after_delete(&mut p, &file);
            p.undo = Some(u);
        }
        self.open_popup(crate::app::Popup::Picker(p));
    }

    /// The picker after Design `file` was deleted: its rows without it, on the Design now on screen; Esc can't go back
    /// to a Design that's gone, so it keeps the one now on screen (what it went back to before, if so).
    fn picker_after_delete(&self, p: &mut Picker, file: &str) -> Option<Before> {
        self.picker_on_shown(p);
        (p.before.3.file() == Some(file)).then(|| std::mem::replace(&mut p.before, (self.shown.design(), self.theme.id.clone(), self.layout.clone(), self.shown.mark())))
    }

    /// The picker's rows read again, highlighting the Design on screen.
    fn picker_on_shown(&self, p: &mut Picker) {
        p.items = self.shown.picker_items();
        let cur = self.shown.picker_current();
        p.sel = p.items.iter().position(|i| i.0 == cur).unwrap_or(0);
    }

    /// The picker's Undo (`u`, or a click on it): the Design deleted last comes back as it was, on screen and
    /// highlighted in its place, and Esc goes back to what it did before the delete.
    pub fn picker_undo(&mut self) {
        let Some(mut p) = self.take_picker() else { return };
        if let Some(mut u) = p.undo.take() {
            let before = u.before.take();
            match self.undelete(u) {
                Ok(()) => {
                    self.picker_on_shown(&mut p);
                    if let Some(b) = before {
                        p.before = b;
                    }
                }
                // (still offered, to try again)
                Err(mut u) => {
                    u.before = before;
                    p.undo = Some(*u);
                }
            }
        }
        self.open_popup(crate::app::Popup::Picker(p));
    }

    /// Put a deleted Design of the user's back (its file, and the screen it was on). Err: it couldn't be (the bar says
    /// why), and it is handed back, to try again.
    pub(crate) fn undelete(&mut self, u: Undelete) -> Result<(), Box<Undelete>> {
        match self.shown.undelete(&u.file) {
            Err(o) => {
                self.shown_did(o);
                Err(Box::new(u))
            }
            Ok(o) => {
                self.use_layout(&u.file.saved);
                self.set_theme(&u.theme);
                self.set_layout(u.layout);
                self.shown_did(o);
                Ok(())
            }
        }
    }

    /// The yes/no for the Design on screen; `back`, the Design picker it was asked from.
    fn ask_delete(&mut self, back: Option<Picker>) {
        let Some(file) = self.shown.file().map(str::to_string) else { return };
        let name = self.shown.find(&file).map_or(file.clone(), |s| s.name.clone());
        self.open_popup(crate::app::Popup::DeleteDesign(DeleteAsk { file, name, back }));
    }

    pub fn delete_ask_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => self.delete_answer(true),
            KeyCode::Char('n' | 'N' | 'q') | KeyCode::Esc => self.delete_answer(false),
            _ => {}
        }
    }

    /// Delete design answered: yes deletes it (`App::delete_design`). Asked from the Design picker, the picker comes
    /// back, without it and on the Design now on screen.
    pub fn delete_answer(&mut self, yes: bool) {
        let Some(ask) = self.take_delete_ask() else { return };
        // (still the Design on screen: nothing else can change it while it asks)
        let yes = yes && self.shown.file() == Some(ask.file.as_str());
        // the undo history is the Design the picker opened on: it goes only if that's the one deleted
        let opened_on = ask.back.as_ref().is_none_or(|p| p.before.3.file() == Some(ask.file.as_str()));
        if yes {
            // (only an "(edited)" copy is asked about: nothing to undo here but the layout undo it has always had)
            let _ = self.delete_design(opened_on, None);
        }
        let Some(mut p) = ask.back else { return };
        if yes && self.shown.file().is_none() {
            // (another delete: the one before can't be undone any more)
            p.undo = None;
            let _ = self.picker_after_delete(&mut p, &ask.file);
        }
        self.open_popup(crate::app::Popup::Picker(p));
    }

    /// Whether the picker's highlighted row is a Design of the user's (the one on screen: the picker previews it).
    fn picker_on_own(&self) -> bool {
        self.picker().is_some_and(|p| p.kind == PickerKind::Design && p.items.get(p.sel).is_some_and(|i| i.0 == self.shown.picker_current()))
            && self.shown.file().is_some()
    }

    pub fn picker_key(&mut self, k: KeyEvent) {
        let Some(p) = self.picker() else { return };
        let (sel, n, undo) = (p.sel, p.items.len(), p.undo.is_some());
        match k.code {
            KeyCode::Up => self.picker_select(sel.saturating_sub(1)),
            KeyCode::Down => self.picker_select((sel + 1).min(n.saturating_sub(1))),
            KeyCode::Home => self.picker_select(0),
            KeyCode::End => self.picker_select(n.saturating_sub(1)),
            KeyCode::Enter => self.picker_keep(),
            KeyCode::Esc | KeyCode::Char('q') => self.picker_cancel(),
            // (a Mac's delete key is Backspace) a built-in Design has none; an "(edited)" copy is asked about first
            KeyCode::Delete | KeyCode::Backspace if self.picker_on_own() && self.shown.on_edited_copy() => {
                let p = self.take_picker();
                self.ask_delete(p);
            }
            KeyCode::Delete | KeyCode::Backspace if self.picker_on_own() => self.picker_delete(),
            KeyCode::Char('u') if undo && !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => self.picker_undo(),
            _ => {}
        }
    }
}

fn theme_items(user: &[Theme]) -> Vec<(String, String, String)> {
    let mut v: Vec<(String, String, String)> = theme::builtin_ids().into_iter().map(|id| {
        let t = theme::builtin(id).expect("built in");
        (t.id, t.name, "built in".to_string())
    }).collect();
    v.extend(user.iter().map(|t| (t.id.clone(), t.name.clone(), format!("themes/{}.toml", t.id))));
    v
}

pub fn picker_rect(area: Rect, p: &Picker) -> Rect {
    // (one more line while it offers Undo)
    centered(area, 64, p.items.len() as u16 + 5 + p.undo.is_some() as u16)
}

/// The picker: the list, a swatch of the theme on screen, and how to keep or undo it.
pub fn draw_picker(buf: &mut Buffer, area: Rect, app: &mut App, th: &Theme) {
    let Some(p) = app.picker() else { return };
    let r = picker_rect(area, p);
    let title = match p.kind {
        PickerKind::Design => "Design",
        PickerKind::Theme => "Theme",
    };
    let inner = popup(buf, r, th, title);
    let items = p.items.clone();
    let sel = p.sel;
    let undo = p.undo.as_ref().map(|u| u.file.saved.name.clone());
    // a long list scrolls with the selection
    let rows = inner.height.saturating_sub(2 + undo.is_some() as u16).max(1) as usize;
    let first = crate::scroll::window(sel, rows, items.len());
    for (i, (_, name, what)) in items.iter().enumerate().skip(first).take(rows) {
        let y = inner.y + (i - first) as u16;
        let bg = if i == sel { th.selection.color() } else { th.bg.color() };
        blank(buf, inner.x, y, inner.width, th.base().bg(bg));
        text(buf, inner.x + 1, y, 2, if i == sel { "›" } else { " " }, th.s(th.accent).bg(bg));
        text(buf, inner.x + 3, y, 26, name, (if i == sel { th.title() } else { th.s(th.fg) }).bg(bg));
        text(buf, inner.x + 30, y, inner.width.saturating_sub(31), what, th.s(th.dim).bg(bg));
        app.hit(Rect::new(inner.x, y, inner.width, 1), Hit::PickerItem(i));
    }
    // the colours on screen, as a swatch
    let y = inner.bottom().saturating_sub(2);
    let mut x = inner.x + 1;
    for c in [th.fg, th.dim, th.accent, th.accent2, th.border_focus].into_iter().chain(th.ramp.iter().copied()) {
        text(buf, x, y, 2, "██", th.s(c));
        x += 2;
    }
    // the Design deleted last, above the swatch, and its Undo (a click too)
    // (the whole line is the Undo: a click just beside it mustn't close the picker, making the delete final)
    if let Some(name) = undo {
        let (y, w) = (inner.bottom().saturating_sub(3), inner.width.saturating_sub(2));
        // a long name is cut short (…) so its hint always fits: the key before the action, as the hints show it (Q159)
        let room = (w as usize).saturating_sub(UnicodeWidthStr::width("Deleted \"\" · u Undo"));
        let said = format!("Deleted \"{}\" · ", house::clip(&name, room as u16));
        let n = (UnicodeWidthStr::width(said.as_str()) as u16).min(w);
        text(buf, inner.x + 1, y, w, &said, th.s(th.dim));
        text(buf, inner.x + 1 + n, y, w - n, "u Undo", th.s(th.accent));
        app.hit(Rect::new(inner.x, y, inner.width, 1), Hit::PickerUndo);
    }
    let hint = if app.picker_on_own() { format!("↑↓ preview · Enter keep · Esc put back · {} delete", crate::keymap::DELETE_KEY) } else { "↑↓ preview · Enter keep · Esc put back".to_string() };
    text(buf, inner.x + 1, inner.bottom().saturating_sub(1), inner.width.saturating_sub(2), &hint, th.s(th.dim));
}

pub fn delete_ask_rect(area: Rect) -> Rect {
    centered(area, 64, 4)
}

/// Delete design's yes/no: which Design, and the two answers (each a click too).
pub fn draw_delete_ask(buf: &mut Buffer, area: Rect, app: &mut App, th: &Theme) {
    let Some(name) = app.delete_ask().map(|d| d.name.clone()) else { return };
    let inner = popup(buf, delete_ask_rect(area), th, "Delete design");
    let w = inner.width.saturating_sub(2);
    text(buf, inner.x + 1, inner.y, w, &format!("Delete “{name}”?"), th.title());
    let (yes, no) = ("y / Enter delete", "n / Esc keep");
    let y = inner.y + 1;
    let mut x = inner.x + 1;
    for (i, s) in [yes, " · ", no].into_iter().enumerate() {
        let n = s.chars().count() as u16;
        text(buf, x, y, inner.right().saturating_sub(x + 1), s, th.s(th.dim));
        if i != 1 {
            app.hit(Rect::new(x, y, n.min(inner.right().saturating_sub(x)), 1), Hit::DeleteAnswer(i == 0));
        }
        x += n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::DESIGNS;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyModifiers;
    use ratatui::style::Color;
    use std::collections::HashSet;

    fn render(app: &mut App) -> ratatui::buffer::Buffer {
        let mut t = Terminal::new(TestBackend::new(160, 48)).unwrap();
        t.draw(|f| crate::ui::frame(f, app)).unwrap();
        t.backend().buffer().clone()
    }

    fn screen(b: &ratatui::buffer::Buffer) -> String {
        (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    fn key(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn with_dirs() -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), crate::design::config_of_singularity()).unwrap();
        let mut app = App::new(None);
        app.load_config_from(dir.path().join("config.toml"), dir.path().join("keys.toml"));
        (app, dir)
    }

    #[test]
    fn every_design_draws_all_its_panes() {
        let mut app = App::new(None);
        for (d, _) in DESIGNS.iter().enumerate() {
            app.set_design(d);
            app.meters.push(singularity_proto::SpectrumFrame { bands: vec![120; 64], level: 150, vu: [150, 150], beat: false, out_level: 150, out_vu: [150, 150], out_bands: [120; 3] });
            let s = screen(&render(&mut app));
            for (p, _) in app.layout.compute(Rect::new(0, 1, 160, 43)).panes {
                let w = p.widget.unwrap();
                // most Panes are titled after their Widget
                let title = crate::design::title(d, w, crate::widget_catalogue::facts(w).title);
                // (the main Pane is titled after what it shows: "home" here)
                // (cut in a narrow Pane)
                let title: String = title.chars().take(8).collect();
                assert!(s.contains(&title), "{}: no {title:?} Pane\n{s}", DESIGNS[d].id);
            }
        }
    }

    /// Colours a theme sets directly.
    fn tokens(t: &Theme) -> HashSet<Color> {
        [t.fg, t.dim, t.accent, t.accent2, t.border, t.border_focus, t.selection].into_iter().chain(t.ramp.iter().copied()).chain(t.boxes.iter().copied()).map(|c| c.color()).collect()
    }

    #[test]
    fn a_palette_switch_recolours_everything() {
        let mut app = App::new(None);
        app.set_design(crate::design::by_id("cockpit").unwrap());
        app.set_theme("cockpit-btop");
        app.meters.push(singularity_proto::SpectrumFrame { bands: vec![200; 64], level: 200, vu: [200, 200], beat: false, out_level: 200, out_vu: [200, 200], out_bands: [200; 3] });
        let btop = tokens(&app.theme);
        let before = render(&mut app);
        let used = (0..48).flat_map(|y| (0..160).map(move |x| (x, y))).filter(|&(x, y)| btop.contains(&before[(x, y)].fg)).count();
        assert!(used > 500, "btop's colours are on screen to begin with ({used} cells)");
        key(&mut app, KeyCode::Char('t'));
        assert_eq!(app.theme.id, "cockpit-ice");
        let ice = tokens(&app.theme);
        let b = render(&mut app);
        let stale: Vec<(u16, u16)> = (0..48).flat_map(|y| (0..160).map(move |x| (x, y))).filter(|&(x, y)| {
            let c = &b[(x, y)];
            [c.fg, c.bg].iter().any(|col| btop.contains(col) && !ice.contains(col))
        }).collect();
        assert!(stale.is_empty(), "cells still in btop colours: {:?}", &stale[..stale.len().min(10)]);
    }

    #[test]
    fn the_picker_previews_puts_back_and_keeps() {
        let (mut app, dir) = with_dirs();
        app.run(crate::app::Action::PickDesign);
        key(&mut app, KeyCode::Down);
        assert_eq!(DESIGNS[app.shown.design()].id, "cockpit", "previewed at once");
        assert!(app.layout.has(Widget::PatchBay));
        key(&mut app, KeyCode::Esc);
        assert_eq!((DESIGNS[app.shown.design()].id, app.theme.id.as_str()), ("singularity", "singularity"), "Esc puts it back");
        app.run(crate::app::Action::PickDesign);
        for _ in 2..DESIGNS.len() {
            key(&mut app, KeyCode::Down);
        }
        key(&mut app, KeyCode::Enter);
        assert_eq!(DESIGNS[app.shown.design()].id, "classic");
        let cfg = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        assert!(cfg.contains("design = \"classic\"") && cfg.contains("# the design:"), "kept in config.toml, comments too:\n{cfg}");
        // a restart reads it back
        let mut again = App::new(None);
        again.load_config_from(dir.path().join("config.toml"), dir.path().join("keys.toml"));
        assert_eq!((DESIGNS[again.shown.design()].id, again.theme.id.as_str()), ("classic", "classic"));
    }

    fn at(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| crate::ui::frame(f, app)).unwrap();
        screen(t.backend().buffer())
    }

    /// D102: Event Horizon was a Design; a config.toml that names it opens Singularity in its colours.
    #[test]
    fn a_config_that_names_event_horizon_opens_singularity_in_its_colours() {
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("config.toml");
        let open = |text: &str| {
            std::fs::write(&conf, text).unwrap();
            let mut app = App::new(None);
            app.load_config_from(conf.clone(), dir.path().join("keys.toml"));
            app
        };
        let mut app = open("schema = 8\n[ui]\ndesign = \"event-horizon\" # mine\n");
        assert_eq!((app.shown.built_in().id, app.theme.id.as_str()), ("singularity", "event-horizon"));
        assert!(app.toast.is_none(), "{:?}", app.toast);
        // what is written from now on says it the new way, and opens the same
        app.save_ui();
        let text = std::fs::read_to_string(&conf).unwrap();
        assert!(text.contains("design = \"singularity\" # mine") && text.contains("theme = \"event-horizon\""), "{text}");
        let app = open(&text);
        assert_eq!((app.shown.built_in().id, app.theme.id.as_str()), ("singularity", "event-horizon"));
        // a Theme picked on top of it stays the one shown
        let app = open("schema = 8\n[ui]\ndesign = \"event-horizon\"\ntheme = \"ember\"\n");
        assert_eq!((app.shown.built_in().id, app.theme.id.as_str()), ("singularity", "ember"));
        // the other names from before, and a file that names none
        for (name, theme) in [("singularity", "singularity"), ("classic", "classic"), ("cockpit", "cockpit"), ("terminal", "terminal-green"), ("karaoke", "neon")] {
            let app = open(&format!("schema = 6\n[ui]\ndesign = \"{name}\"\n"));
            assert_eq!((app.shown.built_in().id, app.theme.id.as_str()), (name, theme));
        }
        assert_eq!(open("schema = 8\n").shown.built_in().id, "singularity");
        let app = open("schema = 6\n[ui]\ndesign = \"cockpit\"\ntheme = \"cockpit-btop\"\n");
        assert_eq!(app.theme.id, "cockpit-btop");
    }

    /// Designs saved before D102 (Event Horizon's own among them) open with their Panes and colours, at every size.
    #[test]
    fn designs_saved_before_open_with_their_panes_and_colours() {
        let dir = tempfile::tempdir().unwrap();
        let layouts = dir.path().join("layouts");
        let (horizon, eight) = (crate::layout::Node::event_horizon(), crate::layout::Node::eight_panes());
        crate::layouts::write(&layouts, "mine", "Mine", "event-horizon", "", &horizon.clone().into(), false).unwrap();
        crate::layouts::write(&layouts, "event-horizon-edited", "Event Horizon (edited)", "event-horizon", "event-horizon", &horizon.clone().into(), true).unwrap();
        crate::layouts::write(&layouts, "work", "Work", "cockpit", "cockpit-btop", &eight.clone().into(), false).unwrap();
        for (id, design, theme, tree) in [("mine", "singularity", "event-horizon", &horizon), ("event-horizon-edited", "singularity", "event-horizon", &horizon), ("work", "cockpit", "cockpit-btop", &eight)] {
            // from config.toml, as it was written then
            let was = if design == "cockpit" { "cockpit" } else { "event-horizon" };
            let t = if id == "work" { theme } else { "" };
            std::fs::write(dir.path().join("config.toml"), format!("schema = 8\n[ui]\ndesign = \"{was}\"\ntheme = \"{t}\"\nlayout = \"{id}\"\n")).unwrap();
            let mut app = App::new(None);
            app.load_config_from(dir.path().join("config.toml"), dir.path().join("keys.toml"));
            let shown = |app: &App| (app.shown.file().map(String::from), app.shown.built_in().id, app.theme.id.clone());
            assert_eq!(shown(&app), (Some(id.to_string()), design, theme.to_string()));
            for (w, h) in [(160, 48), (80, 24)] {
                at(&mut app, w, h);
                assert_eq!(app.layout, *tree, "{id} keeps its Panes at {w}x{h}");
            }
            // and from the picker
            let mut app = App::new(None);
            app.set_design(crate::design::by_id("classic").unwrap());
            let s = crate::layouts::load_dir(&layouts).0.into_iter().find(|s| s.id == id).unwrap();
            app.use_layout(&s);
            assert_eq!(shown(&app), (Some(id.to_string()), design, theme.to_string()));
        }
    }

    #[test]
    fn a_small_window_gets_a_designs_compact_layout_and_a_bigger_one_its_full_one() {
        for (d, design) in DESIGNS.iter().enumerate() {
            let mut app = App::new(None);
            app.set_design(d);
            for (w, h, small) in [(160, 48, false), (95, 48, true), (96, 28, false), (160, 27, true), (80, 24, true), (200, 50, false)] {
                at(&mut app, w, h);
                let want = if small { (design.compact)() } else { (design.layout)() };
                assert_eq!(app.layout, want, "{} at {w}x{h}", design.id);
                assert_eq!(app.shown.file(), None, "following the window is no edit");
            }
            // picked in a small window: compact at once
            at(&mut app, 80, 24);
            app.set_design(d);
            assert_eq!(app.layout, (design.compact)());
        }
        // Panes of the user's own stay, whatever the size
        let (mut app, _dir) = with_dirs();
        at(&mut app, 160, 48);
        app.focus_on(Widget::Fft);
        key(&mut app, KeyCode::Char('v'));
        let mine = app.layout.clone();
        at(&mut app, 80, 24);
        assert_eq!(app.layout, mine);
    }

    #[test]
    fn a_compact_pane_keeps_the_border_colour_it_has_in_the_full_layout() {
        let mut app = App::new(None);
        app.set_design(crate::design::by_id("golden-hour").unwrap());
        let hues = |app: &App| app.plan().panes.iter().map(|p| (p.pane.widget.unwrap(), app.theme.pane_border(p.hue))).collect::<Vec<_>>();
        at(&mut app, 160, 48);
        let full = hues(&app);
        at(&mut app, 80, 24);
        let small = hues(&app);
        assert!(small.len() < full.len() && small.iter().all(|p| full.contains(p)), "{small:?} of {full:?}");
    }

    #[test]
    fn each_design_has_its_osc_look_until_one_is_picked() {
        let (mut app, _dir) = with_dirs();
        for (d, design) in DESIGNS.iter().enumerate() {
            app.set_design(d);
            assert_eq!(app.osc_look_now(), design.osc);
        }
        app.set_design(crate::design::by_id("cockpit").unwrap());
        app.osc_next_look();
        let picked = app.osc_look_now();
        assert_eq!(picked, DESIGNS[app.shown.design()].osc.next());
        for d in 0..DESIGNS.len() {
            app.set_design(d);
            assert_eq!(app.osc_look_now(), picked, "one picked holds in every Design");
        }
    }

    #[test]
    fn a_new_theme_file_shows_up_in_the_open_picker() {
        let (mut app, dir) = with_dirs();
        let themes = dir.path().join("themes");
        assert!(themes.join("_example.toml").exists(), "an example to start from");
        assert!(app.user_themes.is_empty(), "but not one of the themes");
        app.run(crate::app::Action::PickTheme);
        let n = app.picker().unwrap().items.len();
        std::fs::write(themes.join("dusk.toml"), "name = \"Dusk\"\nbase = \"event-horizon\"\n[colors]\naccent = \"#ff8800\"\n").unwrap();
        app.theme_dir.as_mut().unwrap().polled -= std::time::Duration::from_secs(2);
        app.tick();
        let items = &app.picker().unwrap().items;
        assert_eq!(items.len(), n + 1);
        let i = items.iter().position(|(id, ..)| id == "dusk").unwrap();
        app.picker_select(i);
        assert_eq!(app.theme.accent, crate::theme::Rgb::hex(0xff8800));
        let s = screen(&render(&mut app));
        assert!(s.contains("Dusk") && s.contains("themes/dusk.toml"), "{s}");
    }

    #[test]
    fn slots_swap_with_v_or_a_click_and_never_show_a_widget_twice() {
        let mut app = App::new(None);
        app.set_layout(crate::layout::Node::eight_panes());
        app.focus_on(Widget::Fft);
        key(&mut app, KeyCode::Char('v'));
        let slots = app.layout.widgets();
        assert!(slots.contains(&Widget::Levels) && !slots.contains(&Widget::Fft), "{slots:?}");
        assert_eq!(app.focused(), Some(Widget::Levels), "focus follows the Widget");
        // click the ▸ of the loudness Pane: levels is taken, so scope
        render(&mut app);
        let r = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Swap(p, 1) if Some(*p) == app.layout.pane_of(Widget::Loudness)).then_some(*r)).expect("a ◂ ▸ on loudness");
        app.mouse(ratatui::crossterm::event::MouseEvent { kind: ratatui::crossterm::event::MouseEventKind::Down(ratatui::crossterm::event::MouseButton::Left), column: r.x, row: r.y, modifiers: KeyModifiers::NONE });
        assert!(app.layout.has(Widget::Scope));
        // the well has no Widgets to swap: v changes its Disk look
        app.focus_on(Widget::Well);
        let look = app.hole.look;
        key(&mut app, KeyCode::Char('v'));
        assert_ne!(app.hole.look, look);
    }

    /// The owner clicked ▸ over and over and the Pane went back and forth between two Widgets: the queue has no ×, so
    /// its ◂ ▸ sat three cells further right and the click landed on ◂. They stay put now.
    #[test]
    fn the_swap_arrows_stay_put_whatever_the_widget() {
        let mut app = App::new(None);
        let arrows = |app: &mut App, pane: PaneId| {
            render(app);
            app.all_hits().iter().filter(|(_, h)| matches!(h, Hit::Swap(p, _) if *p == pane)).map(|(r, _)| r.x).collect::<Vec<_>>()
        };
        let slot = app.layout.widgets().into_iter().find(|s| matches!(s, Widget::Stream | Widget::Listening)).expect("a swappable side Pane");
        let pane = app.layout.pane_of(slot).unwrap();
        let before = arrows(&mut app, pane);
        assert_eq!(before.len(), 2);
        // put the queue there (no × on it) and the queue's own Pane gets this one's Widget
        app.layout = app.layout.replace(app.layout.pane_of(Widget::Queue).unwrap(), Widget::Marquee).unwrap();
        app.layout = app.layout.replace(pane, Widget::Queue).unwrap();
        assert_eq!(app.layout.pane_of(Widget::Queue), Some(pane));
        assert_eq!(arrows(&mut app, pane), before, "the ◂ ▸ moved");
    }

    /// Ctrl+K → "Save design as…", `name` typed over what the prompt has, Enter.
    fn save_as(app: &mut App, name: &str) {
        if app.naming().is_none() {
            app.run(crate::app::Action::SaveLayout);
        }
        while !app.naming().unwrap().text.is_empty() {
            key(app, KeyCode::Backspace);
        }
        for c in name.chars() {
            key(app, KeyCode::Char(c));
        }
        key(app, KeyCode::Enter);
    }

    #[test]
    fn save_design_as_never_replaces_another_saved_design() {
        let (mut app, dir) = with_dirs();
        let night = || std::fs::read_to_string(dir.path().join("layouts/night.toml")).unwrap();
        save_as(&mut app, "Night");
        let was = night();
        app.set_design(2);
        save_as(&mut app, "Work");
        // (another spelling, the same file)
        for name in ["Night", "night!"] {
            save_as(&mut app, name);
            assert_eq!(night(), was, "{name} replaced it");
            assert!(app.naming().is_some_and(|n| n.text == name), "the prompt stays, to change the name");
            assert!(app.toast.as_ref().is_some_and(|t| t.0.starts_with("There is already a design called")), "{:?}", app.toast);
        }
        assert_eq!(app.shown.file(), Some("work"), "still the one on screen");
        // a free name goes through from the same prompt
        save_as(&mut app, "Night 2");
        assert!(app.naming().is_none() && app.shown.file() == Some("night-2"));
        // the Design on screen may be saved under its own name
        app.set_theme("ember");
        save_as(&mut app, "Night 2");
        assert!(app.naming().is_none());
        assert!(std::fs::read_to_string(dir.path().join("layouts/night-2.toml")).unwrap().contains("theme = \"ember\""));
        assert_eq!(night(), was);
    }

    #[test]
    fn a_saved_layout_survives_a_restart_and_esc_puts_a_dragged_one_back() {
        let (mut app, dir) = with_dirs();
        let area = Rect::new(0, 1, 160, 43);
        let d = app.layout.compute(area).dividers[0].clone();
        app.layout = app.layout.move_line(&d, 41, area);
        app.swap_widget(app.layout.pane_of(Widget::Fft).unwrap(), 1);
        let mine = app.layout.clone();
        app.run(crate::app::Action::SaveLayout);
        for c in "Wide library".chars() {
            key(&mut app, KeyCode::Char(c));
        }
        key(&mut app, KeyCode::Enter);
        assert!(dir.path().join("layouts/wide-library.toml").exists());
        assert_eq!(app.shown.file(), Some("wide-library"));
        // a restart
        let mut again = App::new(None);
        again.load_config_from(dir.path().join("config.toml"), dir.path().join("keys.toml"));
        assert_eq!(again.layout, mine, "identical after a restart");
        assert_eq!(again.layout.compute(area), mine.compute(area));
        // in the picker, after the built-in designs
        again.run(crate::app::Action::PickDesign);
        let items = &again.picker().unwrap().items;
        assert_eq!(items.last().unwrap().1, "Wide library");
        assert_eq!(again.picker().unwrap().sel, items.len() - 1, "the one in use is selected");
        key(&mut again, KeyCode::Home);
        assert_eq!(again.layout, crate::layout::Node::golden_hour());
        key(&mut again, KeyCode::Esc);
        assert_eq!(again.layout, mine, "Esc puts the saved layout back");
    }

    #[test]
    fn a_saved_design_keeps_its_colours() {
        let (mut app, dir) = with_dirs();
        app.set_theme("terminal-amber");
        app.run(crate::app::Action::SaveLayout);
        for c in "Warm".chars() {
            key(&mut app, KeyCode::Char(c));
        }
        key(&mut app, KeyCode::Enter);
        let text = std::fs::read_to_string(dir.path().join("layouts/warm.toml")).unwrap();
        assert!(text.contains("theme = \"terminal-amber\""), "{text}");
        // somewhere else, then pick it: the preview already has its colours
        let mut again = App::new(None);
        again.load_config_from(dir.path().join("config.toml"), dir.path().join("keys.toml"));
        again.set_design(crate::design::by_id("classic").unwrap());
        assert_eq!(again.theme.id, "classic");
        again.run(crate::app::Action::PickDesign);
        key(&mut again, KeyCode::End);
        assert_eq!(again.theme.id, "terminal-amber", "live preview");
        key(&mut again, KeyCode::Esc);
        assert_eq!(again.theme.id, "classic", "Esc puts the colours back");
        again.run(crate::app::Action::PickDesign);
        key(&mut again, KeyCode::End);
        key(&mut again, KeyCode::Enter);
        assert_eq!(again.theme.id, "terminal-amber");
        // saving over the name again takes the new colours
        again.set_theme("cockpit-ice");
        again.save_layout("Warm");
        assert_eq!(again.shown.saved()[0].theme.as_deref(), Some("cockpit-ice"));
        // an old file (no theme) keeps today's behaviour: the design's own colours
        let old: String = std::fs::read_to_string(dir.path().join("layouts/warm.toml")).unwrap().lines().filter(|l| !l.starts_with("theme")).collect::<Vec<_>>().join("\n");
        std::fs::write(dir.path().join("layouts/warm.toml"), old).unwrap();
        again.set_design(crate::design::by_id("classic").unwrap());
        again.run(crate::app::Action::PickDesign);
        key(&mut again, KeyCode::End);
        assert_eq!(again.theme.id, DESIGNS[again.shown.design()].themes[0]);
    }

    #[test]
    fn transparency_hands_the_background_to_the_terminal() {
        let mut app = App::new(None);
        app.config.ui.transparent = true;
        let b = render(&mut app);
        assert!((0..48).all(|y| (0..160).all(|x| b[(x, y)].bg != Color::Rgb(0, 0, 0))));
        assert!((0..48).any(|y| (0..160).any(|x| b[(x, y)].bg == Color::Reset)));
    }

    #[test]
    fn the_theme_picker_lists_built_ins_then_the_users() {
        let user = theme::parse_file("rose", theme::EXAMPLE_THEME).unwrap();
        let items = theme_items(&[user]);
        assert_eq!(items[0].0, "singularity");
        assert_eq!(items.last().unwrap().2, "themes/rose.toml");
    }
}
