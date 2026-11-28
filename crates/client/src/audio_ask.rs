//! The audio permission popup (macOS, #85, Q197): the audio Widgets hear Soloist or the Spotify app through a Core
//! Audio process tap, which macOS hands only silence until the terminal is allowed "System Audio Recording Only". The
//! Daemon notices (`Event::NoAudioPermission`); this popup says so and opens System Settings at that list.

use crate::app::{App, Hit, Modal, Popup};
use crate::theme::Theme;
use crate::ui::{centered, popup, text};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;

/// System Settings → Privacy & Security → Screen & System Audio Recording (`Privacy_AudioCapture`, checked on
/// macOS 27).
pub const SETTINGS_URL: &str = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AudioCapture";

/// What it says, after the line naming the player.
const LINES: [&str; 6] = [
    "terminal to record other apps' audio.",
    "",
    "In System Settings → Privacy & Security → Screen & System Audio",
    "Recording, add your terminal under “System Audio Recording Only”.",
    "The Widgets start moving by themselves once it's allowed.",
    "",
];

const OPEN: &str = "Enter open System Settings";
const LATER: &str = "Esc not now";

pub fn rect(area: Rect) -> Rect {
    centered(area, 74, LINES.len() as u16 + 4)
}

pub fn draw(buf: &mut Buffer, area: Rect, app: &mut App, th: &Theme) {
    let Some(player) = app.audio_ask().map(str::to_string) else { return };
    let inner = popup(buf, rect(area), th, "Audio Widgets");
    let w = inner.width.saturating_sub(2);
    let mut y = inner.y;
    text(buf, inner.x + 1, y, w, &format!("The audio Widgets can't hear {player}: macOS hasn't allowed your"), th.title());
    for l in LINES {
        y += 1;
        text(buf, inner.x + 1, y, w, l, th.s(th.fg));
    }
    y += 1;
    let mut x = inner.x + 1;
    for (i, s) in [OPEN, " · ", LATER].into_iter().enumerate() {
        let n = s.chars().count() as u16;
        text(buf, x, y, inner.right().saturating_sub(x + 1), s, th.s(if i == 0 { th.accent } else { th.dim }));
        if i != 1 {
            app.hit(Rect::new(x, y, n.min(inner.right().saturating_sub(x)), 1), Hit::AudioAskAnswer(i == 0));
        }
        x += n;
    }
}

impl App {
    /// The player the audio popup is about, while it's open.
    pub(crate) fn audio_ask(&self) -> Option<&str> {
        match &self.popup {
            Some(Popup::AudioPermission { player }) => Some(player),
            _ => None,
        }
    }

    /// The Daemon says the tap hears nothing for want of the permission: the popup opens as soon as nothing else is
    /// on top (a form being filled in or the wizard isn't interrupted).
    pub(crate) fn want_audio_ask(&mut self, player: String) {
        self.audio_ask_due = Some(player);
        self.open_audio_ask_when_free();
    }

    /// Open the waiting audio popup if nothing is on top now (every tick asks).
    pub(crate) fn open_audio_ask_when_free(&mut self) {
        if self.audio_ask_due.is_some() && self.modal().is_none() {
            let player = self.audio_ask_due.take().unwrap_or_default();
            self.open_popup(Popup::AudioPermission { player });
        }
    }

    pub(crate) fn audio_ask_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Enter | KeyCode::Char('o') => self.audio_ask_answer(true),
            KeyCode::Esc | KeyCode::Char('q' | 'n') => self.audio_ask_answer(false),
            _ => {}
        }
    }

    /// Open System Settings (or not); either way it's done.
    pub(crate) fn audio_ask_answer(&mut self, open: bool) {
        if open {
            self.open_url = Some(SETTINGS_URL.to_string());
        }
        self.close_if_open(Modal::AudioPermission);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use singularity_proto::{DaemonMsg, Event};

    fn screen(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| crate::ui::frame(f, app)).unwrap();
        let b = t.backend().buffer().clone();
        (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    fn told(app: &mut App, player: &str) {
        app.receive(crate::conn::ConnEvent::Msg(DaemonMsg::Event(Event::NoAudioPermission { player: player.into() })));
    }

    /// Q197: the Daemon's word opens the popup, naming the player; Enter opens System Settings at the list and closes it.
    #[test]
    fn the_popup_opens_and_enter_opens_system_settings() {
        let mut app = App::new(None);
        app.link = crate::app::Link::Connected { version: "t".into() };
        told(&mut app, "Soloist");
        assert_eq!(app.modal(), Some(Modal::AudioPermission));
        let s = screen(&mut app, 120, 40);
        assert!(s.contains("The audio Widgets can't hear Soloist"), "{s}");
        assert!(s.contains("“System Audio Recording Only”") && s.contains("Enter open System Settings"), "{s}");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.open_url.as_deref(), Some(SETTINGS_URL));
        assert_eq!(app.modal(), None);
    }

    /// Esc closes it without opening anything; a click on "Enter open System Settings" opens it.
    #[test]
    fn esc_closes_it_and_a_click_opens_settings() {
        let mut app = App::new(None);
        told(&mut app, "the Spotify app");
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!((app.modal(), app.open_url.as_deref()), (None, None));
        told(&mut app, "the Spotify app");
        screen(&mut app, 120, 40);
        let (r, _) = *app.all_hits().iter().find(|(_, h)| *h == Hit::AudioAskAnswer(true)).expect("the button");
        for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
            app.mouse(MouseEvent { kind, column: r.x, row: r.y, modifiers: KeyModifiers::NONE });
        }
        assert_eq!((app.modal(), app.open_url.as_deref()), (None, Some(SETTINGS_URL)));
    }

    /// Something else on top (a popup being used) isn't replaced: the audio popup waits until it closes.
    #[test]
    fn it_waits_for_the_popup_open_to_close() {
        let mut app = App::new(None);
        app.run(crate::app::Action::Palette);
        told(&mut app, "Soloist");
        assert_eq!(app.modal(), Some(Modal::Palette));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.tick();
        assert_eq!(app.modal(), Some(Modal::AudioPermission));
    }
}
