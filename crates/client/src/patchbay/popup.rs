//! The devices popup (`d`, or a click on the player bar's device): where music plays; Enter or a click moves it there.
//! It shows the patch bay, with the Jam's row and the keys under it. Where the picture doesn't fit (a small window, or
//! one where it would push a Jam's QR code out) it is a plain list.

use crate::app::{App, Hit};
use crate::theme::Theme;
use crate::ui::{blank, centered, text};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

/// The popup's box and the rows its devices have in it.
struct Shape {
    rect: Rect,
    rows: u16,
    /// the patch bay; else the plain list
    picture: bool,
}

/// The picture's width with the popup's frame, and the fewest and most rows it is given.
const WIDTH: u16 = 60;
const ROWS: (u16, u16) = (10, 26);

fn shape(area: Rect, app: &App) -> Shape {
    let n = app.devices.len();
    // the list: all of them, unless the screen is too short (then it scrolls): borders, the gaps, the hint, and the
    // Jam's gap and row
    let list = (n.max(1) as u16).min(area.height.saturating_sub(7).max(1));
    let jam = if n == 0 { 0 } else { crate::jam::height(app, area.height.saturating_sub(list + 5)) };
    // the picture (which has its own gap on top) leaves the Jam all the rows it has beside the list
    let room = area.height.saturating_sub(jam + 4);
    let picture = n > 0 && area.width >= WIDTH && room >= ROWS.0;
    let rows = if picture { (n as u16 * 3 + 3).clamp(14, ROWS.1).min(room) } else { list };
    let width = crate::jam::width(app).max(if picture { WIDTH } else { 56 }).min(area.width);
    Shape { rect: centered(area, width, rows + jam + if picture { 4 } else { 5 }), rows, picture }
}

pub(crate) fn rect(area: Rect, app: &App) -> Rect {
    shape(area, app).rect
}

pub(crate) fn draw(buf: &mut Buffer, area: Rect, app: &mut App, th: &Theme) {
    let Shape { rect, rows, picture } = shape(area, app);
    let inner = crate::ui::popup(buf, rect, th, "Play on");
    app.patchbay.pictured = picture;
    if app.devices.is_empty() {
        text(buf, inner.x + 2, inner.y + 1, inner.width.saturating_sub(4), "looking for devices…", th.s(th.dim));
        return;
    }
    let under = if picture {
        let mut cable = std::mem::take(&mut app.patchbay.popup);
        cable.popup = true;
        let dt = cable.steps.next(std::time::Instant::now());
        // the highlight stays in view (on the Jam row, the last devices show)
        cable.draw(buf, Rect { height: rows, ..inner }, app, th, app.devices_sel(), app.devices_row().unwrap_or(0), dt);
        app.patchbay.popup = cable;
        inner.y + rows
    } else {
        list(buf, inner, rows as usize, app, th);
        inner.y + 1 + rows
    };
    crate::jam::draw(buf, inner, under, app.devices.len(), app, th);
    // the vim preset makes j a ↓: then the Jam row is reached like the others
    let j_is_jam = app.keymap.nav(ratatui::crossterm::event::KeyEvent::new(ratatui::crossterm::event::KeyCode::Char('j'), ratatui::crossterm::event::KeyModifiers::NONE)).is_none();
    let how = if picture { "Enter, click or drag" } else { "Enter or click" };
    let hint = format!("{how}: play there · {}Esc: close", if j_is_jam { "j: Jam · " } else { "" });
    text(buf, inner.x + 2, inner.bottom().saturating_sub(1), inner.width.saturating_sub(4), &hint, th.s(th.dim));
}

/// The plain list, `shown` rows of it.
fn list(buf: &mut Buffer, inner: Rect, shown: usize, app: &mut App, th: &Theme) {
    let devices = app.devices.clone();
    // the selection stays in view (on the Jam row, the last devices show)
    let first = crate::scroll::window(app.devices_row().unwrap_or(0), shown, devices.len());
    for (i, d) in devices.iter().enumerate().skip(first).take(shown) {
        let y = inner.y + 1 + (i - first) as u16;
        let sel = app.devices_sel() == Some(i);
        let st = if d.active { th.s(th.accent).add_modifier(Modifier::BOLD) } else { th.s(th.fg) };
        let bg = if sel { th.selection.color() } else { th.bg.color() };
        blank(buf, inner.x, y, inner.width, th.base().bg(bg));
        let icon = match d.kind.as_str() {
            "smartphone" | "tablet" => "▯",
            "computer" => "▭",
            "tv" => "▢",
            _ => "◉",
        };
        text(buf, inner.x + 2, y, 2, icon, th.s(th.dim).bg(bg));
        let name = if d.is_engine { format!("{} (this one)", d.name) } else { d.name.clone() };
        text(buf, inner.x + 4, y, inner.width.saturating_sub(18), &name, st.bg(bg));
        let tag = if d.active { "♪ playing".to_string() } else { d.volume.map(|v| format!("vol {v}")).unwrap_or_default() };
        let tw = tag.chars().count() as u16;
        text(buf, inner.right().saturating_sub(tw + 2), y, tw, &tag, th.s(if d.active { th.accent } else { th.dim }).bg(bg));
        app.hit(Rect::new(inner.x, y, inner.width, 1), Hit::DeviceRow(i));
    }
}
