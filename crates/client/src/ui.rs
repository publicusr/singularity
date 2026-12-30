//! Rendering: the Screen plan painted (`screen_plan`), plus the hit boxes the Widgets register as they draw.

use crate::app::{Action, App, Hit, Link, Menu, Modal, Page};
use crate::house;
use crate::layout::Widget;
use crate::screen_plan::{Drag, PanePlan, Rows, ScreenPlan};
use crate::scrub::Bar;
use crate::theme::{Rgb, Theme};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::{Block, Borders, Clear};
use singularity_proto::{CatalogueStatus, EngineStatus, RepeatMode};
use unicode_width::UnicodeWidthStr;

/// A Pane's title as the Design on screen words it (not the main Pane's, which follows the page).
pub fn pane_name(design: usize, w: Widget) -> String {
    crate::design::title(design, w, crate::widget_catalogue::facts(w).title).to_string()
}

/// Text at (`x`, `y`), at most `max` columns. Anything outside the buffer is left out (ratatui panics on a row below
/// it: a popup or list drawn for a taller terminal than the one after a resize).
pub fn text(buf: &mut Buffer, x: u16, y: u16, max: u16, s: &str, st: Style) {
    let a = buf.area;
    if max > 0 && y >= a.y && y < a.bottom() && x >= a.x && x < a.right() {
        buf.set_stringn(x, y, s, max.min(a.right() - x) as usize, st);
    }
}

/// `w` blank cells in style `st` from (`x`, `y`): a row's background, without a string of spaces each frame (Q1).
pub fn blank(buf: &mut Buffer, x: u16, y: u16, w: u16, st: Style) {
    for x in x..x.saturating_add(w) {
        if let Some(c) = buf.cell_mut((x, y)) {
            c.set_char(' ').set_style(st);
        }
    }
}

fn fill(buf: &mut Buffer, r: Rect, th: &Theme) {
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            if let Some(c) = buf.cell_mut((x, y)) {
                c.set_char(' ').set_style(th.base());
            }
        }
    }
}

/// The screen's rows: the top bar, the Panes, the player bar, the Tray (Arrange mode: the Panes' area is that much
/// shorter, every Pane scaled by the floor plan's own rule, Q39; otherwise no rows) and the hints.
pub fn rows(area: Rect, arranging: bool) -> [Rect; 5] {
    let tray = if arranging { crate::arrange::TRAY_H } else { 0 };
    Layout::vertical([Constraint::Length(1), Constraint::Fill(1), Constraint::Length(3), Constraint::Length(tray), Constraint::Length(1)]).areas(area)
}

/// One frame: everything it changes in the App first (`App::frame_begins`, which works out the Screen plan), then the
/// plan painted.
pub fn frame(f: &mut Frame, app: &mut App) {
    let plan = app.frame_begins(f.area());
    draw(f, app, &plan);
}

/// Paint `plan` (D89): where everything goes was worked out before (`App::frame_begins`); what the Widgets draw inside
/// their Panes registers its hit boxes (`App::hit`) as it is drawn.
pub fn draw(f: &mut Frame, app: &mut App, plan: &ScreenPlan) {
    let area = f.area();
    let th = app.theme.clone();
    fill(f.buffer_mut(), area, &th);
    // too small for any layout: just a player (#47)
    if plan.mini {
        crate::mini::draw(f.buffer_mut(), area, app, &th);
        if let Some((msg, _)) = app.toast.clone()
            && area.height > 2
        {
            text(f.buffer_mut(), area.x, area.bottom() - 1, area.width, &format!(" {msg}"), th.s(th.accent));
        }
        return;
    }
    let Rows { top, body, player, tray, hints } = plan.rows;
    let layers = app.layers();
    top_bar(f, top, app, &th);
    panes(f, plan, app, &th);
    // what the Widgets drew in their Panes is under the Panes' own chrome; what is drawn from here on is over it
    app.hits_in_panes = app.hits.len();
    if let Some(Drag { target: Some((_, r, label)), label: at, .. }) = &plan.drag {
        crate::arrange::draw_target(f.buffer_mut(), *r, label, *at, &th);
    }
    if th.scanlines {
        scanlines(f.buffer_mut(), body);
    }
    crate::visual::idle::draw(f.buffer_mut(), body, app, &th);
    // the player bar stays in Arrange mode, the Tray goes under it and the legend and Done where the hints were (Q39)
    player_bar(f, player, app, &th);
    if let Some(l) = &plan.tray {
        crate::arrange::draw_tray(f.buffer_mut(), tray, l, app, &th);
    }
    match app.arrange.is_on() {
        true => crate::arrange::draw_legend(f.buffer_mut(), hints, app, &th),
        false => hint_bar(f.buffer_mut(), hints, &th, &app.keymap),
    }
    if !app.arrange.is_on() {
        crate::arrange::draw_undo_chip(f.buffer_mut(), hints, app, &th);
    }
    // the bottom first, so the one on top is drawn last
    for &m in layers.iter().rev() {
        draw_layer(f, area, app, &th, m);
    }
    if let Some((r, c)) = plan.drag.as_ref().and_then(|d| d.chip.as_ref()) {
        crate::arrange::draw_chip(f.buffer_mut(), *r, c, &th);
    }
    if let Some((msg, _)) = app.toast.clone() {
        let r = toast_rect(area, &msg);
        text(f.buffer_mut(), r.x, r.y, r.width, &format!("  {msg}  "), th.chip(th.accent));
    }
    if app.config.ui.transparent {
        transparent(f.buffer_mut(), area, &th);
    }
    if app.kitty.as_ref().is_some_and(|k| k.below_backgrounds) {
        opaque_overlays(f.buffer_mut(), &app.overlays, &th);
    }
}

/// kitty treats a cell whose background *equals* its own default (pure black, usually) as default, and lets an image
/// under backgrounds show through it. Popups must hide what's under them, so their black becomes a black kitty can't
/// mistake for its own (#41 follow-up: the owner saw covers through Ctrl+K).
fn opaque_overlays(buf: &mut Buffer, overlays: &[Rect], th: &Theme) {
    let black = th.bg.color();
    let nudged = Rgb(th.bg.0.saturating_add(1), th.bg.1.saturating_add(1), th.bg.2.saturating_add(1)).color();
    for r in overlays {
        for y in r.top()..r.bottom() {
            for x in r.left()..r.right() {
                if let Some(c) = buf.cell_mut((x, y))
                    && (c.bg == black || c.bg == ratatui::style::Color::Reset)
                {
                    c.set_bg(nudged);
                }
            }
        }
    }
}

/// How bright a scan line's dark row is.
pub const SCANLINE: f32 = 0.75;

/// Every other row a little dimmer, like a CRT (Terminal's themes).
fn scanlines(buf: &mut Buffer, r: Rect) {
    for y in (r.y..r.bottom()).filter(|y| y % 2 == 1) {
        for x in r.x..r.right() {
            if let Some(c) = buf.cell_mut((x, y))
                && let ratatui::style::Color::Rgb(r, g, b) = c.fg
            {
                c.set_fg(Rgb(r, g, b).scale(SCANLINE).color());
            }
        }
    }
}

/// `ui.transparent`: the theme's black becomes the terminal's own background (text on chips keeps its colour).
fn transparent(buf: &mut Buffer, r: Rect, th: &Theme) {
    let bg = th.bg.color();
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            if let Some(c) = buf.cell_mut((x, y))
                && c.bg == bg
            {
                c.set_bg(ratatui::style::Color::Reset);
            }
        }
    }
}

/// Where what's over the Panes covers the screen (Arrange mode covers nothing: the Panes are the thing).
pub(crate) fn layer_rect(area: Rect, app: &App, m: Modal) -> Option<Rect> {
    Some(match m {
        Modal::Login => centered(area, 64, 9),
        Modal::Palette => palette_rect(area, app),
        Modal::Help => help_rect(area, help_rows(&app.keymap).len()),
        Modal::Wizard => crate::setup::rect(area),
        Modal::Health => crate::setup::health_rect(area),
        Modal::Devices => devices_rect(area, app),
        Modal::Picker => crate::looks::picker_rect(area, app.picker()?),
        Modal::DeleteDesign => crate::looks::delete_ask_rect(area),
        Modal::AudioPermission => crate::audio_ask::rect(area),
        Modal::Naming => naming_rect(area, app),
        Modal::WidgetPicker => {
            // (its Pane gone: drawing it closes it)
            app.widget_picker().filter(|p| p.tray || app.layout.contains(p.target))?;
            crate::panemenu::rect(area, app)
        }
        Modal::Library => crate::paneless::library_rect(area, app),
        Modal::Queue => crate::paneless::queue_rect(area, app),
        Modal::Details => crate::playlists::details_rect(area),
        Modal::Adding => crate::playlists::adding_rect(area, app.adding_rows().len()),
        Modal::Cover => crate::cover::rect(area),
        Modal::Menu => menu_rect(area, app.menu()?),
        Modal::Arrange => return None,
    })
}

/// Draw what's over the Panes (Arrange mode's Tray and legend are drawn in the player's and the hints' rows).
fn draw_layer(f: &mut Frame, area: Rect, app: &mut App, th: &Theme, m: Modal) {
    match m {
        Modal::Login => {
            if let Some(CatalogueStatus::LoginPending { url, code }) = app.catalogue.clone() {
                login(f, centered(area, 64, 9), th, &url, &code);
            }
        }
        Modal::Menu => menu(f, area, app, th),
        Modal::Palette => palette(f, area, app, th),
        Modal::Help => {
            if let Some(scroll) = app.text_scroll(Modal::Help) {
                help(f, area, th, &app.keymap, scroll);
            }
        }
        Modal::Devices => devices(f.buffer_mut(), area, app, th),
        Modal::Picker => crate::looks::draw_picker(f.buffer_mut(), area, app, th),
        Modal::DeleteDesign => crate::looks::draw_delete_ask(f.buffer_mut(), area, app, th),
        Modal::AudioPermission => crate::audio_ask::draw(f.buffer_mut(), area, app, th),
        Modal::WidgetPicker => crate::panemenu::draw(f.buffer_mut(), area, app, th),
        Modal::Library => crate::paneless::draw_library(f.buffer_mut(), area, app, th),
        Modal::Queue => crate::paneless::draw_queue(f.buffer_mut(), area, app, th),
        Modal::Naming => {
            let Some(n) = app.naming().cloned() else { return };
            let mut edited = format!("Enter save · Esc keep it as “{} (edited)”", app.shown.built_in().name);
            // the edit can still be undone from here, where there's room to say so
            let undo = app.keymap.label(Action::UndoLayout);
            if !undo.is_empty() && edited.chars().count() + undo.chars().count() + 8 <= naming_rect(area, app).width.saturating_sub(4) as usize {
                edited += &format!(" · {undo} undo");
            }
            let (title, hint) = match n.purpose {
                crate::app::NameFor::Layout => ("Save design as", "Enter save · Esc cancel · find it in Ctrl+K → Pick a design"),
                // (Esc goes back to building, owner after #42)
                crate::app::NameFor::NewDesign => ("Save design as", "Enter save · Esc keep building · Ctrl+D discard it"),
                crate::app::NameFor::Fork => ("Keep your changes as a design", edited.as_str()),
                crate::app::NameFor::NewPlaylist => ("New playlist", "Enter create · Esc cancel"),
            };
            let inner = popup(f.buffer_mut(), naming_rect(area, app), th, title);
            let buf = f.buffer_mut();
            // the end of a long name stays in view
            let w = inner.width.saturating_sub(5) as usize;
            let shown: String = n.text.chars().skip(n.text.chars().count().saturating_sub(w)).collect();
            text(buf, inner.x + 1, inner.y, inner.width.saturating_sub(2), &format!("› {shown}▏"), th.s(th.fg).add_modifier(Modifier::BOLD));
            text(buf, inner.x + 1, inner.y + 1, inner.width.saturating_sub(2), hint, th.s(th.dim));
            // a New design's: the hint the others have, on a row of its own
            if n.purpose == crate::app::NameFor::NewDesign && inner.height > 2 {
                text(buf, inner.x + 1, inner.y + 2, inner.width.saturating_sub(2), "find it in Ctrl+K → Pick a design", th.s(th.dim));
            }
        }
        Modal::Details => crate::playlists::draw_details(f.buffer_mut(), area, app, th),
        Modal::Adding => crate::playlists::draw_adding(f.buffer_mut(), area, app, th),
        Modal::Cover => crate::cover::draw(f.buffer_mut(), area, app, th),
        Modal::Health => crate::setup::draw_health(f.buffer_mut(), crate::setup::health_rect(area), app, th),
        Modal::Wizard => crate::setup::draw_wizard(f.buffer_mut(), crate::setup::rect(area), app, th),
        Modal::Arrange => {}
    }
}

fn naming_rect(area: Rect, app: &App) -> Rect {
    // a New design's has a row more (Esc, Ctrl+D and where to find it don't fit on one)
    let discard = app.naming().is_some_and(|n| n.purpose == crate::app::NameFor::NewDesign);
    centered(area, 64, if discard { 5 } else { 4 })
}

/// How many device rows the picker shows at once: all of them, unless the screen is too short (then they scroll).
fn device_rows(area: Rect, app: &App) -> usize {
    // borders, the gaps, the hint, and the Jam's gap and row
    app.devices.len().max(1).min(area.height.saturating_sub(7).max(1) as usize)
}

fn devices_rect(area: Rect, app: &App) -> Rect {
    let list = device_rows(area, app) as u16 + 5;
    let jam = if app.devices.is_empty() { 0 } else { crate::jam::height(app, area.height.saturating_sub(list)) };
    centered(area, crate::jam::width(app).max(56).min(area.width), list + jam)
}

/// The device picker: where music plays. Click (or Enter) moves it there.
fn devices(buf: &mut Buffer, area: Rect, app: &mut App, th: &Theme) {
    let r = devices_rect(area, app);
    let inner = popup(buf, r, th, "Play on");
    if app.devices.is_empty() {
        text(buf, inner.x + 2, inner.y + 1, inner.width.saturating_sub(4), "looking for devices…", th.s(th.dim));
        return;
    }
    let list = app.devices.clone();
    let shown = device_rows(area, app);
    // the selection stays in view (on the Jam row, the last devices show)
    let first = crate::scroll::window(app.devices_row().unwrap_or(0), shown, list.len());
    for (i, d) in list.iter().enumerate().skip(first).take(shown) {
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
    crate::jam::draw(buf, inner, inner.y + 1 + shown as u16, list.len(), app, th);
    // the vim preset makes j a ↓: then the Jam row is reached like the others
    let j_is_jam = app.keymap.nav(ratatui::crossterm::event::KeyEvent::new(ratatui::crossterm::event::KeyCode::Char('j'), ratatui::crossterm::event::KeyModifiers::NONE)).is_none();
    let hint = if j_is_jam { "Enter or click: play there · j: Jam · Esc: close" } else { "Enter or click: play there · Esc: close" };
    text(buf, inner.x + 2, inner.bottom().saturating_sub(1), inner.width.saturating_sub(4), hint, th.s(th.dim));
}

pub(crate) fn toast_rect(area: Rect, msg: &str) -> Rect {
    let w = (msg.chars().count() as u16 + 4).min(area.width);
    Rect::new(area.right().saturating_sub(w + 1), area.bottom().saturating_sub(5), w, 1)
}

const PALETTE_ROWS: usize = 16;

fn palette_rect(area: Rect, app: &App) -> Rect {
    // at most 16 rows of actions; the list scrolls with the selection
    centered(area, 60, (app.palette_items().len().min(PALETTE_ROWS) as u16 + 4).max(6))
}

fn menu_rect(area: Rect, m: &Menu) -> Rect {
    let w = m.items.iter().map(|(l, _)| l.chars().count() as u16).max().unwrap_or(0) + 6;
    let h = m.items.len() as u16 + 2;
    let x = m.at.0.min(area.right().saturating_sub(w));
    let y = if m.at.1 + h > area.bottom() { m.at.1.saturating_sub(h) } else { m.at.1 };
    // opened on a taller screen than this one: keep it on screen
    let y = y.min(area.bottom().saturating_sub(h)).max(area.y);
    Rect::new(x, y, w.min(area.width), h.min(area.height))
}

fn menu(f: &mut Frame, area: Rect, app: &mut App, th: &Theme) {
    let Some(m) = app.menu() else { return };
    let r = menu_rect(area, m);
    let items = m.items.clone();
    let selected = m.selected;
    f.render_widget(Clear, r);
    let block = Block::default().borders(Borders::ALL).border_set(th.borders).border_style(th.s(th.accent)).style(th.base());
    let inner = block.inner(r);
    f.render_widget(block, r);
    // a menu taller than the screen scrolls with its selection
    let first = crate::scroll::window(selected, inner.height as usize, items.len());
    for (i, (label, act)) in items.iter().enumerate().skip(first).take(inner.height as usize) {
        let y = inner.y + (i - first) as u16;
        let st = if i == selected { th.s(th.accent).bg(th.selection.color()) } else { th.s(th.fg) };
        text(f.buffer_mut(), inner.x, y, inner.width, &format!(" {label:<w$}", w = inner.width.saturating_sub(1) as usize), st);
        app.hit(Rect::new(inner.x, y, inner.width, 1), Hit::MenuItem(i));
        // the Split row: each arrow is a button (three cells round it); the one the word Split and Enter split toward
        // is lit
        if let crate::app::MenuAct::Split(lit) = act {
            for (k, (cx, _)) in label.chars().enumerate().filter(|(_, c)| "←→↑↓".contains(*c)).enumerate() {
                let side = crate::arrange::SPLIT_SIDES[k];
                let x = inner.x + 1 + cx as u16;
                if x >= inner.right() {
                    break;
                }
                if side == *lit {
                    let arrow = label.chars().nth(cx).unwrap_or(' ').to_string();
                    text(f.buffer_mut(), x, y, 1, &arrow, th.chip(th.accent));
                }
                app.hit(Rect::new(x.saturating_sub(1), y, 3.min(inner.right() - x + 1), 1), Hit::MenuSplit(side));
            }
        }
    }
}

fn top_bar(f: &mut Frame, r: Rect, app: &mut App, th: &Theme) {
    let buf = f.buffer_mut();
    text(buf, r.x + 1, r.y, 14, "◉ SINGULARITY", th.title());
    // demo mode (D90): always in sight, so the owner knows what's being recorded
    if app.demo.is_some() {
        text(buf, r.x + 16, r.y, 6, " DEMO ", th.chip(th.accent));
    }
    let (link, col) = match &app.link {
        Link::Connecting => ("connecting…".to_string(), th.dim),
        Link::Connected { version } => (format!("singularityd {version}"), th.dim),
        Link::Incompatible(_) => ("daemon incompatible".to_string(), th.error),
    };
    let engine = match &app.engine {
        None => String::new(),
        Some(EngineStatus::NotConfigured { .. }) => "engine: not configured".into(),
        Some(EngineStatus::Starting) => "engine: starting".into(),
        Some(EngineStatus::NeedsPairing { device_name }) => format!("pair \"{device_name}\" from your phone"),
        Some(EngineStatus::Ready { device_name, .. }) => format!("▶ {device_name}"),
        Some(EngineStatus::Failed { .. }) => "engine: failed".into(),
    };
    let account = match &app.catalogue {
        // (demo mode knows no username: "Premium" alone)
        Some(CatalogueStatus::Ready { username, premium, .. }) => [username.as_str(), if *premium { "Premium" } else { "" }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
        Some(CatalogueStatus::LoginPending { code, .. }) => format!("log in: code {code}"),
        Some(CatalogueStatus::Connecting) => "connecting to Spotify…".into(),
        Some(CatalogueStatus::LoggedOut) => "not logged in (^K → Log in)".into(),
        Some(CatalogueStatus::Unavailable { .. }) => "Spotify browsing unavailable".into(),
        None => String::new(),
    };
    let right = [engine, account, link].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
    let w = right.chars().count() as u16;
    text(buf, r.right().saturating_sub(w + 1), r.y, w, &right, th.s(col));
}

/// The × that closes a Pane, at `r` in its title bar.
fn close_button(buf: &mut Buffer, r: Rect, th: &Theme, focused: bool) {
    text(buf, r.x, r.y, 3, " × ", th.title_button(focused));
}

/// Arrange mode's split button (D87), at `r` left of the × (or where it would be): a new empty Pane, the way the Pane
/// menu's Split row splits it first.
fn split_button(buf: &mut Buffer, r: Rect, th: &Theme, focused: bool) {
    text(buf, r.x, r.y, 3, " ⊞ ", th.title_button(focused));
}

fn panes(f: &mut Frame, plan: &ScreenPlan, app: &mut App, th: &Theme) {
    for p in &plan.panes {
        pane(f, app, th, p);
    }
    // space bends around the hole: neighbouring border lines curve toward it
    if let Some(hole) = app.hole_at {
        crate::visual::well::bend_borders(f.buffer_mut(), plan.rows.body, hole, app.hole.bass());
    }
    // the border under the pointer (or being dragged) lights up: it can be grabbed to resize
    if let Some(d) = app.grip_lit().and_then(|i| plan.dividers.get(i)) {
        crate::arrange::light_grip(f.buffer_mut(), d.grip, th);
    }
}

/// One Pane as planned (the one whose Widget is being moved, by the mouse or the keyboard, drawn lit). Smaller than
/// its Widget can be drawn in, it is just its frame.
fn pane(f: &mut Frame, app: &mut App, th: &Theme, p: &PanePlan) {
    let (w, rect, t) = (p.pane.widget, p.rect, &p.title);
    let title_st = if t.lit { th.title() } else { th.quiet_title(p.index) };
    // (an empty Pane has no title at all)
    let spans = if w.is_some() { vec![Span::styled(t.lead.as_str(), title_st), Span::styled(t.text.as_str(), title_st)] } else { vec![] };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_set(th.borders)
        .border_style(if p.held {
            th.s(th.accent2).add_modifier(Modifier::BOLD)
        } else {
            th.s(if p.focused { th.border_focus } else { th.pane_border(p.index) })
        })
        .title(ratatui::text::Line::from(spans))
        .style(th.base());
    let inner = block.inner(rect);
    // smaller than any Pane: just its frame
    if p.bare {
        f.render_widget(block, rect);
        return;
    }
    let buttons = |buf: &mut Buffer| {
        if let Some(r) = t.close {
            close_button(buf, r, th, p.focused);
        }
        if let Some(r) = t.split {
            split_button(buf, r, th, p.focused);
        }
    };
    // the well draws its own (sagging) frame, unless it is too small for its Widget
    if let Some(framed) = w.and_then(|w| crate::widget_catalogue::facts(w).own_frame).filter(|_| p.own_frame) {
        framed(f.buffer_mut(), rect, app, th);
        buttons(f.buffer_mut());
        return;
    }
    f.render_widget(block, rect);
    if let Some(r) = t.history {
        let (x, y) = (r.x, r.y);
        let buf = f.buffer_mut();
        let on = |b: bool| th.s(if b { th.fg } else { th.border });
        text(buf, x, y, 1, " ", title_st);
        text(buf, x + 1, y, 1, "←", on(!app.back.is_empty()));
        text(buf, x + 2, y, 1, " ", title_st);
        text(buf, x + 3, y, 1, "→", on(!app.forward.is_empty()));
        text(buf, x + 4, y, 1, " ", title_st);
    } else if let Some(r) = t.swap {
        text(f.buffer_mut(), r.x, r.y, 5, " ◂ ▸ ", th.title_button(p.focused));
    }
    buttons(f.buffer_mut());
    match w {
        Some(w) if p.short => crate::needs::draw(f.buffer_mut(), inner, w, th),
        Some(w) => crate::widget_catalogue::draw(f.buffer_mut(), rect, inner, w, app, th),
        // an empty Pane says so, quietly (a split's new Pane until something is picked for it)
        None => {
            if inner.height > 0 && inner.width >= 5 {
                text(f.buffer_mut(), inner.x + (inner.width - 5) / 2, inner.y + (inner.height - 1) / 2, 5, "empty", th.s(th.dim));
            }
        }
    }
}

/// The main Pane (Home, the Required Widget) inside its frame: the page it shows (no catch-all arm).
pub fn main_page(buf: &mut Buffer, inner: Rect, app: &mut App, th: &Theme) {
    match app.page {
        Page::Search => crate::search::draw(buf, inner, app, th),
        Page::Stats(_) => crate::stats::draw(buf, inner, app, th),
        Page::Settings(_) => crate::settings::draw(buf, inner, app, th),
        Page::Artist(_) => crate::artist::draw(buf, inner, app, th),
        Page::List { .. } => crate::tracks::draw(buf, inner, app, th),
        Page::Home => home_page(buf, inner, app, th),
    }
}



/// Home in the main Pane: the search bar on top, the feed under it.
fn home_page(buf: &mut Buffer, inner: Rect, app: &mut App, th: &Theme) {
    // Search is built into Home (D70): the bar on top, a hairline, the feed under it; a small Home has a blank row for
    // the hairline and a short one neither (#55)
    let mut feed_area = inner;
    if inner.height >= 2 && inner.width >= 12 {
        let (x, w) = (inner.x + 1, inner.width.saturating_sub(2));
        let on = app.is_focused(crate::layout::Widget::Home) && app.home_view.on_bar;
        let hint = if on { "type or Enter".to_string() } else { app.keymap.label(Action::Search) };
        crate::search::bar(buf, Rect::new(x, inner.y, w, 1), "", on, &hint, th);
        app.hit(Rect::new(x, inner.y, w, 1), Hit::SearchBar);
        if inner.height > house::AIR {
            house::rule(buf, x, inner.y + 1, w, th);
        }
        let below = if inner.height >= 6 { 2 } else { 1 };
        feed_area = Rect::new(inner.x, inner.y + below, inner.width, inner.height - below);
        app.home_view.has_bar = true;
    } else {
        app.home_view.has_bar = false;
        app.home_view.on_bar = false;
    }
    if !home_status(buf, feed_area, app, th) {
        crate::home::draw(buf, feed_area, app, th);
    }
}

/// From this many columns the player bar has the cover and the volume too.
const WIDE_BAR: u16 = 100;

/// The player bar (D99): where the song plays from and on what; its title and the controls; its artists, the progress
/// line and the volume. Every part's place follows from the width alone.
fn player_bar(f: &mut Frame, r: Rect, app: &mut App, th: &Theme) {
    let buf = f.buffer_mut();
    let bold = |c| th.s(c).add_modifier(Modifier::BOLD);
    let item = app.playback.item.clone();
    let wide = r.width >= WIDE_BAR;
    let (y1, y2) = (r.y + 1, r.y + 2);

    // which device plays, and how well; a click opens the picker
    let elsewhere = match (app.remote_device(), &app.jam) {
        (Some(d), _) => Some(format!(" ⧉ playing on {} ", d.name)),
        (None, Some(jam)) => Some(format!(" ◎ Jam · {} ", crate::jam::guests(jam))),
        (None, None) => None,
    };
    let lossless = item.is_some() && app.stream.as_ref().is_some_and(|s| s.lossless());
    let (on, st) = match elsewhere {
        Some(s) => (s, th.chip(th.accent2)),
        None => (if lossless { "this computer · lossless" } else { "this computer" }.to_string(), th.s(th.dim)),
    };
    let on_w = (on.width() as u16).min(r.width / 2);
    let on_x = r.right().saturating_sub(on_w + 1);
    text(buf, on_x, r.y, on_w, &house::clip(&on, on_w), st);
    app.hit(Rect::new(on_x, r.y, on_w, 1), Hit::Action(Action::Devices));
    let mut x = r.x + 1;
    let prompt = app.shown.built_in().prompt.map(|host| format!("{host}:~$ "));
    if let Some(p) = &prompt {
        text(buf, x, r.y, on_x.saturating_sub(x), p, bold(th.accent));
        x += p.width() as u16;
    }
    let from = app.playback.context_name.clone().or_else(|| item.as_ref()?.album.clone()).filter(|s| !s.is_empty());
    if let Some(from) = from {
        let s = if prompt.is_some() { format!("play \"{from}\"") } else { format!("from {from}") };
        let w = on_x.saturating_sub(x + 2);
        text(buf, x, r.y, w, &house::clip(&s, w), th.s(th.dim));
    }

    // the song: its title opens its album, each artist their page, ♥ likes it or not
    let left = r.width / 4;
    let (x, w) = if wide { (r.x + 6, left - 6) } else { (r.x + 1, left - 1) };
    if wide {
        let url = item.as_ref().and_then(|i| i.cover_url.clone()).unwrap_or_default();
        crate::home::cover(buf, Rect::new(r.x + 1, y1, 4, 2), &url, "♪", app, th);
    }
    if let Some(i) = &item {
        let title = house::clip(&i.name, w - 2);
        let tw = title.width() as u16;
        text(buf, x, y1, tw, &title, bold(th.fg));
        if let Some(au) = &i.album_uri {
            app.hit(Rect::new(x, y1, tw, 1), Hit::Link(singularity_proto::Link { name: i.album.clone().unwrap_or_default(), uri: au.clone() }));
        }
        if crate::saved::savable(&i.uri) {
            let liked = app.is_saved(&i.uri) == Some(true);
            text(buf, x + tw + 1, y1, 1, if liked { "♥" } else { "♡" }, th.s(if liked { th.accent } else { th.dim }));
            app.hit(Rect::new(x + tw + 1, y1, 1, 1), Hit::Save(singularity_proto::Link { name: i.name.clone(), uri: i.uri.clone() }));
        }
        text(buf, x, y2, w, &house::clip(&i.artists.join(", "), w), th.s(th.dim));
        let mut ax = x;
        for (name, uri) in i.artists.iter().zip(&i.artist_uris) {
            let aw = (name.width() as u16).min((x + w).saturating_sub(ax));
            if aw == 0 {
                break;
            }
            app.hit(Rect::new(ax, y2, aw, 1), Hit::Link(singularity_proto::Link { name: name.clone(), uri: uri.clone() }));
            ax += aw + 2;
        }
    } else {
        text(buf, x, y1, w, &house::clip("nothing playing", w), th.s(th.dim));
    }

    // the progress line between its times, in the middle of the screen where there's a volume at the right
    let dur = item.as_ref().map_or(0, |i| i.duration_ms);
    let pos = app.display_position(singularity_proto::now_ms());
    let scrubbing = crate::gesture::Held::scrub(&app.gesture).map(|s| s.bar);
    let seeking = scrubbing == Some(Bar::Seek);
    let from = r.x + left + 2;
    let to = if wide { r.right() - left - 2 } else { r.right() - 1 };
    // columns a time takes, with the gap to the line
    let time_w = if dur >= 3_600_000 { 9 } else { 7 };
    let bar = Rect::new(from + time_w, y2, (to - from).saturating_sub(2 * time_w), 1);
    let head = crate::transport::progress(buf, bar, pos, app, th);
    house::right(buf, bar.x - 1, y2, &house::time(pos), th.s(if seeking { th.accent } else { th.dim }));
    house::right(buf, to, y2, &house::time(dur), th.s(th.dim));
    // while dragging, the target time floats above the playhead
    let tip = seeking.then(|| {
        let label = format!(" {} ", house::time(pos));
        let w = label.width() as u16;
        (Rect::new(head.saturating_sub(w / 2).clamp(bar.x, bar.right().saturating_sub(w).max(bar.x)), y1, w, 1), label)
    });

    // the controls, over the middle of the line
    let mid = bar.x + bar.width / 2;
    let switch = |on: bool| if on { bold(th.accent) } else { th.s(th.dim) };
    let repeat = app.playback.repeat;
    let controls = [
        (mid - 13, "⇄", Action::Shuffle, switch(app.playback.shuffle)),
        (mid - 7, crate::transport::PREVIOUS, Action::Previous, th.s(th.fg)),
        (mid + 6, crate::transport::NEXT, Action::Next, th.s(th.fg)),
        (mid + 13, if repeat == RepeatMode::Track { "↻1" } else { "↻" }, Action::Repeat, switch(repeat != RepeatMode::Off)),
    ];
    for (x, label, act, st) in controls {
        text(buf, x, y1, 2, label, st);
        app.hit(Rect::new(x - 1, y1, 4, 1), Hit::Action(act));
    }
    let button = Rect::new(mid - 2, y1, 5, 1);
    crate::transport::button(buf, button, !tip.as_ref().is_some_and(|(t, _)| t.intersects(button)), app, th);
    if let Some((t, label)) = tip {
        text(buf, t.x, t.y, t.width, &label, th.chip(th.accent));
    }

    if wide {
        let vol = app.display_volume();
        let x = r.right() - 19;
        text(buf, x, y2, 3, "vol", th.s(th.dim));
        house::right(buf, x + 7, y2, &vol.to_string(), th.s(if scrubbing == Some(Bar::Volume) { th.accent } else { th.fg }));
        let vbar = Rect::new(x + 8, y2, 10, 1);
        let lit = (vol as f32 / 100.0 * vbar.width as f32).round() as u16;
        for i in 0..vbar.width {
            text(buf, vbar.x + i, y2, 1, if i < lit { "━" } else { "─" }, th.s(if i < lit { th.fg } else { th.border }));
        }
        app.hit(vbar, Hit::Bar(Bar::Volume, vbar));
    }
}

/// Shows as many hints as fit; when space runs out, the least important go first
/// (play, palette, help and quit always stay).
fn hint_bar(buf: &mut Buffer, r: Rect, th: &Theme, m: &crate::keymap::Keymap) {
    use Action as A;
    const DROP_ORDER: [&str; 3] = ["next, back", "focus", "seek"];
    const GAP: u16 = 3;
    let all = [
        (m.label(A::TogglePlay), "play"),
        (m.pair(A::SeekBack, A::SeekForward), "seek"),
        (m.pair(A::Next, A::Previous), "next, back"),
        (m.label(A::FocusNext), "focus"),
        (m.label(A::Palette), "palette"),
        (m.label(A::Help), "help"),
        (m.label(A::Quit), "quit"),
    ];
    // an action without a key has no hint
    let mut hints: Vec<(String, &str)> = all.into_iter().filter(|(k, _)| !k.is_empty()).collect();
    let width = |(k, d): &(String, &str)| (k.width() + 1 + d.width()) as u16;
    for drop in DROP_ORDER {
        if hints.iter().map(|h| width(h) + GAP).sum::<u16>() <= r.width + 1 {
            break;
        }
        hints.retain(|(_, d)| *d != drop);
    }
    let mut x = r.x + 1;
    for h in &hints {
        let kw = h.0.width() as u16;
        if x + width(h) >= r.right() {
            break;
        }
        text(buf, x, r.y, kw, &h.0, th.s(th.fg));
        text(buf, x + kw + 1, r.y, width(h), h.1, th.s(th.dim));
        x += width(h) + GAP;
    }
}

pub fn centered(r: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(r.width), h.min(r.height));
    Rect::new(r.x + (r.width - w) / 2, r.y + (r.height - h) / 3, w, h)
}

/// Draw a popup frame over `r` (cleared first); returns the inside.
pub fn popup(buf: &mut Buffer, r: Rect, th: &Theme, title: &str) -> Rect {
    use ratatui::widgets::Widget;
    Clear.render(r, buf);
    let block = overlay_block(th, title);
    let inner = block.inner(r);
    block.render(r, buf);
    inner
}

fn overlay_block<'a>(th: &Theme, title: &'a str) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_set(th.borders)
        .border_style(th.s(th.accent))
        .title(Span::styled(format!(" {title} "), th.title()))
        .style(th.base())
}

fn palette(f: &mut Frame, area: Rect, app: &mut App, th: &Theme) {
    let items = app.palette_items();
    let (query, selected) = app.palette().map(|p| (p.query.clone(), p.selected)).unwrap_or_default();
    let r = palette_rect(area, app);
    f.render_widget(Clear, r);
    let block = overlay_block(th, "Command palette");
    let inner = block.inner(r);
    f.render_widget(block, r);
    let buf = f.buffer_mut();
    text(buf, inner.x + 1, inner.y, inner.width.saturating_sub(2), &format!("› {query}▏"), th.s(th.fg).add_modifier(Modifier::BOLD));
    let rows = (inner.height.saturating_sub(1) as usize).clamp(1, PALETTE_ROWS);
    let first = crate::scroll::window(selected, rows, items.len());
    for (i, a) in items.iter().enumerate().skip(first).take(rows) {
        let y = inner.y + 1 + (i - first) as u16;
        if y >= inner.bottom() {
            break;
        }
        let row = Rect::new(inner.x, y, inner.width, 1);
        let st = if i == selected { th.s(th.accent).bg(th.selection.color()) } else { th.s(th.fg) };
        let buf = f.buffer_mut();
        blank(buf, inner.x, y, inner.width, st);
        text(buf, inner.x + 2, y, inner.width.saturating_sub(12), a.label(), st);
        let k = app.keymap.label(*a);
        text(buf, inner.right().saturating_sub(k.chars().count() as u16 + 2), y, 10, &k, th.s(th.dim));
        app.hit(row, Hit::PaletteItem(i));
    }
}

/// Home's status line while there are no Shelves to show. Returns false once the feed can be drawn.
fn home_status(buf: &mut Buffer, r: Rect, app: &App, th: &Theme) -> bool {
    let m = match (&app.catalogue, &app.home) {
        (_, Some(h)) if !h.shelves.is_empty() => return false,
        (Some(CatalogueStatus::LoginPending { .. }), _) => "waiting for the Spotify login…",
        (Some(CatalogueStatus::LoggedOut), _) => "not logged in · Ctrl+K → \"Log in to Spotify\"",
        (Some(CatalogueStatus::Connecting), _) | (Some(CatalogueStatus::Ready { .. }), None) => "loading your Home…",
        (Some(CatalogueStatus::Unavailable { .. }), _) => "Spotify browsing is unavailable right now; playback still works",
        (Some(CatalogueStatus::Ready { .. }), Some(_)) => "your Home is empty right now",
        (None, _) => "Home appears once the Catalogue is connected",
    };
    house::empty(buf, r, m, th);
    true
}

fn login(f: &mut Frame, r: Rect, th: &Theme, url: &str, code: &str) {
    f.render_widget(Clear, r);
    let block = overlay_block(th, "Log in to Spotify");
    let inner = block.inner(r);
    f.render_widget(block, r);
    let buf = f.buffer_mut();
    text(buf, inner.x + 2, inner.y + 1, inner.width.saturating_sub(4), "Your browser should have opened. If not, go to:", th.s(th.fg));
    text(buf, inner.x + 2, inner.y + 2, inner.width.saturating_sub(4), url, th.s(th.accent2));
    text(buf, inner.x + 2, inner.y + 4, 12, "and enter", th.s(th.fg));
    text(buf, inner.x + 12, inner.y + 4, 20, &format!(" {code} "), th.chip(th.accent));
    text(buf, inner.x + 2, inner.y + 6, inner.width.saturating_sub(4), "Singularity never sees your password.  Esc hides this.", th.s(th.dim));
}

/// The help screen, from the keymap in use.
fn help_rows(m: &crate::keymap::Keymap) -> Vec<(String, String)> {
    use Action as A;
    vec![
        ("Mouse".into(), "click anything · drag pane borders · drag seek/volume · scroll".into()),
        (m.label(A::Palette), "command palette: find any action by typing".into()),
        (m.label(A::TogglePlay), "play / pause".into()),
        (m.pair(A::SeekBack, A::SeekForward), format!("seek 5 s    {}  seek 1 s    {}  next / previous", m.pair(A::SeekBackFine, A::SeekForwardFine), m.pair(A::Next, A::Previous))),
        (m.pair(A::VolumeUp, A::VolumeDown), format!("volume           {}   shuffle / repeat", m.pair(A::Shuffle, A::Repeat))),
        (m.label(A::Like), "like / unlike what's playing (or click its ♡)".into()),
        (m.nav_label().into(), "move through Home, play · right-click or Menu key: more".into()),
        (m.pair(A::Back, A::Forward), "back / forward (Esc and Backspace go back too)".into()),
        (m.label(A::FocusNext), "focus the next pane".into()),
        ("Panes".into(), "drag a title to move it · × closes · right-click for more".into()),
        (m.label(A::ReplaceWidget), "replace the focused pane's widget (or click its name)".into()),
        (m.label(A::Arrange), "arrange: Enter pick up, t Tray, s split, x close, + − [ ] size".into()),
        (format!("{} {}", m.label(A::UndoLayout), m.label(A::RedoLayout)).trim().to_string(), "undo / redo a layout change".into()),
        (m.label(A::ToggleIdle), "idle takeover on / off (any key wakes the screen)".into()),
        (m.label(A::Quit), "quit the Client (music keeps playing)".into()),
        ("keys.toml".into(), format!("{} keys · all of them in {} → Settings", m.preset, m.label(A::Palette))),
    ]
}

fn help_rect(area: Rect, rows: usize) -> Rect {
    centered(area, 80, rows as u16 + 4)
}

fn help(f: &mut Frame, area: Rect, th: &Theme, m: &crate::keymap::Keymap, scroll: &crate::scroll::TextScroll) {
    let rows = help_rows(m);
    let r = help_rect(area, rows.len());
    f.render_widget(Clear, r);
    let block = overlay_block(th, "You only need these");
    let inner = block.inner(r);
    f.render_widget(block, r);
    let buf = f.buffer_mut();
    // a blank line above the rows; on a short screen the wheel or ↑↓ scrolls them
    let first = scroll.window(rows.len() + 1, inner.height as usize);
    for (i, (k, d)) in rows.iter().enumerate().skip(first.saturating_sub(1)).take((inner.height as usize).saturating_sub(usize::from(first == 0))) {
        let y = inner.y + 1 + i as u16 - first as u16;
        text(buf, inner.x + 2, y, 12, k, th.title());
        text(buf, inner.x + 14, y, inner.width.saturating_sub(15), d, th.s(th.fg));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use singularity_proto::PlayStatus;
    use crate::layout::Pane;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    fn render(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| frame(f, app)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    fn click(app: &mut App, x: u16, y: u16) {
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE });
        app.mouse(MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE });
    }

    #[test]
    fn renders_at_many_sizes_without_panicking() {
        for (w, h) in [(80, 24), (120, 40), (300, 80), (20, 8), (10, 3)] {
            let mut app = App::new(None);
            let s = render(&mut app, w, h);
            if w >= 80 {
                assert!(s.contains("SINGULARITY"), "{w}x{h}");
                assert!(s.contains("home") && s.contains("gravity well"), "{w}x{h}");
            }
        }
    }

    #[test]
    fn every_design_draws_a_one_row_pane_body_without_panicking() {
        // `layout::MIN_H` is 3: a Pane squeezed to its minimum leaves one row inside its frame, and smaller
        // terminals give some Panes no body at all. Nothing in a Pane's drawing may subtract below zero there.
        use crate::layout::{Axis, Node, Size};
        use singularity_proto::{Item, QueueEntry};
        let queue = || vec![
            QueueEntry { item: Item { uri: "spotify:track:a".into(), name: "A".into(), duration_ms: 90_000, ..Default::default() }, source: "queue".into(), uid: "ua".into() },
            QueueEntry { item: Item { uri: "spotify:track:b".into(), name: "B".into(), duration_ms: 90_000, ..Default::default() }, source: "context".into(), uid: "ub".into() },
        ];
        let sizes = [(50u16, 14u16), (60, 14), (80, 14), (120, 14), (50, 15), (80, 16), (100, 18), (80, 20), (120, 24)];
        let mut one_row = false;
        for d in 0..crate::design::DESIGNS.len() {
            for (w, h) in sizes {
                let (mut app, _rx) = playing_app(200_000);
                app.set_design(d);
                app.playback.queue = queue();
                // the Panes this design leaves: are any of them down to one row of body (borders included)?
                let body = Rect::new(0, 1, w, h.saturating_sub(5));
                one_row |= app.layout.compute(body).panes.iter().any(|(_, r)| r.height <= 3);
                let _ = render(&mut app, w, h);
            }
        }
        assert!(one_row, "the sizes above squeeze a Pane to its minimum");
        // and the worst layouts: every Widget in one Pane after another, nested halving, so most of them are one
        // row high or none at all
        use Widget::*;
        let names = [Library, Home, Queue, Lyrics, Fft, Loudness, Well, NowPlaying, Levels, Listening, Rain, Scope, Top, Today, TopWeek, Starfield, Marquee, Glow, Hole, Stream, Karaoke];
        let mut stack = Node::pane(names[0]);
        for name in &names[1..] {
            stack = Node::split(Axis::Vertical, Size::Ratio(0.5), stack, Node::pane(*name));
        }
        for (w, h) in [(60, 14), (80, 20), (120, 40)] {
            let (mut app, _rx) = playing_app(200_000);
            app.layout = stack.clone().into();
            app.playback.queue = queue();
            assert!(app.layout.compute(Rect::new(0, 1, w, h - 5)).panes.iter().any(|(_, r)| r.height <= 1), "{w}x{h}: the stack squeezes a Pane below two rows");
            let _ = render(&mut app, w, h);
        }
    }

    #[test]
    fn a_tiny_terminal_is_a_mini_player() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(200_000);
        app.playback.item.as_mut().unwrap().artists = vec!["Nova Drift".into()];
        for (w, h) in [(20u16, 1u16), (40, 2), (60, 5), (49, 13), (120, 13)] {
            let s = render(&mut app, w, h);
            assert!(s.contains("Song"), "{w}x{h}: the title\n{s}");
            assert!(!s.contains("SINGULARITY") && !s.contains("too small"), "{w}x{h}: no layout");
            assert!(s.lines().all(|l| l.chars().count() <= w as usize));
            if w >= 24 {
                let play = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::Action(Action::TogglePlay)).then_some(*r)).unwrap_or_else(|| panic!("{w}x{h}: no ▶"));
                sent(&mut rx);
                click(&mut app, play.x + 1, play.y);
                // what the button shows: ► plays, ‖ pauses
                assert!(matches!(sent(&mut rx)[..], [Command::Play { uri: None }] | [Command::Pause]), "{w}x{h}");
            }
            if h >= 2 {
                assert!(app.all_hits().iter().any(|(_, h)| matches!(h, Hit::Bar(Bar::Seek, _))), "{w}x{h}: a progress bar to seek with");
            }
        }
        // big enough again: the full layout comes back
        assert!(render(&mut app, 80, 24).contains("SINGULARITY"));
    }

    #[test]
    fn snapshot_80x24_has_shell_parts() {
        let mut app = App::new(None);
        let s = render(&mut app, 80, 24);
        for part in ["◉ SINGULARITY", "~/library", "nothing playing", "palette", "quit"] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
    }

    #[test]
    fn clicking_a_pane_focuses_it() {
        let mut app = App::new(None);
        render(&mut app, 160, 48);
        let well = app.layout.compute(Rect::new(0, 1, 160, 48 - 5)).rect_of(Widget::Well).unwrap();
        click(&mut app, well.x + 5, well.y + 3);
        assert_eq!(app.focused(), Some(Widget::Well));
    }

    #[test]
    fn dragging_a_divider_resizes_panes() {
        let mut app = App::new(None);
        let body = Rect::new(0, 1, 160, 48 - 5);
        render(&mut app, 160, 48);
        let before = app.layout.compute(body).panes[0].1.width;
        let grip = app.dividers()[0].grip;
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: grip.x, row: grip.y + 5, modifiers: KeyModifiers::NONE });
        app.mouse(MouseEvent { kind: MouseEventKind::Drag(MouseButton::Left), column: grip.x + 10, row: grip.y + 5, modifiers: KeyModifiers::NONE });
        app.mouse(MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column: grip.x + 10, row: grip.y + 5, modifiers: KeyModifiers::NONE });
        let after = app.layout.compute(body).panes[0].1.width;
        assert_eq!(after, before + 10);
    }

    #[test]
    fn palette_labels_are_short_and_old_words_still_find_things() {
        for a in Action::ALL {
            assert!(a.label().chars().count() <= 28, "{:?}: {:?} is too long", a, a.label());
            assert!(!a.label().contains('('), "{:?}: no explanations in the palette", a);
        }
        let (mut app, _rx) = home_app();
        let found = |app: &mut App, q: &str| {
            app.open_popup(crate::app::Popup::Palette(crate::app::Palette { query: q.into(), selected: 0 }));
            app.palette_items()
        };
        assert_eq!(found(&mut app, "palette")[0], Action::NextVariant, "the old word still finds it");
        assert!(found(&mut app, "colours").contains(&Action::PickTheme));
        assert!(found(&mut app, "layout").contains(&Action::SaveLayout));
        assert!(found(&mut app, "wrapped").contains(&Action::Stats));
        assert!(found(&mut app, "rename").contains(&Action::EditPlaylist));
        // the help screen's lines fit 80 columns
        for (k, d) in help_rows(&app.keymap) {
            assert!(k.chars().count() <= 12 && d.chars().count() <= 62, "{k:?} {d:?}");
        }
    }

    #[test]
    fn palette_filters_and_runs_actions() {
        let mut app = App::new(None);
        app.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        assert!(app.palette().is_some());
        for c in "help".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(app.palette_items()[0], Action::Help);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.palette().is_none() && app.is_open(crate::app::Modal::Help));
        // and by mouse
        app.close_if_open(crate::app::Modal::Help);
        app.run(Action::Palette);
        for c in "quit".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        render(&mut app, 120, 40);
        let quit_idx = app.palette_items().iter().position(|a| *a == Action::Quit).unwrap();
        // palette rows start one line below the query line inside the box
        let s = render(&mut app, 120, 40);
        let row = s.lines().position(|l| l.contains("Quit")).unwrap() as u16;
        let col = s.lines().nth(row as usize).unwrap().chars().position(|c| c == 'Q').unwrap() as u16;
        let _ = quit_idx;
        click(&mut app, col, row);
        assert!(app.quit);
    }

    fn playing_app(dur_ms: u64) -> (App, tokio::sync::mpsc::Receiver<singularity_proto::Command>) {
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        let mut app = App::new(Some(tx));
        app.link = Link::Connected { version: "test".into() };
        app.playback.item = Some(singularity_proto::Item { name: "Song".into(), duration_ms: dur_ms, ..Default::default() });
        app.playback.status = PlayStatus::Paused;
        (app, rx)
    }

    #[test]
    fn the_visuals_keep_their_rate_while_nothing_plays() {
        // D62 (D60 undone): paused or playing, 30 focused and the setting unfocused
        let (mut app, _rx) = playing_app(200_000);
        assert_eq!((app.frame_rate(true), app.frame_rate(false)), (30, 30));
        app.config.visuals.unfocused_fps = 2;
        app.playback.status = PlayStatus::Playing;
        assert_eq!((app.frame_rate(true), app.frame_rate(false)), (30, 2));
    }

    #[test]
    fn space_shows_play_or_pause_at_once_and_holds_it_until_the_player_agrees() {
        let (mut app, mut rx) = playing_app(200_000);
        app.playback.status = PlayStatus::Playing;
        app.key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![singularity_proto::Command::Pause], "what the bar showed, the other way");
        assert_eq!(app.playback.status, PlayStatus::Paused, "the bar flips before the answer");
        // a state from before the press (still playing) doesn't flip it back
        let mut stale = app.playback.clone();
        stale.status = PlayStatus::Playing;
        app.playback_event(stale.clone());
        assert_eq!(app.playback.status, PlayStatus::Paused);
        // the player's answer ends the hold; after that its word is final again
        let mut paused = stale.clone();
        paused.status = PlayStatus::Paused;
        app.playback_event(paused);
        app.playback_event(stale);
        assert_eq!(app.playback.status, PlayStatus::Playing);
    }

    /// The owner (2026-11-05): Space pressed fast as the app starts left the bar showing paused while it played, and
    /// then Space paused it. Each press now asks for what the bar shows the other way (a no-op for a player already
    /// there), and the bar ends on what the player last said, even when that came during the hold.
    #[test]
    fn space_at_startup_never_leaves_the_bar_inverted() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(200_000);
        let space = |app: &mut App| app.key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        // before any state: nothing to show flipped, the Daemon decides
        app.playback = Default::default();
        space(&mut app);
        assert_eq!(sent(&mut rx), vec![Command::TogglePlay]);
        assert_eq!(app.playback.status, PlayStatus::Idle, "nothing shown that isn't known");
        // the player's first state: playing
        let item = singularity_proto::Item { uri: "spotify:track:a".into(), name: "Song".into(), duration_ms: 200_000, ..Default::default() };
        let playing = singularity_proto::PlaybackState { item: Some(item), status: PlayStatus::Playing, ..Default::default() };
        app.playback_event(playing.clone());
        assert_eq!(app.playback.status, PlayStatus::Playing);
        // a stale "paused" (from before the first press reached the player) shows paused while the music plays
        let paused = singularity_proto::PlaybackState { status: PlayStatus::Paused, ..playing.clone() };
        app.playback_event(paused.clone());
        // Space now means play: sent as Play, which the playing player ignores; it never pauses the music
        space(&mut app);
        assert_eq!(sent(&mut rx), vec![Command::Play { uri: None }]);
        assert_eq!(app.playback.status, PlayStatus::Playing);
        // a press the player answers otherwise: the answer comes during the hold and nothing after it; once the hold
        // is over the bar shows the answer, not the press
        space(&mut app);
        assert_eq!(sent(&mut rx), vec![Command::Pause]);
        assert_eq!(app.playback.status, PlayStatus::Paused);
        app.playback_event(playing.clone());
        assert_eq!(app.playback.status, PlayStatus::Paused, "held while the answer may be from before the press");
        app.age_play_hold();
        app.tick();
        sent(&mut rx); // (what the frame asks for: lyrics)
        assert_eq!(app.playback.status, PlayStatus::Playing, "the player's last word, once the hold is over");
        // buffering after Play is the player agreeing: no answer held back
        app.playback_event(paused);
        space(&mut app);
        assert_eq!(sent(&mut rx), vec![Command::Play { uri: None }]);
        app.playback_event(singularity_proto::PlaybackState { status: PlayStatus::Buffering, ..playing });
        assert_eq!(app.playback.status, PlayStatus::Buffering);
        app.age_play_hold();
        app.tick();
        sent(&mut rx); // (what the frame asks for: lyrics)
        assert_eq!(app.playback.status, PlayStatus::Buffering);
    }

    /// What the App sent, without the background `CheckSaved` questions (`sent_all` keeps them).
    fn sent(rx: &mut tokio::sync::mpsc::Receiver<singularity_proto::Command>) -> Vec<singularity_proto::Command> {
        sent_all(rx).into_iter().filter(|c| !matches!(c, singularity_proto::Command::CheckSaved { .. })).collect()
    }

    /// A Search answer from the Daemon, as `main.rs` hands it over.
    fn receive_search(app: &mut App, r: singularity_proto::SearchResults) {
        app.search.receive(r);
    }

    /// The search counts as worth remembering (a result was opened or played).
    fn remember_search(app: &mut App, q: &str) {
        let s = app.searching_mut().unwrap();
        assert_eq!(s.query().trim(), q);
        s.remember();
    }

    fn sent_all(rx: &mut tokio::sync::mpsc::Receiver<singularity_proto::Command>) -> Vec<singularity_proto::Command> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn seek_bar(app: &App) -> Rect {
        app.all_hits().iter().find_map(|(_, h)| match h { Hit::Bar(Bar::Seek, r) => Some(*r), _ => None }).unwrap()
    }

    fn mouse(app: &mut App, kind: MouseEventKind, fx: f64, row: u16, precise: bool) {
        app.pointer(MouseEvent { kind, column: fx as u16, row, modifiers: KeyModifiers::NONE }, fx, precise);
    }

    #[test]
    fn dragging_the_seek_bar_shows_a_tooltip_and_seeks_once_on_release() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(240_000);
        render(&mut app, 120, 40);
        let bar = seek_bar(&app);
        let row = bar.y;
        let x0 = bar.x as f64 + 10.5;
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x0, row, false);
        let start = crate::gesture::Held::scrub(&app.gesture).unwrap().value;
        for d in 1..=7 {
            mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x0 + d as f64, row, false);
        }
        assert!(sent(&mut rx).is_empty(), "no seeks while dragging");
        let s = render(&mut app, 120, 40);
        let target = house::time(start + 7000);
        assert!(s.lines().nth(row as usize - 1).unwrap().contains(&format!(" {target} ")), "tooltip with {target} above the bar:\n{s}");
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x0 + 7.0, row, false);
        assert_eq!(sent(&mut rx), vec![Command::Seek { position_ms: start + 7000 }]);
        assert!(app.gesture.is_none());
        assert_eq!(app.display_position(app.playback.timestamp_ms), start + 7000, "bar stays at the target");
    }

    /// The player bar's parts at every width the full layout has: nothing touches, each control's click area holds its
    /// symbol, and the button stands over the middle of the progress line.
    #[test]
    fn the_player_bar_keeps_its_parts_apart_and_its_clicks_on_what_is_drawn() {
        for dur in [201_000, 4_000_000] {
            let (mut app, _rx) = playing_app(dur);
            let i = app.playback.item.as_mut().unwrap();
            (i.name, i.artists, i.album) = ("A Title Longer Than Any Player Bar Has Room For, Even The Widest One".into(), vec!["Nova Drift".into(), "Lumen Fields".into()], Some("Quiet Album".into()));
            i.uri = "spotify:track:1".into();
            for w in crate::mini::MIN_W..=240 {
                let s = render(&mut app, w, 24);
                let rows: Vec<Vec<char>> = s.lines().map(|l| l.chars().collect()).collect();
                let hits = app.all_hits();
                let at = |want: Hit| hits.iter().find_map(|(r, h)| (*h == want).then_some(*r)).unwrap_or_else(|| panic!("{w}: {want:?}\n{s}"));
                let drawn = |r: Rect| (r.x..r.right()).map(|x| rows[r.y as usize][x as usize]).collect::<String>();
                let bar = seek_bar(&app);
                for (act, label) in [(Action::Shuffle, "⇄"), (Action::Previous, "|◄"), (Action::Next, "►|"), (Action::Repeat, "↻")] {
                    assert_eq!(drawn(at(Hit::Action(act))).trim(), label, "{w}\n{s}");
                }
                let button = at(Hit::Action(Action::TogglePlay));
                assert_eq!((drawn(button).trim(), button.width), ("►", 5), "{w}\n{s}");
                assert!((2 * button.x + 5).abs_diff(2 * bar.x + bar.width) <= 1, "{w}: the button over the line's middle\n{s}");
                assert!(drawn(bar).chars().all(|c| "━╸─".contains(c)), "{w}\n{s}");
                // a blank column each side of the line, the length after it whole
                assert!(rows[bar.y as usize][bar.x as usize - 1] == ' ' && rows[bar.y as usize][bar.right() as usize] == ' ', "{w}\n{s}");
                assert!(rows[bar.y as usize].iter().collect::<String>().contains(&format!(" {}", house::time(dur))), "{w}\n{s}");
                // the title ends before the controls, the artists before the time
                assert!(rows[button.y as usize][(w / 4) as usize] == ' ', "{w}\n{s}");
                let volume = hits.iter().find_map(|(_, h)| match h { Hit::Bar(Bar::Volume, r) => Some(*r), _ => None });
                assert_eq!(volume.is_some(), w >= WIDE_BAR, "{w}");
                assert!(volume.is_none_or(|v| v.x > bar.right() + 8), "{w}\n{s}");
            }
        }
    }

    /// Where pictures work the button is one, sent once; under the time that floats over it while dragging it is text.
    #[test]
    fn the_play_button_is_a_picture_where_the_terminal_shows_them() {
        let sent = |app: &mut App| {
            let mut out = vec![];
            app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
            String::from_utf8_lossy(&out).into_owned()
        };
        for (w, h, size) in [(120, 40, "c=5,r=1,"), (40, 5, "c=3,r=1,")] {
            let (mut app, _rx) = playing_app(240_000);
            app.cell_px = Some((10.0, 20.0));
            app.kitty = Some(crate::gfx::Kitty::new(false));
            let s = render(&mut app, w, h);
            let bar = seek_bar(&app);
            assert!(!s.contains('►') || s.matches('►').count() == 1, "only next's\n{s}");
            assert!(sent(&mut app).contains(size), "{w}×{h}");
            if h < 14 {
                continue;
            }
            render(&mut app, w, h);
            assert!(!sent(&mut app).contains(size), "it stays");
            mouse(&mut app, MouseEventKind::Down(MouseButton::Left), bar.x as f64 + bar.width as f64 / 2.0, bar.y, false);
            let s = render(&mut app, w, h);
            assert!(s.lines().nth(bar.y as usize - 1).unwrap().contains(":"), "the time over the button\n{s}");
        }
    }

    #[test]
    fn pixel_pointer_lands_on_the_exact_second() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(240_000);
        render(&mut app, 120, 40);
        let bar = seek_bar(&app);
        // aim for 1:37 with a sub-cell pointer
        let f = 97_000.0 / 240_000.0;
        let fx = bar.x as f64 + 0.5 + f * (bar.width - 1) as f64;
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), fx, bar.y, true);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), fx, bar.y, true);
        assert_eq!(sent(&mut rx), vec![Command::Seek { position_ms: 97_000 }]);
    }

    #[test]
    fn wheel_and_shift_arrows_nudge_one_second_and_coalesce() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(240_000);
        app.playback.position_ms = 60_000;
        app.playback.timestamp_ms = singularity_proto::now_ms();
        render(&mut app, 120, 40);
        let bar = seek_bar(&app);
        for _ in 0..3 {
            mouse(&mut app, MouseEventKind::ScrollUp, bar.x as f64 + 3.5, bar.y, false);
        }
        app.key(KeyEvent::new(KeyCode::Char(','), KeyModifiers::NONE));
        assert_eq!(app.display_position(singularity_proto::now_ms()), 62_000);
        app.tick();
        assert!(sent(&mut rx).is_empty(), "waits for the nudging to settle");
        std::thread::sleep(crate::app::NUDGE_SETTLE + std::time::Duration::from_millis(20));
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::Seek { position_ms: 62_000 }]);
    }

    #[test]
    fn volume_wheel_moves_one_percent() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(240_000);
        app.playback.volume = 50;
        render(&mut app, 160, 40);
        let vbar = app.all_hits().iter().find_map(|(_, h)| match h { Hit::Bar(Bar::Volume, r) => Some(*r), _ => None }).unwrap();
        mouse(&mut app, MouseEventKind::ScrollDown, vbar.x as f64 + 1.5, vbar.y, false);
        assert_eq!(app.display_volume(), 49);
        std::thread::sleep(crate::app::NUDGE_SETTLE + std::time::Duration::from_millis(20));
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::SetVolume { percent: 49 }]);
    }

    #[test]
    fn a_volume_just_set_isnt_undone_by_a_late_update() {
        let (mut app, _rx) = playing_app(240_000);
        app.playback.volume = 50;
        render(&mut app, 160, 40);
        let vbar = app.all_hits().iter().find_map(|(_, h)| match h { Hit::Bar(Bar::Volume, r) => Some(*r), _ => None }).unwrap();
        mouse(&mut app, MouseEventKind::ScrollDown, vbar.x as f64 + 1.5, vbar.y, false);
        std::thread::sleep(crate::app::NUDGE_SETTLE + std::time::Duration::from_millis(20));
        app.tick();
        // the Connect device hasn't reported it yet: an update with the old volume keeps the new one
        let mut late = app.playback.clone();
        late.volume = 50;
        app.playback_event(late.clone());
        assert_eq!(app.display_volume(), 49);
        // confirmed: from then on the player's value is shown as it comes
        late.volume = 49;
        app.playback_event(late.clone());
        late.volume = 30;
        app.playback_event(late);
        assert_eq!(app.display_volume(), 30, "changed elsewhere (the phone): shown");
    }

    // ── Home (#8): recorded, anonymised feed in, state and screen out ──

    fn home_app() -> (App, tokio::sync::mpsc::Receiver<singularity_proto::Command>) {
        let (mut app, rx) = playing_app(200_000);
        let feed: singularity_proto::HomeFeed = serde_json::from_str(include_str!("../tests/fixtures/home.json")).unwrap();
        // a few covers have arrived: solid colours, so the tier is visible in the buffer
        for (i, url) in feed.shelves.iter().flat_map(|s| &s.cards).filter_map(|c| c.image_url.clone()).take(40).enumerate() {
            let c = [(i * 40 % 255) as u8, 90, 160];
            app.covers.insert(&url, image::RgbImage::from_pixel(300, 300, image::Rgb(c)));
        }
        app.hear(singularity_proto::Event::Catalogue(CatalogueStatus::Ready { username: "u".into(), country: "SE".into(), premium: true }));
        app.hear(singularity_proto::Event::Home(feed));
        (app, rx)
    }

    fn card_rect(app: &App, shelf: usize, card: usize) -> Rect {
        try_card_rect(app, shelf, card).unwrap()
    }

    fn try_card_rect(app: &App, shelf: usize, card: usize) -> Option<Rect> {
        app.all_hits().iter().find_map(|(r, h)| (*h == Hit::Card(crate::home::CardRef { shelf, card })).then_some(*r))
    }

    /// Wheel Home down until the Shelf's first Card is on screen.
    fn scroll_to(app: &mut App, shelf: usize) -> Rect {
        let home = app.layout.compute(Rect::new(0, 1, 200, 64 - 5)).rect_of(Widget::Home).unwrap();
        for _ in 0..400 {
            render(app, 200, 64);
            if let Some(r) = try_card_rect(app, shelf, 0).filter(|r| r.height > 2) {
                return r;
            }
            mouse(app, MouseEventKind::ScrollDown, home.x as f64 + 3.5, home.y + 2, false);
        }
        panic!("Shelf {shelf} never came into view");
    }

    #[test]
    fn text_outside_the_buffer_is_left_out_not_a_panic() {
        // (bug hunt A1) a context menu opened low on a tall terminal, then the terminal shrinks
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 5));
        text(&mut buf, 2, 7, 5, "hello", Style::default());
        text(&mut buf, 20, 2, 5, "hello", Style::default());
        text(&mut buf, 8, 1, 5, "hello", Style::default());
        assert_eq!(buf[(9, 1)].symbol(), "e");
        let (mut app, _rx) = home_app();
        render(&mut app, 200, 64);
        app.open_popup(crate::app::Popup::Menu(Menu { at: (20, 58), target: crate::app::Target::Card(crate::home::CardId::of(app.home.as_ref().unwrap(), crate::home::CardRef { shelf: 1, card: 0 }).unwrap()), items: vec![("Play".into(), crate::app::MenuAct::Play); 4], selected: 0 }));
        render(&mut app, 80, 24);
    }

    /// #23: a Card's menu remembered where the Card was drawn, so a Home feed arriving while it was open made the
    /// action run on whatever Card then sat there.
    #[test]
    fn a_card_menu_acts_on_its_card_even_if_home_is_refreshed_while_it_is_open() {
        use singularity_proto::{Card, Shelf};
        let (mut app, _rx) = home_app();
        render(&mut app, 200, 64);
        let feed = app.home.clone().unwrap();
        let mfy = feed.shelves[1].cards[0].uri.clone();
        app.open_menu(crate::home::CardRef { shelf: 1, card: 0 }, None);
        // a new Shelf arrives on top: every Shelf moves down one
        let mut shifted = feed.clone();
        let card = Card { uri: "spotify:album:new".into(), name: "New".into(), subtitle: String::new(), image_url: None, kind: "album".into() };
        shifted.shelves.insert(1, Shelf { id: String::new(), title: "New releases".into(), kind: "shelf".into(), cards: vec![card.clone(), card] });
        app.hear(singularity_proto::Event::Home(shifted.clone()));
        let copy = |app: &App| app.menu().unwrap().items.iter().position(|(l, _)| l == "Copy link").unwrap();
        app.menu_run(copy(&app));
        assert_eq!(app.clipboard.take(), Some(crate::app::web_link(&mfy)), "the Card the menu was opened on");
        // the keyboard selection is still on that Card too
        let sel = app.home_view.sel.unwrap();
        assert_eq!(shifted.shelves[sel.shelf].cards[sel.card].uri, mfy);
        // a Card gone while its menu is open: nothing happens, and the bar says why
        app.open_menu(sel, None);
        let mut gone = shifted.clone();
        gone.shelves[2].cards.remove(0);
        app.hear(singularity_proto::Event::Home(gone));
        app.menu_run(copy(&app));
        assert_eq!(app.clipboard, None);
        assert!(app.toast.as_ref().unwrap().0.contains("isn't here any more"), "{:?}", app.toast);
    }

    #[test]
    fn home_has_search_built_in_and_the_library_does_not() {
        // (D70, D71) the bar on top of Home: a click opens Search; ↑ from the top row then typing searches what was typed
        let (mut app, _rx) = home_app();
        let s = render(&mut app, 200, 64);
        assert!(s.contains("⌕ Search"), "the bar reads Search:\n{s}");
        let lib = app.layout.compute(Rect::new(0, 1, 200, 64 - 5)).rect_of(Widget::Library).unwrap();
        let lib_text = |l: &str| l.chars().skip(lib.x as usize).take(lib.width as usize).collect::<String>();
        assert!(!s.lines().skip(lib.y as usize).take(4).any(|l| lib_text(l).contains("Search")), "no Search row in the library");
        let bar = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::SearchBar).then_some(*r)).expect("a clickable bar");
        click(&mut app, bar.x + 4, bar.y);
        assert_eq!(app.current_page(), crate::app::PageName::Search);
        app.run(Action::GoHome);
        render(&mut app, 200, 64);
        app.focus_on(Widget::Home);
        for k in [KeyCode::Down, KeyCode::Up, KeyCode::Up] {
            app.key(KeyEvent::new(k, KeyModifiers::NONE));
        }
        assert!(app.home_view.on_bar);
        for c in "nova".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(app.searching().map(|s| s.query()), Some("nova"));
    }

    /// #55: Home in the contact sheet's small Panes. The tiny one (20×6) had no search bar: it keeps a search line (the
    /// bar without the blank row under it) that a click opens Search from. In the narrow and short Homes the shortcuts'
    /// covers sat on top of each other: a blank row now follows each line. A medium (the owner's pick) or large Home is
    /// as before: the bar, a blank row, a tight grid.
    #[test]
    fn small_homes_keep_a_search_line_and_space_their_shortcuts() {
        use crate::layout::{Axis, Node, Size};
        let (mut app, _rx) = home_app();
        let home_rect = |app: &App| app.layout.compute(Rect::new(0, 1, 200, 64 - 5)).rect_of(Widget::Home).unwrap();
        let bar = |app: &App| app.all_hits().iter().find_map(|(r, h)| (*h == Hit::SearchBar).then_some(*r));
        // the shortcut tiles of the first column, top to bottom
        let column = |app: &App| {
            let mut tiles: Vec<Rect> = app.all_hits().iter().filter(|(_, h)| matches!(h, Hit::Card(c) if c.shelf == 0)).map(|(r, _)| *r).collect();
            let x = tiles.iter().map(|r| r.x).min().unwrap_or(0);
            tiles.retain(|r| r.x == x);
            tiles.sort_by_key(|r| r.y);
            tiles
        };
        let s = render(&mut app, 200, 64);
        let home = home_rect(&app);
        assert_eq!(bar(&app).map(|b| b.y), Some(home.y + 1), "a large Home's bar");
        let tiles = column(&app);
        assert_eq!(tiles[0].y, home.y + 3, "a blank row under the bar\n{s}");
        assert!(tiles.len() > 1 && tiles.windows(2).all(|p| p[0].bottom() == p[1].y), "a large Home's grid stays tight: {tiles:?}");
        // medium 60×20: unchanged too
        let top = Node::split(Axis::Horizontal, Size::Cells(60), Node::pane(Widget::Home), Node::pane(Widget::Library));
        app.layout = Node::split(Axis::Vertical, Size::Cells(20), top, Node::pane(Widget::Queue)).into();
        let s = render(&mut app, 200, 64);
        let home = home_rect(&app);
        assert_eq!(bar(&app).map(|b| b.y), Some(home.y + 1), "a medium Home's bar");
        let tiles = column(&app);
        assert_eq!(tiles[0].y, home.y + 3, "a blank row under the bar\n{s}");
        assert!(tiles.len() > 1 && tiles.windows(2).all(|p| p[0].bottom() == p[1].y), "a medium Home's grid stays tight: {tiles:?}");
        for (w, h) in [(20, 6), (24, 30), (100, 8)] {
            let top = Node::split(Axis::Horizontal, Size::Cells(w), Node::pane(Widget::Home), Node::pane(Widget::Library));
            app.layout = Node::split(Axis::Vertical, Size::Cells(h), top, Node::pane(Widget::Queue)).into();
            let s = render(&mut app, 200, 64);
            let home = home_rect(&app);
            assert_eq!((home.width, home.height), (w, h));
            let pane = s.lines().skip(home.y as usize).take(h as usize).map(|l| l.chars().skip(home.x as usize).take(w as usize).collect::<String>()).collect::<Vec<_>>().join("\n");
            let b = bar(&app).unwrap_or_else(|| panic!("{w}×{h}: no search bar\n{pane}"));
            assert_eq!(b.y, home.y + 1, "{w}×{h}");
            assert!(pane.lines().nth(1).unwrap().contains("⌕ Search"), "{w}×{h}\n{pane}");
            let tiles = column(&app);
            assert!(!tiles.is_empty(), "{w}×{h}: a shortcut in view\n{pane}");
            assert!(tiles[0].y > b.y, "{w}×{h}");
            assert!(tiles.windows(2).all(|p| p[0].bottom() < p[1].y), "{w}×{h}: the covers touch: {tiles:?}\n{pane}");
        }
        // the tiny Home's line opens Search like the bar does
        let top = Node::split(Axis::Horizontal, Size::Cells(20), Node::pane(Widget::Home), Node::pane(Widget::Library));
        app.layout = Node::split(Axis::Vertical, Size::Cells(6), top, Node::pane(Widget::Queue)).into();
        render(&mut app, 200, 64);
        let b = bar(&app).unwrap();
        click(&mut app, b.x + 3, b.y);
        assert_eq!(app.current_page(), crate::app::PageName::Search);
    }

    #[test]
    fn home_snapshot_shows_shortcuts_shelves_and_covers() {
        let (mut app, _rx) = home_app();
        let s = render(&mut app, 200, 64);
        for part in ["Liked Songs", "Daily Mix 1", "Made For You"] {
            assert!(s.contains(part), "missing {part:?}:\n{s}");
        }
        assert!(s.contains('▀'), "covers drawn as half-blocks in the cell tier");
        assert!(s.contains('›'), "long Shelves can scroll sideways");
        // never a Card cut in half at the bottom
        let home = app.layout.compute(Rect::new(0, 1, 200, 64 - 5)).rect_of(Widget::Home).unwrap();
        assert!(app.all_hits().iter().all(|(r, h)| !matches!(h, Hit::Card(_)) || r.bottom() < home.bottom()));
    }

    #[test]
    fn switching_theme_retints_covers_at_once() {
        let (mut app, _rx) = home_app();
        let card = |app: &mut App| {
            render(app, 200, 64);
            let r = card_rect(app, 1, 0);
            let mut t = Terminal::new(TestBackend::new(200, 64)).unwrap();
            t.draw(|f| frame(f, app)).unwrap();
            match t.backend().buffer()[(r.x + r.width / 2, r.y + 2)].fg {
                ratatui::style::Color::Rgb(r, g, b) => (r, g, b),
                c => panic!("{c:?}"),
            }
        };
        let real = card(&mut app);
        assert!(app.art_tint.is_none(), "Singularity keeps real colours");
        assert!(app.set_theme("terminal-amber"));
        let amber = card(&mut app);
        assert!(app.art_tint.is_some() && amber != real && amber.0 >= amber.1 && amber.1 >= amber.2, "amber: {amber:?}");
        // and back off with `ui.tint_art = false`
        app.config.ui.tint_art = false;
        assert_eq!(card(&mut app), real);
    }

    #[test]
    fn home_scrolls_by_lines_to_the_feed_tail() {
        let (mut app, _rx) = home_app();
        render(&mut app, 200, 64);
        scroll_to(&mut app, 31);
        app.feed_view().scroll_lines(1000);
        let s = render(&mut app, 200, 64);
        assert!(s.contains("Feed pick 20"), "the feed tail is reachable:\n{s}");
        assert!(s.contains('♪'), "covers still loading show a placeholder");
        assert!(s.contains("Because you"), "feed Cards carry their section title");
        assert!(!s.contains("Liked Songs"));
    }

    #[test]
    fn the_main_panes_arrows_go_back_and_forward() {
        let (mut app, _rx) = home_app();
        render(&mut app, 200, 64);
        assert!(!app.all_hits().iter().any(|(_, h)| matches!(h, Hit::History(_))), "no history yet: no arrows");
        let r = card_rect(&app, 1, 0);
        click(&mut app, r.x + 2, r.y + 1);
        render(&mut app, 200, 64);
        let back = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::History(-1)).then_some(*r)).expect("← shown with history");
        // at the right end of the title, where every Pane keeps its arrows (D44)
        let home = app.layout.compute(Rect::new(0, 1, 200, 64 - 5)).rect_of(Widget::Home).unwrap();
        assert!(back.x > home.x + home.width / 2, "{back:?} in {home:?}");
        assert!(render(&mut app, 200, 64).contains("← →"));
        assert!(app.list_view().is_some());
        click(&mut app, back.x + 1, back.y);
        assert!(app.list_view().is_none() && app.forward.len() == 1, "back on Home");
        render(&mut app, 200, 64);
        let fwd = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::History(1)).then_some(*r)).expect("▸ shown");
        click(&mut app, fwd.x, fwd.y);
        assert!(app.list_view().is_some_and(|v| v.uri == "spotify:playlist:mfy1"), "forward again");
    }

    /// D88: the main Pane shows one page at a time, holding its view. Through a list, Search, an artist page, Stats
    /// and Settings and back to Home, a key reaches only the page shown, and a page left leaves no view behind: back on
    /// a list or Search finds it as it was, Home where it was; an artist page and Settings start fresh, Stats on the
    /// period it was left on (Q84).
    #[test]
    fn a_page_holds_its_view_and_keys_reach_only_the_page_shown() {
        use singularity_proto::{ArtistPage, SearchResults, Shelf, StatsPeriod, TrackPage, TrackRow};
        let (mut app, _rx) = home_app();
        for p in StatsPeriod::ALL {
            app.stats.insert(p, seeded_stats(p));
        }
        let list = "spotify:playlist:p";
        let rows = |n: usize| (0..n).map(|i| TrackRow { uri: format!("spotify:track:{i}"), name: format!("Song {i}"), playable: true, ..Default::default() }).collect::<Vec<_>>();
        app.track_page(TrackPage { uri: list.into(), offset: 0, total: 20, tracks: rows(20), header: None });
        let shelves = app.home.as_ref().unwrap().shelves.iter().take(3).cloned().collect::<Vec<Shelf>>();
        app.artist_page(ArtistPage { uri: "spotify:artist:a".into(), name: "Nova Drift".into(), shelves, ..Default::default() });
        // what each page's view says (None: not shown); Search's words, highlighted song and results stay beside it
        let marks = |app: &App| {
            [
                format!("{:?}", app.home_view.sel),
                format!("{:?}", app.open.view(list).map(|v| v.sel)),
                format!("{:?}", app.page.artist().map(|a| a.shelves.sel)),
                format!("{:?}", app.page.stats().map(|v| (v.period, v.sel))),
                format!("{:?}", app.page.settings().map(|v| v.sel)),
                format!("{:?} {:?} {:?}", app.search.query(), app.search.track_sel, app.search.results().map(|r| r.tracks.len())),
            ]
        };
        let names = ["Home", "the list", "the artist page", "Stats", "Settings", "Search"];
        // ↓ on the page shown moves its highlight, and nothing else
        let down = |app: &mut App, at: usize, seen: &mut [Option<[String; 6]>; 6]| {
            render(app, 200, 64);
            let before = marks(app);
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            render(app, 200, 64);
            let after = marks(app);
            for i in 0..6 {
                assert_eq!(before[i] != after[i], i == at, "↓ on {}: {} {} → {}", names[at], names[i], before[i], after[i]);
            }
            seen[at] = Some(after);
        };
        let mut seen: [Option<[String; 6]>; 6] = Default::default();
        down(&mut app, 0, &mut seen);
        app.open(list, "P", "", "playlist");
        down(&mut app, 1, &mut seen);
        app.run(Action::Search);
        for c in "nova".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        receive_search(&mut app, SearchResults { query: "nova".into(), tracks: rows(5), ..Default::default() });
        down(&mut app, 5, &mut seen);
        let search_left = seen[5].as_ref().unwrap()[5].clone();
        assert_eq!(search_left, format!("{:?} {:?} {:?}", "nova", Some(0usize), Some(5usize)));
        app.open("spotify:artist:a", "Nova Drift", "", "artist");
        down(&mut app, 2, &mut seen);
        app.run(Action::Stats);
        down(&mut app, 3, &mut seen);
        // the next period: Stats comes back on it
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        let period = app.page.stats().unwrap().period;
        assert_eq!(period, StatsPeriod::Month);
        app.run(Action::Settings);
        down(&mut app, 4, &mut seen);
        // a key Settings doesn't use goes nowhere: it used to open a menu for the Card highlighted on Home
        app.key(KeyEvent::new(KeyCode::F(10), KeyModifiers::NONE));
        assert!(app.popup.is_none(), "{:?}", app.modal());
        let fresh = [None, None, Some(format!("{:?}", Some(None::<crate::home::CardRef>))), Some(format!("{:?}", Some((period, 0usize)))), Some(format!("{:?}", Some(0usize))), None];
        for at in [3, 2, 5, 1, 0] {
            app.run(Action::Back);
            let now = marks(&app);
            // where it was left (after its ↓), or fresh
            let want = fresh[at].clone().unwrap_or_else(|| seen[at].as_ref().unwrap()[at].clone());
            assert_eq!(now[at], want, "back on {}", names[at]);
            down(&mut app, at, &mut seen);
        }
        assert!(matches!(app.page, Page::Home) && app.forward.len() == 5);
    }

    #[test]
    fn clicking_a_card_opens_its_list_and_play_plays_it() {
        use singularity_proto::Command;
        let (mut app, mut rx) = home_app();
        render(&mut app, 200, 64);
        let r = card_rect(&app, 1, 0);
        click(&mut app, r.x + 2, r.y + 1);
        // never plays on a click: the list opens in the main Pane
        assert_eq!(sent(&mut rx), vec![Command::GetTracks { uri: "spotify:playlist:mfy1".into() }]);
        assert_eq!(app.focused(), Some(Widget::Home));
        let s = render(&mut app, 200, 64);
        assert!(s.contains("Daily Mix 1") && s.contains("▶ Play"), "{s}");
        let play = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::PlayView).then_some(*r)).unwrap();
        click(&mut app, play.x + 2, play.y);
        assert_eq!(sent(&mut rx), vec![Command::Play { uri: Some("spotify:playlist:mfy1".into()) }]);
        // Esc is back to Home, where it was
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.list_view().is_none());
    }

    #[test]
    fn home_shelves_scroll_sideways_with_shift_wheel() {
        let (mut app, _rx) = home_app();
        render(&mut app, 200, 64);
        let rad = scroll_to(&mut app, 2);
        app.pointer(MouseEvent { kind: MouseEventKind::ScrollDown, column: rad.x + 1, row: rad.y + 1, modifiers: KeyModifiers::SHIFT }, rad.x as f64 + 1.5, false);
        render(&mut app, 200, 64);
        assert_eq!(card_rect(&app, 2, 1).x, rad.x, "the Shelf moved one Card left");
    }

    #[test]
    fn arrows_browse_home_and_enter_opens() {
        use singularity_proto::Command;
        let (mut app, mut rx) = home_app();
        app.focus_on(Widget::Home);
        render(&mut app, 200, 64);
        let key = |app: &mut App, c| app.key(KeyEvent::new(c, KeyModifiers::NONE));
        key(&mut app, KeyCode::Down); // selects the first Card
        key(&mut app, KeyCode::Right);
        key(&mut app, KeyCode::Enter);
        assert_eq!(sent(&mut rx), vec![Command::GetTracks { uri: "spotify:playlist:mix1".into() }]);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        // Shift+arrows still seek while Home has focus
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        assert_eq!(app.display_position(singularity_proto::now_ms()), 5000);
    }

    /// D93 (review of #213): keys never act on a Card that can't be seen. The wheel scrolls the Shelves by lines; a lit
    /// Card the view leaves goes to the nearest Card on show, and Enter opens that one.
    #[test]
    fn a_card_the_wheel_scrolls_away_hands_its_highlight_to_one_on_show() {
        let (mut app, mut rx) = home_app();
        app.focus_on(Widget::Home);
        render(&mut app, 200, 64);
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        let first = app.home_view.sel.expect("the first Card lit");
        let home = app.layout.compute(Rect::new(0, 1, 200, 64 - 5)).rect_of(Widget::Home).unwrap();
        let mut moved = false;
        for notch in 0..40 {
            mouse(&mut app, MouseEventKind::ScrollDown, home.x as f64 + 3.5, home.y + 2, false);
            render(&mut app, 200, 64);
            let lit = app.home_view.sel.expect("a Card stays lit");
            let r = try_card_rect(&app, lit.shelf, lit.card).unwrap_or_else(|| panic!("notch {notch}: the lit Card {lit:?} isn't drawn"));
            assert!(r.y > home.y && r.bottom() < home.bottom(), "notch {notch}: the lit Card at {r:?} is cut off by {home:?}");
            moved |= lit != first;
        }
        assert!(app.home_view.offset > 0 && moved, "the Shelves scrolled and the highlight came along");
        let lit = app.home_view.sel.unwrap();
        let uri = app.home.as_ref().unwrap().shelves[lit.shelf].cards[lit.card].uri.clone();
        sent(&mut rx);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(format!("{:?}", sent(&mut rx)).contains(&uri), "Enter opens the Card on show, {uri}");
    }

    #[test]
    fn right_click_menu_offers_play_go_to_and_copy_link() {
        let (mut app, mut rx) = home_app();
        render(&mut app, 200, 64);
        let r = scroll_to(&mut app, 3);
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: r.x + 1, row: r.y + 1, modifiers: KeyModifiers::NONE });
        let s = render(&mut app, 200, 64);
        assert!(s.contains("Play") && s.contains("Go to album") && s.contains("Copy link"), "{s}");
        let link = s.lines().position(|l| l.contains("Copy link")).unwrap() as u16;
        let col = s.lines().nth(link as usize).unwrap().chars().position(|c| c == 'C').unwrap() as u16;
        click(&mut app, col, link);
        assert!(app.menu().is_none());
        assert_eq!(app.clipboard.as_deref(), Some("https://open.spotify.com/album/rp0"));
        assert!(sent(&mut rx).is_empty());
    }

    #[test]
    fn pixel_tier_places_covers_and_steps_down_under_popups() {
        let (mut app, _rx) = home_app();
        app.kitty = Some(crate::gfx::Kitty::new(false));
        app.cell_px = Some((10.0, 20.0));
        let s = render(&mut app, 200, 64);
        assert!(!s.contains('▀'), "no half-blocks when kitty draws the covers");
        let mut out = vec![];
        app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.matches("a=t,").count() >= 10 && out.contains("a=p,"), "covers transmitted and placed");
        // the palette covers the middle of Home: those covers become half-blocks, the rest stay pixels
        app.run(Action::Palette);
        let s = render(&mut app, 200, 64);
        assert!(s.contains('▀'));
        let mut out = vec![];
        app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("a=d,d=i") && !out.contains("a=t,"), "hidden placements removed, nothing re-sent");
    }

    #[test]
    fn in_kitty_popups_cover_images_instead_of_turning_them_into_blocks() {
        let (mut app, _rx) = home_app();
        let mut k = crate::gfx::Kitty::new(false);
        k.below_backgrounds = true;
        app.kitty = Some(k);
        app.cell_px = Some((10.0, 20.0));
        let flush = |app: &mut App| {
            let mut out = vec![];
            app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        render(&mut app, 200, 64);
        let first = flush(&mut app);
        assert!(first.contains("a=p,") && first.contains("z=-1073741825"), "placed under cell backgrounds");
        let on_top = first.split("\x1b[").filter(|s| s.contains(",z=-1,"));
        assert!(on_top.map(|s| s.split(';').next().unwrap().parse::<u16>().unwrap()).all(|y| y > 59), "only the player bar's own: {first:.900}");
        // the cells under a cover let it show: the terminal's default background
        let card = card_rect(&app, 1, 0);
        let mut t = Terminal::new(TestBackend::new(200, 64)).unwrap();
        t.draw(|f| frame(f, &mut app)).unwrap();
        assert_eq!(t.backend().buffer()[(card.x + 1, card.y + 1)].bg, ratatui::style::Color::Reset);
        // the palette opens over Home: no half-blocks, nothing removed or re-sent; the palette's cells hide them
        app.run(Action::Palette);
        let s = render(&mut app, 200, 64);
        assert!(!s.contains('▀'), "no step-down to half-blocks");
        let out = flush(&mut app);
        assert!(!out.contains("a=d,d=i") && !out.contains("a=t,"), "{out}");
        let mut t = Terminal::new(TestBackend::new(200, 64)).unwrap();
        t.draw(|f| frame(f, &mut app)).unwrap();
        let pal = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::PaletteItem(0)).then_some(*r)).unwrap();
        // …and not one kitty takes for its default: pure black (its usual background) would let the covers through
        let bg = t.backend().buffer()[(pal.x + 2, pal.y + 1)].bg;
        assert!(bg != ratatui::style::Color::Reset && bg != app.theme.bg.color(), "{bg:?}");
    }

    /// #40 review: during a drag nothing but the target's frame, its label and the chip may change. Over covers on the
    /// pixel tier (Ghostty: images over cell backgrounds) the chip and the label used to count as popups, so the covers
    /// under them stepped down to half-blocks the moment they passed: flicker. Now every frame of a drag draws the same
    /// cells everywhere else, and the images are cut around the chip and the label instead.
    #[test]
    fn a_drag_over_covers_changes_nothing_but_the_highlight_and_the_chip() {
        let (mut app, _rx) = home_app();
        app.kitty = Some(crate::gfx::Kitty::new(false));
        app.cell_px = Some((10.0, 20.0));
        let (w, h) = (200u16, 64u16);
        let frame = |app: &mut App| {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| frame(f, app)).unwrap();
            app.kitty.as_mut().unwrap().flush(&mut vec![]).unwrap();
            t.backend().buffer().clone()
        };
        frame(&mut app);
        let body = app.pane_area();
        let c = app.layout.compute(body);
        let (q, home) = (c.rect_of(Widget::Queue).unwrap(), c.rect_of(Widget::Home).unwrap());
        let mouse = |app: &mut App, kind, x, y| app.mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), q.x + 3, q.y);
        // the cells a frame may change: the target's frame, its label and the chip
        let marks = |app: &App| -> Vec<Rect> {
            let Some((target, chip)) = app.drag_marks() else { return vec![] };
            let chip_r = app.chip_rect(Rect::new(0, 0, w, h), &chip);
            let mut v: Vec<Rect> = chip_r.into_iter().collect();
            if let Some((id, label)) = target {
                // (where the Panes are now: the drag turned Arrange mode on, which makes room for the Tray, Q39)
                let r = app.layout.compute(app.pane_area()).rect(id).unwrap();
                v.extend([Rect::new(r.x, r.y, r.width, 1), Rect::new(r.x, r.bottom() - 1, r.width, 1), Rect::new(r.x, r.y, 1, r.height), Rect::new(r.right() - 1, r.y, 1, r.height)]);
                v.extend(crate::arrange::label_rect(r, &label, chip_r, app.label_row(id)));
            }
            v
        };
        let mut frames: Vec<(Buffer, Vec<Rect>)> = vec![];
        // across Home's covers, a cell at a time, and on into the library
        let path = (0..40u16).map(|i| (home.x + 4 + i * 3, home.y + 6 + i / 3)).chain([(5, 20)]);
        for (x, y) in path {
            mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, y);
            let buf = frame(&mut app);
            if let Some((_, chip)) = app.drag_marks() {
                let r = app.chip_rect(Rect::new(0, 0, w, h), &chip).unwrap();
                assert!(app.kitty.as_ref().unwrap().holes.contains(&r), "images are cut around the chip");
            }
            frames.push((buf, marks(&app)));
        }
        let free = |x: u16, y: u16, ms: &[Rect]| !ms.iter().any(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom());
        for (n, pair) in frames.windows(2).enumerate() {
            let ((a, ma), (b, mb)) = (&pair[0], &pair[1]);
            for y in 0..h {
                for x in 0..w {
                    if free(x, y, ma) && free(x, y, mb) {
                        let (p, q) = (&a[(x, y)], &b[(x, y)]);
                        assert!(p.symbol() == q.symbol() && p.fg == q.fg && p.bg == q.bg, "frame {n}→{}: ({x}, {y}) changed from {p:?} to {q:?}", n + 1);
                    }
                }
            }
            assert!(!(0..h).any(|y| (0..w).any(|x| b[(x, y)].symbol() == "▀")), "no cover stepped down to half-blocks");
        }
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 5, 20);
    }

    #[test]
    fn part_visible_rows_are_drawn_cropped_in_both_tiers() {
        // cell tier: scrolled 3 lines into the first Shelf, its covers' lower rows still show
        let (mut app, _rx) = home_app();
        render(&mut app, 200, 64);
        let first_shelf = app.home_view.rows.iter().position(|r| r.kind == crate::home::RowKind::Shelf).unwrap();
        let shelf_y: u16 = app.home_view.rows.iter().take(first_shelf).map(|r| r.height).sum();
        app.home_view.offset = shelf_y + 3;
        render(&mut app, 200, 64);
        let r = card_rect(&app, 1, 0);
        let home = app.layout.compute(Rect::new(0, 1, 200, 64 - 5)).rect_of(Widget::Home).unwrap();
        // the feed starts under the search bar and its blank line (D70)
        assert_eq!(r.y, home.y + 3, "the Card is clipped at the feed's top, not dropped");
        // pixel tier: the same cover placed with a crop of its lower part
        app.kitty = Some(crate::gfx::Kitty::new(false));
        app.cell_px = Some((10.0, 20.0));
        render(&mut app, 200, 64);
        let mut out = vec![];
        app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        // the Shelf's title line plus 3 cover lines are above: 2 cover lines (40 px) cut off the top
        assert!(out.contains(",x=0,y=40,"), "a cropped placement: {}", &out[..out.len().min(300)]);
    }

    // ── Library (#9) ──

    fn library_app() -> (App, tokio::sync::mpsc::Receiver<singularity_proto::Command>) {
        use singularity_proto::{Library, LibraryItem};
        let (mut app, rx) = playing_app(200_000);
        let item = |uri: &str, name: &str, kind: &str, depth| LibraryItem { uri: uri.into(), name: name.into(), subtitle: String::new(), kind: kind.into(), image_url: None, depth, own: false, authors: vec![] };
        app.hear(singularity_proto::Event::Library(Library {
            items: vec![
                item("spotify:collection", "Liked Songs", "liked", 0),
                item("spotify:user:u:folder:f", "Moods", "folder", 0),
                item("spotify:playlist:p", "Night Drive", "playlist", 1),
                item("spotify:album:a", "Quiet Orbit", "album", 0),
            ],
        }));
        (app, rx)
    }

    fn page(offset: u32, n: u32, total: u32) -> singularity_proto::TrackPage {
        let tracks = (offset..offset + n)
            .map(|i| singularity_proto::TrackRow {
                uri: format!("spotify:track:t{i}"),
                name: format!("Song {:04}", total - i), // reverse alphabetical, so sorting visibly reorders
                artists: vec![if i % 2 == 0 { "Nova Drift".into() } else { "Mira Vale".into() }],
                album: "Album".into(),
                added_at: Some("2025-01-01T00:00:00Z".into()),
                duration_ms: 180_000 + i as u64,
                playable: true,
                ..Default::default()
            })
            .collect();
        singularity_proto::TrackPage { uri: "spotify:collection".into(), offset, total, tracks, header: None }
    }

    fn side_rect(app: &App, row: usize) -> Rect {
        app.all_hits().iter().find_map(|(r, h)| (*h == Hit::Side(row)).then_some(*r)).unwrap()
    }

    #[test]
    fn sidebar_lists_the_library_with_folders_indented() {
        let (mut app, _rx) = library_app();
        let s = render(&mut app, 160, 48);
        for part in ["⌂  Home", "♥  Liked Songs", "▸  Moods", "≡  Night Drive", "◎  Quiet Orbit"] {
            assert!(s.contains(part), "missing {part:?}\n{s}");
        }
        let moods = side_rect(&app, 2);
        let line = s.lines().nth(moods.y as usize + 1).unwrap();
        assert!(line.find('≡').unwrap() > s.lines().nth(moods.y as usize).unwrap().find('▸').unwrap(), "the playlist sits inside the folder");
    }

    #[test]
    fn sidebar_rows_show_a_miniature_cover_once_it_has_arrived() {
        let (mut app, _rx) = library_app();
        let url = "https://i.scdn.co/image/night";
        app.library.as_mut().unwrap().items[2].image_url = Some(url.into());
        let s = render(&mut app, 160, 48);
        assert!(s.contains("≡  Night Drive"), "the glyph while the cover loads\n{s}");
        app.covers.insert(url, image::RgbImage::from_pixel(64, 64, image::Rgb([200, 40, 90])));
        let mut t = Terminal::new(TestBackend::new(160, 48)).unwrap();
        t.draw(|f| frame(f, &mut app)).unwrap();
        let row = side_rect(&app, 3);
        let buf = t.backend().buffer().clone();
        let x = (row.x..row.right()).find(|&x| buf[(x, row.y)].symbol() == "▀").expect("a half-block cover");
        assert_eq!(buf[(x, row.y)].fg, ratatui::style::Color::Rgb(200, 40, 90));
        assert_eq!(buf[(x + 1, row.y)].symbol(), "▀", "two cells wide");
        let line: String = (row.x..row.right()).map(|x| buf[(x, row.y)].symbol().to_string()).collect();
        assert!(line.contains("▀▀ Night Drive") && !line.contains('≡'), "{line}");
    }

    #[test]
    fn liked_songs_load_progressively_and_play_from_the_clicked_track() {
        use singularity_proto::Command;
        let (mut app, mut rx) = library_app();
        render(&mut app, 160, 48);
        let r = side_rect(&app, 1);
        click(&mut app, r.x + 3, r.y);
        assert_eq!(sent(&mut rx), vec![Command::GetTracks { uri: "spotify:collection".into() }]);
        app.track_page(page(0, 100, 3000));
        let s = render(&mut app, 160, 48);
        assert!(s.contains("Liked Songs") && s.contains("loading 100/3000"), "{s}");
        // the rest streams in; the list stays usable meanwhile
        for off in (100..3000).step_by(100) {
            app.track_page(page(off, 100, 3000));
        }
        let s = render(&mut app, 160, 48);
        assert!(s.contains("3000 songs") && !s.contains("loading"));
        // double-click the third row
        let row = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::Track(2)).then_some(*r)).unwrap();
        click(&mut app, row.x + 5, row.y);
        click(&mut app, row.x + 5, row.y);
        assert_eq!(sent(&mut rx), vec![Command::PlayFrom { context_uri: "spotify:collection".into(), index: 2, track_uri: Some("spotify:track:t2".into()) }]);
    }

    #[test]
    fn sorted_and_filtered_rows_still_play_from_their_place_in_the_list() {
        use singularity_proto::Command;
        let (mut app, mut rx) = library_app();
        render(&mut app, 160, 48);
        let r = side_rect(&app, 1);
        click(&mut app, r.x + 3, r.y);
        sent(&mut rx);
        app.track_page(page(0, 50, 50));
        render(&mut app, 160, 48);
        // sort by title via the header
        let title = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::SortCol(crate::tracks::Col::Title)).then_some(*r)).unwrap();
        click(&mut app, title.x, title.y);
        let s = render(&mut app, 160, 48);
        assert!(s.contains("Title ↑"));
        // type-to-filter: "/" then text
        let key = |app: &mut App, c| app.key(KeyEvent::new(c, KeyModifiers::NONE));
        key(&mut app, KeyCode::Char('/'));
        for c in "mira".chars() {
            key(&mut app, KeyCode::Char(c));
        }
        key(&mut app, KeyCode::Enter);
        let s = render(&mut app, 160, 48);
        assert!(s.contains("filter: mira") && s.contains("(25 shown)"), "{s}");
        assert!(!s.contains("Nova Drift"));
        // the first row now is the alphabetically first Mira Vale song: Song 0001 = t49
        key(&mut app, KeyCode::Enter);
        assert_eq!(sent(&mut rx), vec![Command::PlayFrom { context_uri: "spotify:collection".into(), index: 49, track_uri: Some("spotify:track:t49".into()) }]);
        // Backspace goes back to Home
        key(&mut app, KeyCode::Backspace);
        assert!(app.list_view().is_none());
    }

    #[test]
    fn spectrum_frames_light_the_fft_and_loudness_panes() {
        let mut app = App::new(None);
        for i in 0..60u32 {
            let bands = (0..64).map(|b| ((b * 4 + i as usize) % 255) as u8).collect();
            app.meters.push(singularity_proto::SpectrumFrame { bands, level: 180, vu: [220, 200], beat: i % 15 == 0, out_level: 180, out_vu: [220, 200], out_bands: [200; 3] });
        }
        let s = render(&mut app, 160, 48);
        let slots = app.layout.compute(Rect::new(0, 1, 160, 48 - 5));
        let pane = |w: Widget| slots.rect_of(w).unwrap();
        let region = |r: Rect| s.lines().skip(r.y as usize + 1).take(r.height as usize - 2).map(|l| l.chars().skip(r.x as usize + 1).take(r.width as usize - 2).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(region(pane(Widget::Fft)).contains('█'), "{}", region(pane(Widget::Fft)));
        let loud = region(pane(Widget::Loudness));
        assert!(loud.starts_with(" L ▬") && loud.contains('█'), "{loud}");
        // the loudness Pane follows the real output level, not the gained one
        app.meters = Default::default();
        app.meters.push(singularity_proto::SpectrumFrame { bands: vec![200; 64], level: 230, vu: [230, 230], out_vu: [20, 20], ..Default::default() });
        let s = render(&mut app, 160, 48);
        let loud = s.lines().nth(pane(Widget::Loudness).y as usize + 1).unwrap().chars().skip(pane(Widget::Loudness).x as usize + 1).take(pane(Widget::Loudness).width as usize - 2).collect::<String>();
        assert!(loud.matches('▬').count() <= 3, "a quiet output shows a short meter: {loud}");
    }

    #[test]
    fn the_well_cycles_looks_and_sends_animated_frames_in_the_pixel_tier() {
        let mut app = App::new(None);
        let s = render(&mut app, 160, 48);
        assert!(s.contains("gravity well") && s.contains("◂ Inferno ▸"));
        app.key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        assert!(render(&mut app, 160, 48).contains("◂ Gargantua ▸"));
        let well = app.layout.compute(Rect::new(0, 1, 160, 48 - 5)).rect_of(Widget::Well).unwrap();
        click(&mut app, well.x + well.width / 2, well.y + well.height / 2);
        assert!(render(&mut app, 160, 48).contains("◂ M87* ▸") && app.is_focused(Widget::Well));
        // pixel tier: one animated frame per draw, covering the well's inside
        app.kitty = Some(crate::gfx::Kitty::new(false));
        app.cell_px = Some((10.0, 20.0));
        render(&mut app, 160, 48);
        let mut out = vec![];
        app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        // (the CPU renderer caps the resolution; the terminal scales it into the cells)
        assert!(out.contains("a=T,f=32,o=z,i=2,") && out.contains(&format!("p=1,c={},r={},C=1,z=-1", well.width - 4, well.height - 2)), "{}", &out[..out.len().min(200)]);
    }

    #[test]
    fn a_wide_well_letterboxes_its_picture_and_keeps_its_pane() {
        // the well across the whole width, 20 rows tall: its Pane stays where the floor plan puts it, the frame round
        // all of it, and the picture is 4:3 (48 cells over 18 rows), centred
        use crate::layout::{Axis, Node, Size};
        let mut app = App::new(None);
        app.layout = Node::split(Axis::Vertical, Size::Cells(20), Node::pane(Widget::Well), Node::pane(Widget::Home)).into();
        app.kitty = Some(crate::gfx::Kitty::new(false));
        app.cell_px = Some((10.0, 20.0));
        let s = render(&mut app, 160, 48);
        let well = app.layout.compute(Rect::new(0, 1, 160, 48 - 5)).rect_of(Widget::Well).unwrap();
        assert_eq!(well.width, 160, "the Pane is not reshaped");
        assert!(s.lines().nth(well.y as usize).unwrap().contains("gravity well"));
        let mut out = vec![];
        app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("p=1,c=48,r=18,C=1,z=-1"), "{}", &out[..out.len().min(300)]);
        let hole = app.hole_at.expect("the hole is drawn");
        assert_eq!((hole.cx, hole.well), (80.0, well), "centred in the Pane");
        // a click beside the picture is still on the well
        click(&mut app, 3, well.y + 10);
        assert!(app.is_focused(Widget::Well));
    }

    #[test]
    fn the_wheel_moves_the_highlight_anywhere_over_a_list_and_the_library() {
        let mut app = App::new(None);
        app.open.put_view(crate::tracks::TrackView::new("spotify:playlist:p", "P"));
        app.page = Page::List { uri: "spotify:playlist:p".into(), title: "P".into(), subtitle: String::new() };
        let rows = (0..80)
            .map(|i| singularity_proto::TrackRow {
                uri: format!("spotify:track:{i}"),
                name: format!("Song {i}"),
                artists: vec!["Nova Drift".into()],
                artist_uris: vec!["spotify:artist:n".into()],
                album: "Album".into(),
                album_uri: Some("spotify:album:a".into()),
                playable: true,
                ..Default::default()
            })
            .collect();
        app.track_page(singularity_proto::TrackPage { uri: "spotify:playlist:p".into(), offset: 0, total: 80, tracks: rows, header: None });
        app.hear(singularity_proto::Event::Library(singularity_proto::Library {
            items: (0..60).map(|i| singularity_proto::LibraryItem { uri: format!("spotify:playlist:{i}"), name: format!("List {i}"), subtitle: String::new(), kind: "playlist".into(), image_url: None, depth: 0, own: false, authors: vec![] }).collect(),
        }));
        render(&mut app, 160, 48);
        // over an artist link, where the wheel used to do nothing
        let link = app.all_hits().iter().find(|(_, h)| matches!(h, Hit::Link(l) if l.uri == "spotify:artist:n")).unwrap().0;
        // the highlight moves a row a notch (Q279)
        for _ in 0..3 {
            mouse(&mut app, MouseEventKind::ScrollDown, link.x as f64 + 0.5, link.y, false);
        }
        assert_eq!(app.list_view().unwrap().sel, 3);
        mouse(&mut app, MouseEventKind::ScrollUp, link.x as f64 + 0.5, link.y, false);
        assert_eq!(app.list_view().unwrap().sel, 2);
        // Shift: a page; the list follows the highlight
        let vis = app.list_view().unwrap().visible;
        for _ in 0..3 {
            app.pointer(MouseEvent { kind: MouseEventKind::ScrollDown, column: link.x, row: link.y, modifiers: KeyModifiers::SHIFT }, link.x as f64 + 0.5, false);
        }
        let v = app.list_view().unwrap();
        assert_eq!(v.sel, 2 + 3 * vis);
        assert!(v.sel >= v.top && v.sel < v.top + v.visible, "the highlight stays in view");
        // the library sidebar
        let lib = app.layout.compute(Rect::new(0, 1, 160, 48 - 5)).rect_of(Widget::Library).unwrap();
        for _ in 0..50 {
            mouse(&mut app, MouseEventKind::ScrollDown, lib.x as f64 + 3.5, lib.y + 3, false);
        }
        render(&mut app, 160, 48);
        assert_eq!(app.sidebar.sel, 50);
        assert!(app.sidebar.sel >= app.sidebar.top && app.sidebar.sel < app.sidebar.top + app.sidebar.visible);
    }

    #[test]
    fn cockpits_listening_pane_shows_the_log_as_weeks() {
        let mut app = App::new(None);
        app.set_design(crate::design::by_id("cockpit").unwrap());
        assert!(render(&mut app, 160, 48).contains("the listening log comes from singularityd"));
        let mut minutes = vec![0; singularity_proto::LISTENING_DAYS];
        let n = minutes.len();
        (minutes[n - 1], minutes[n - 2], minutes[n - 8]) = (60, 30, 15);
        app.listening = Some(singularity_proto::ListeningSummary { minutes, today_weekday: 3, hours_this_year: 1.75, top_artist: Some("Nova Drift".into()), streak_days: 2, plays: 9, plays_today: 3, backup_short: None });
        let s = render(&mut app, 160, 48);
        assert!(s.contains("listening · 26 weeks") && s.contains("1.8 h this year · top: Nova Drift · streak 2 days"), "{s}");
        // this week is the last column, Monday on top, two days a cell (Cockpit's Pane is short): Wednesday over
        // Thursday (today, the brightest) in the second row; a week ago too; Friday on hasn't come
        let r = app.layout.compute(Rect::new(0, 1, 160, 48 - 5)).rect_of(Widget::Listening).unwrap();
        let last = ((r.width - 2) / 2).min(26) - 1;
        let buf = {
            let mut t = Terminal::new(TestBackend::new(160, 48)).unwrap();
            t.draw(|f| frame(f, &mut app)).unwrap();
            t.backend().buffer().clone()
        };
        // (the grid and its totals sit in the middle of the Pane, #58: its first cell, inside the frame)
        let inner = Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2);
        let (y0, x0) = (inner.top()..inner.bottom()).find_map(|y| (inner.left()..inner.right()).find(|&x| buf[(x, y)].symbol() == "▀").map(|x| (y, x))).unwrap();
        assert!(x0 > inner.x + 1, "the grid moved off the left edge");
        let cell = |c: u16, row: u16| &buf[(x0 + c * 2, y0 + row)];
        let th = &app.theme;
        let quiet = th.bg.lerp(th.dim, 0.3).color();
        let brightest = th.ramp.last().unwrap().color();
        assert_eq!((cell(last, 1).symbol(), cell(last, 1).bg), ("▀", brightest), "today");
        assert_ne!(cell(last, 1).fg, quiet, "yesterday");
        assert_eq!((cell(last, 0).fg, cell(last, 0).bg), (quiet, quiet), "Monday, Tuesday: nothing");
        assert_ne!(cell(last - 1, 1).bg, quiet, "a week ago");
        assert_eq!(cell(last, 2).symbol(), " ", "Friday and Saturday are still to come");
    }

    #[test]
    fn the_well_is_empty_while_its_hole_is_out() {
        let mut app = App::new(None);
        assert!(!render(&mut app, 160, 48).contains("the well is empty"));
        app.run(crate::app::Action::IdlePreview);
        app.tick();
        // (at first the hole still sits over its well; once it has drifted off, the message reads)
        app.idle_for(10.0);
        let s = render(&mut app, 160, 48);
        assert!(s.contains("· the well is empty ·"), "{s}");
        app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        app.tick();
        assert!(!render(&mut app, 160, 48).contains("the well is empty"));
    }

    #[test]
    fn a_short_wide_well_and_hole_still_say_they_are_empty() {
        // 7 rows across the whole width: the picture would be letterboxed to 13 cells, too narrow for the message;
        // the message takes the whole inside (#48)
        use crate::layout::{Axis, Node, Size};
        for w in [Widget::Well, Widget::Hole] {
            let mut app = App::new(None);
            app.layout = Node::split(Axis::Vertical, Size::Cells(7), Node::pane(w), Node::pane(Widget::Home)).into();
            render(&mut app, 160, 48);
            app.run(crate::app::Action::IdlePreview);
            app.tick();
            app.idle_for(10.0);
            let s = render(&mut app, 160, 48);
            assert!(s.contains("· the well is empty ·"), "{w}:\n{s}");
        }
    }

    #[test]
    fn bending_never_moves_text() {
        // every letter on screen sits where it would without the hole
        let mut app = App::new(None);
        let with = render(&mut app, 160, 48);
        let hole = app.hole_at.expect("the well is on screen");
        let mut plain = App::new(None);
        let mut t = Terminal::new(TestBackend::new(160, 48)).unwrap();
        t.draw(|f| {
            frame(f, &mut plain);
        })
        .unwrap();
        let without: Vec<Vec<char>> = (0..48u16).map(|y| (0..160u16).map(|x| t.backend().buffer()[(x, y)].symbol().chars().next().unwrap_or(' ')).collect()).collect();
        let structural = |c: char| c == ' ' || ('\u{2500}'..='\u{257f}').contains(&c) || ('\u{2800}'..='\u{28ff}').contains(&c);
        for (y, line) in with.lines().enumerate() {
            for (x, c) in line.chars().enumerate() {
                let inside_well = x as u16 >= hole.well.x && (x as u16) < hole.well.right() && y as u16 >= hole.well.y && (y as u16) < hole.well.bottom();
                if !inside_well && (!structural(c) || !structural(without[y][x])) {
                    assert_eq!(c, without[y][x], "cell ({x},{y}) changed");
                }
            }
        }
    }

    // ── Setup, health, stream (#5) ──

    #[test]
    fn first_run_wizard_takes_the_key_without_showing_it() {
        use singularity_proto::{Command, EngineStatus};
        let (mut app, mut rx) = playing_app(1);
        app.hear(singularity_proto::Event::Engine(EngineStatus::NotConfigured { reason: "no Soloist API key yet".into() }));
        let s = render(&mut app, 120, 40);
        assert!(s.contains("Set up Singularity") && s.contains("Spotify Premium") && s.contains(crate::setup::KEY_URL), "{s}");
        app.paste("spak_secret123");
        let s = render(&mut app, 120, 40);
        assert!(!s.contains("secret123") && s.contains("••••"), "the key never shows");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::SetSoloistKey { key: "spak_secret123".into() }]);
        // next steps follow what the Daemon reports
        app.hear(singularity_proto::Event::Engine(EngineStatus::NeedsPairing { device_name: "Singularity".into() }));
        assert!(render(&mut app, 120, 40).contains("device picker"));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!render(&mut app, 120, 40).contains("Set up Singularity"), "Esc: later");
    }

    #[test]
    fn a_starving_stream_is_explained_once() {
        use singularity_proto::{Delivery, StreamInfo};
        let mut app = App::new(None);
        app.stream = Some(StreamInfo { codec: "flac".into(), bitrate: 1_400_000, average_bitrate: Some(1_643_334), sample_rate: 44_100, sample_format: "32-bit-float-pcm".into() });
        assert_eq!(app.need_kbps(), Some(205));
        let now = singularity_proto::now_ms();
        // one stall: nothing said yet
        app.delivery_event(Delivery { bandwidth_kbps: Some(44), measured_ms: now, stalls_ms: vec![now] });
        assert!(app.toast.is_none());
        // they keep coming on a slow connection: said once, with the numbers
        app.delivery_event(Delivery { bandwidth_kbps: Some(44), measured_ms: now, stalls_ms: vec![now - 15_000, now] });
        let msg = app.toast.take().map(|(m, _)| m).unwrap_or_default();
        assert!(msg.contains("too slow for lossless") && msg.contains("44 kB/s") && msg.contains("205"), "{msg}");
        app.delivery_event(Delivery { bandwidth_kbps: Some(40), measured_ms: now, stalls_ms: vec![now - 30_000, now - 15_000, now] });
        assert!(app.toast.is_none(), "not once per stall");
        let s = render(&mut app, 160, 48);
        assert!(s.contains("40 kB/s, need 205") && s.contains("3 in the last 60s"), "{s}");
        // a healthy stream: no stall line, no warning colour
        app.delivery_event(Delivery { bandwidth_kbps: Some(900), measured_ms: now, stalls_ms: vec![] });
        let s = render(&mut app, 160, 48);
        assert!(s.contains("900 kB/s") && !s.contains(", need") && !s.contains("in the last 60s"));
    }

    #[test]
    fn stream_pane_and_health_show_quality_and_the_fix() {
        use singularity_proto::{Command, StreamInfo};
        let (mut app, mut rx) = playing_app(1);
        app.stream = Some(StreamInfo { codec: "vorbis".into(), bitrate: 160_000, average_bitrate: None, sample_rate: 44_100, sample_format: "32-bit-float-pcm".into() });
        let s = render(&mut app, 160, 48);
        assert!(s.contains("NOT LOSSLESS") && s.contains("VORBIS"), "{s}");
        app.stream = Some(StreamInfo { codec: "flac".into(), bitrate: 1_400_000, average_bitrate: Some(1_689_310), sample_rate: 44_100, sample_format: "32-bit-float-pcm".into() });
        let s = render(&mut app, 160, 48);
        assert!(s.contains("LOSSLESS") && !s.contains("NOT LOSSLESS") && s.contains("FLAC · 44.1 kHz"), "{s}");
        app.run(Action::Health);
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::GetHealth]);
        app.hear(singularity_proto::Event::Health(singularity_proto::Health { soloist_key: "keyring".into(), spotify_login: "keyring".into(), audio_output: Some("DAC Pro".into()), engine_expires_in_days: Some(80), engine_build: Some("2026-10-16".into()), ..Default::default() }));
        let s = render(&mut app, 160, 48);
        assert!(s.contains("Health check") && s.contains("DAC Pro") && s.contains("FLAC · 1.40 Mbit/s"), "{s}");
    }

    // ── Queue (#12) ──

    #[test]
    fn queue_widget_marks_autoplay_and_edits_through_menus() {
        use singularity_proto::{Command, Item, QueueEntry};
        let (mut app, mut rx) = playing_app(200_000);
        app.playback.context_name = Some("Night Drive".into());
        let e = |n: &str, src: &str| QueueEntry { item: Item { uri: format!("spotify:track:{n}"), name: n.into(), artists: vec!["Nova Drift".into()], duration_ms: 200_000, ..Default::default() }, source: src.into(), uid: format!("uid-{n}") };
        app.playback.queue = vec![e("Mine", "queue"), e("Ctx", "context"), e("Auto", "autoplay")];
        let s = render(&mut app, 160, 48);
        for part in ["Next in queue", "Next from Night Drive", "Autoplay: similar music after this ─"] {
            assert!(s.contains(part), "missing {part:?}\n{s}");
        }
        // right-click the queued one → Remove
        let row = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::QueueRow(0)).then_some(*r)).unwrap();
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: row.x + 2, row: row.y, modifiers: KeyModifiers::NONE });
        let s = render(&mut app, 160, 48);
        assert!(s.contains("Remove from queue") && s.contains("Clear queue"));
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::RemoveFromQueue { uri: "spotify:track:Mine".into(), uid: Some("uid-Mine".into()) }]);
        // a context track can be played next, not removed
        app.focus_on(Widget::Queue);
        app.queue_view.sel = 1;
        app.key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
        assert!(sent(&mut rx).is_empty());
        app.run(Action::ClearQueue);
        assert_eq!(sent(&mut rx), vec![Command::ClearQueue]);
    }

    #[test]
    fn the_wheel_moves_the_queues_highlight_and_the_list_follows() {
        use singularity_proto::{Item, QueueEntry};
        let (mut app, _rx) = playing_app(200_000);
        let e = |i: usize| QueueEntry { item: Item { uri: format!("spotify:track:{i}"), name: format!("Song {i}"), ..Default::default() }, source: if i < 5 { "queue" } else { "context" }.into(), uid: format!("u{i}") };
        app.playback.queue = (0..120).map(e).collect();
        render(&mut app, 160, 48);
        let pane = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Focus(p) if Some(*p) == app.layout.pane_of(Widget::Queue)).then_some(*r)).unwrap();
        // over a heading, a row or "now playing": anywhere in the Pane (a row a notch, Q279)
        for _ in 0..7 {
            mouse(&mut app, MouseEventKind::ScrollDown, pane.x as f64 + 3.5, pane.y + 1, false);
        }
        assert_eq!((app.queue_view.sel, app.focused()), (7, Some(Widget::Queue)));
        mouse(&mut app, MouseEventKind::ScrollUp, pane.x as f64 + 3.5, pane.y + 1, false);
        assert_eq!(app.queue_view.sel, 6);
        // Shift: a page; the list follows the highlight, which stays on screen
        for _ in 0..4 {
            app.pointer(MouseEvent { kind: MouseEventKind::ScrollDown, column: pane.x + 3, row: pane.y + 1, modifiers: KeyModifiers::SHIFT }, pane.x as f64 + 3.5, false);
            render(&mut app, 160, 48);
        }
        let sel = app.queue_view.sel;
        assert!(sel > 6 + 3 * app.queue_view.visible, "{sel}");
        assert!(app.all_hits().iter().any(|(_, h)| *h == Hit::QueueRow(sel)), "the highlighted row is drawn");
    }

    #[test]
    fn a_show_lists_its_episodes_with_progress_and_fetches_older_ones_near_the_end() {
        use singularity_proto::{Command, Progress, TrackPage, TrackRow};
        let (mut app, mut rx) = playing_app(200_000);
        let show = "spotify:show:s1";
        let eps = |from: u32, to: u32| TrackPage {
            uri: show.into(),
            offset: from,
            total: 130,
            tracks: (from..to)
                .map(|i| TrackRow {
                    uri: format!("spotify:episode:e{i}"),
                    name: format!("Episode {}", 130 - i),
                    added_at: Some("2026-10-16T06:00:00Z".into()),
                    duration_ms: 3_725_000,
                    playable: true,
                    progress: Some(match i {
                        0 => Progress { position_ms: 600_000, done: false },
                        1 => Progress { position_ms: 0, done: true },
                        _ => Progress::default(),
                    }),
                    ..Default::default()
                })
                .collect(),
            header: (from == 0).then(|| singularity_proto::ListHeader { subtitle: "Podcast · Pub".into(), ..Default::default() }),
        };
        app.open(show, "A Show", "", "show");
        assert_eq!(sent(&mut rx), vec![Command::GetTracks { uri: show.into() }]);
        app.track_page(eps(0, 50));
        app.track_page(eps(50, 100));
        let s = render(&mut app, 160, 48);
        for part in ["130 episodes", "Podcast · Pub", "Progress", "Released", "52 min left", "✓ played", "2026-10-16", "1:02:05"] {
            assert!(s.contains(part), "missing {part:?}\n{s}");
        }
        assert!(sent(&mut rx).is_empty(), "the top of a show asks for nothing more");
        // Follow (#60): the chip says so, and the change goes to the Daemon
        assert!(s.contains("♡ Follow"));
        let chip = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Save(l) if l.uri == show).then_some(*r)).unwrap();
        click(&mut app, chip.x + 1, chip.y);
        assert!(render(&mut app, 160, 48).contains("♥ Following"));
        assert_eq!(sent(&mut rx), vec![Command::SetSaved { uri: show.into(), saved: true }]);
        // near the end of what's here: the next episodes, once
        app.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        render(&mut app, 160, 48);
        render(&mut app, 160, 48);
        assert_eq!(sent(&mut rx), vec![Command::MoreTracks { uri: show.into(), offset: 100 }]);
        // an episode card opens its show at that episode, fetching on until it's there
        app.run(Action::GoHome);
        app.open("spotify:episode:e120", "Episode 10", "", "episode");
        assert_eq!(sent(&mut rx), vec![Command::FindShow { uri: "spotify:episode:e120".into() }]);
        app.episode_show("spotify:episode:e120".into(), singularity_proto::Link { name: "A Show".into(), uri: show.into() });
        assert_eq!(sent(&mut rx), vec![Command::GetTracks { uri: show.into() }]);
        app.track_page(eps(0, 50));
        app.track_page(eps(50, 100));
        render(&mut app, 160, 48);
        assert!(sent(&mut rx).iter().any(|c| matches!(c, Command::MoreTracks { offset: 100, .. })));
        app.track_page(eps(100, 130));
        render(&mut app, 160, 48);
        let v = app.list_view().unwrap();
        assert_eq!((v.sel, v.reveal_uri.is_none()), (120, true));
        assert!(render(&mut app, 160, 48).contains("Episode 10"));
    }

    #[test]
    fn the_wheel_moves_through_recent_searches_and_a_short_pane_follows() {
        let (mut app, _rx) = playing_app(200_000);
        app.search = crate::search::Search::with_recent((0..12).map(|i| format!("query {i}")).collect());
        app.run(Action::Search);
        render(&mut app, 120, 24);
        let home = app.layout.compute(Rect::new(0, 1, 120, 24 - 5)).rect_of(Widget::Home).unwrap();
        for _ in 0..11 {
            mouse(&mut app, MouseEventKind::ScrollDown, home.x as f64 + 3.5, home.y + 5, false);
        }
        assert_eq!(app.searching().unwrap().recent_sel, 11);
        let s = render(&mut app, 120, 24);
        assert!(s.contains("query 11"), "the highlight stays in view\n{s}");
        mouse(&mut app, MouseEventKind::ScrollUp, home.x as f64 + 3.5, home.y + 5, false);
        assert_eq!(app.searching().unwrap().recent_sel, 10);
    }

    #[test]
    fn a_book_lists_its_chapters_and_librespot_says_what_plays_them() {
        use singularity_proto::{Card, Command, EngineKind, Progress, SearchResults, TrackPage, TrackRow};
        let (mut app, mut rx) = playing_app(200_000);
        let book = "spotify:show:b1";
        // in search: the Audiobooks chip, with Spotify's access line (D58)
        app.run(Action::Search);
        app.searching_mut().unwrap().type_text("orbit");
        let card = Card { uri: book.into(), name: "The Long Orbit".into(), subtitle: "Listen free until Oct 31 · Ada Quill".into(), image_url: None, kind: "show".into() };
        app.searching_mut().unwrap().receive(SearchResults { query: "orbit".into(), audiobooks: vec![card], ..Default::default() });
        app.searching_mut().unwrap().set_chip(6);
        let s = render(&mut app, 160, 48);
        for part in ["Audiobooks", "The Long O", "Listen fr"] {
            assert!(s.contains(part), "missing {part:?}\n{s}");
        }
        // its page: chapters with progress, Save (not Follow), no release dates
        app.open(book, "The Long Orbit", "", "show");
        sent(&mut rx);
        let chapters = (0..24u32)
            .map(|i| TrackRow {
                uri: format!("spotify:episode:c{i}"),
                name: format!("Chapter {i}"),
                duration_ms: 1_500_000,
                playable: true,
                progress: Some(if i == 0 { Progress { position_ms: 0, done: true } } else { Progress::default() }),
                ..Default::default()
            })
            .collect();
        let header = singularity_proto::ListHeader { subtitle: "Audiobook · Ada Quill · Listen free until Oct 31 · narrated by Rowan Tide".into(), book: true, ..Default::default() };
        app.track_page(TrackPage { uri: book.into(), offset: 0, total: 24, tracks: chapters, header: Some(header) });
        let s = render(&mut app, 160, 48);
        for part in ["24 chapters", "♡ Save", "Audiobook · Ada Quill · Listen free until Oct 31", "✓ played", "Chapter 3"] {
            assert!(s.contains(part), "missing {part:?}\n{s}");
        }
        assert!(!s.contains("Released") && !s.contains("Follow"), "{s}");
        // Soloist plays a chapter in its book
        app.engine_kind = EngineKind::Soloist;
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::PlayFrom { context_uri: book.into(), index: 1, track_uri: Some("spotify:episode:c1".into()) }]);
        // librespot can't (D57): nothing is sent, and the Client says what can
        app.engine_kind = EngineKind::Librespot;
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(sent(&mut rx).is_empty());
        assert!(render(&mut app, 160, 48).contains("Audiobooks need Soloist or the Spotify app"));
    }

    #[test]
    fn podcasts_in_search_list_episodes_that_play_and_lead_to_their_show() {
        use singularity_proto::{Command, Progress, SearchResults, TrackRow};
        let (mut app, mut rx) = playing_app(200_000);
        app.run(Action::Search);
        app.searching_mut().unwrap().type_text("orbits");
        let ep = |i: u32, p: Progress| TrackRow { uri: format!("spotify:episode:e{i}"), name: format!("Orbit talk {i}"), artists: vec!["A Show".into()], artist_uris: vec!["spotify:show:s".into()], duration_ms: 3_000_000, playable: true, progress: Some(p), ..Default::default() };
        let episodes = vec![ep(1, Progress { position_ms: 1_200_000, done: false }), ep(2, Progress { position_ms: 0, done: true })];
        app.searching_mut().unwrap().receive(SearchResults { query: "orbits".into(), episodes, ..Default::default() });
        app.searching_mut().unwrap().set_chip(5);
        let s = render(&mut app, 160, 48);
        for part in ["Episodes", "Orbit talk 1", "A Show", "30 min left", "✓ played", "50 min"] {
            assert!(s.contains(part), "missing {part:?}\n{s}");
        }
        sent(&mut rx);
        // a double-click plays it
        let row = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::SearchTrack(0)).then_some(*r)).unwrap();
        click(&mut app, row.x + 2, row.y);
        click(&mut app, row.x + 2, row.y);
        assert_eq!(sent(&mut rx), vec![Command::Play { uri: Some("spotify:episode:e1".into()) }]);
        // its menu leads to the show, at that episode
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: row.x + 2, row: row.y, modifiers: KeyModifiers::NONE });
        let at = app.menu().unwrap().items.iter().position(|(l, _)| l == "Go to show").expect("Go to show");
        for _ in 0..at {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::FindShow { uri: "spotify:episode:e1".into() }]);
    }

    #[test]
    fn track_rows_can_play_next_or_be_queued() {
        use singularity_proto::Command;
        let (mut app, mut rx) = library_app();
        render(&mut app, 160, 48);
        let r = side_rect(&app, 1);
        click(&mut app, r.x + 3, r.y);
        sent(&mut rx);
        app.track_page(page(0, 10, 10));
        render(&mut app, 160, 48);
        let row = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::Track(3)).then_some(*r)).unwrap();
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: row.x + 5, row: row.y, modifiers: KeyModifiers::NONE });
        let s = render(&mut app, 160, 48);
        assert!(s.contains("Play from here") && s.contains("Play next") && s.contains("Add to queue"));
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::PlayNext { uri: "spotify:track:t3".into() }]);
    }

    // ── Queue drag (#32) ──

    #[test]
    fn dragging_reorders_the_queue_and_lifts_album_songs_into_it() {
        use singularity_proto::{Command, Item, QueueEntry};
        let (mut app, mut rx) = playing_app(200_000);
        let e = |n: &str, source: &str| QueueEntry { item: Item { uri: format!("spotify:track:{n}"), name: format!("Song {n}"), ..Default::default() }, source: source.into(), uid: format!("u{n}") };
        app.playback.queue = vec![e("a", "queue"), e("b", "queue"), e("c", "queue"), e("x", "context"), e("y", "context")];
        render(&mut app, 160, 48);
        let row = |app: &App, i: usize| app.all_hits().iter().find_map(|(r, h)| (*h == Hit::QueueRow(i)).then_some(*r)).unwrap();
        let (c, a) = (row(&app, 2), row(&app, 0));
        let mouse = |app: &mut App, kind, r: Rect| app.mouse(MouseEvent { kind, column: r.x + 3, row: r.y, modifiers: KeyModifiers::NONE });
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), c);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), a);
        // while dragging, the list shows where it lands
        let s = render(&mut app, 160, 48);
        let (pc, pa) = (s.find("Song c").unwrap(), s.find("Song a").unwrap());
        assert!(pc < pa, "c shown above a while dragging");
        assert!(sent(&mut rx).is_empty(), "nothing sent before the drop");
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), a);
        assert_eq!(sent(&mut rx), vec![Command::MoveInQueue { uri: "spotify:track:c".into(), uid: Some("uc".into()), to: 0, into_queue: false }]);
        assert_eq!(app.playback.queue.iter().map(|q| q.item.uri.rsplit(':').next().unwrap()).collect::<String>(), "cabxy", "shown at once");
        // dragged far down, it stays among the queued songs
        render(&mut app, 160, 48);
        let (c, y) = (row(&app, 0), row(&app, 4));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), c);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), y);
        assert_eq!(sent(&mut rx), vec![Command::MoveInQueue { uri: "spotify:track:c".into(), uid: Some("uc".into()), to: 2, into_queue: false }]);
        let order = |app: &App| app.playback.queue.iter().map(|q| format!("{}{}", q.item.uri.rsplit(':').next().unwrap(), if q.source == "queue" { "" } else { "'" })).collect::<String>();
        // a context song moves among the context's
        render(&mut app, 160, 48);
        let (y, x) = (row(&app, 4), row(&app, 3));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), y);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x);
        assert_eq!(sent(&mut rx), vec![Command::MoveInQueue { uri: "spotify:track:y".into(), uid: Some("uy".into()), to: 0, into_queue: false }], "first of the context");
        assert_eq!(order(&app), "abcy'x'");
        // …or up into your queue (#50): onto a queued row it takes that place, and the preview shows it there
        render(&mut app, 160, 48);
        let (x, b) = (row(&app, 4), row(&app, 1));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), b);
        let s = render(&mut app, 160, 48);
        let (px, pb, pnext) = (s.find("Song x").unwrap(), s.find("Song b").unwrap(), s.find("Next from").or(s.find("Next up")).unwrap());
        assert!(px < pb && pb < pnext, "x shown among the queued while dragging");
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), b);
        assert_eq!(sent(&mut rx), vec![Command::MoveInQueue { uri: "spotify:track:x".into(), uid: Some("ux".into()), to: 1, into_queue: true }]);
        assert_eq!(order(&app), "axbcy'");
        // onto the context's heading: last of the queued
        render(&mut app, 160, 48);
        let y = row(&app, 4);
        let heading = Rect { y: y.y - 1, ..y };
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), y);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), heading);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), heading);
        assert_eq!(sent(&mut rx), vec![Command::MoveInQueue { uri: "spotify:track:y".into(), uid: Some("uy".into()), to: 4, into_queue: true }]);
        assert_eq!(order(&app), "axbcy");
        // a queued song never goes down into the context
        app.playback.queue.push(e("w", "context"));
        render(&mut app, 160, 48);
        let (a, w) = (row(&app, 0), row(&app, 5));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), a);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), w);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), w);
        assert_eq!(sent(&mut rx), vec![Command::MoveInQueue { uri: "spotify:track:a".into(), uid: Some("ua".into()), to: 4, into_queue: false }], "last of the queued");
        app.playback.queue.pop();
        // autoplay doesn't move
        app.playback.queue.push(e("z", "autoplay"));
        render(&mut app, 160, 48);
        let (z, top) = (row(&app, 5), row(&app, 3));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), z);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), top);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), top);
        assert!(sent(&mut rx).is_empty());
    }

    #[test]
    fn a_queue_drag_survives_the_queue_changing_under_it() {
        use singularity_proto::{Command, Item, QueueEntry};
        let (mut app, mut rx) = playing_app(200_000);
        let e = |n: &str, source: &str| QueueEntry { item: Item { uri: format!("spotify:track:{n}"), name: format!("Song {n}"), ..Default::default() }, source: source.into(), uid: format!("u{n}") };
        app.playback.queue = vec![e("a", "queue"), e("x", "context"), e("y", "context")];
        render(&mut app, 160, 48);
        let row = |app: &App, i: usize| app.all_hits().iter().find_map(|(r, h)| (*h == Hit::QueueRow(i)).then_some(*r)).unwrap();
        let mouse = |app: &mut App, kind, r: Rect| app.mouse(MouseEvent { kind, column: r.x + 3, row: r.y, modifiers: KeyModifiers::NONE });
        let (y, x) = (row(&app, 2), row(&app, 1));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), y);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x);
        // a Playback event lands mid-drag: two queued songs appear above, so the index the drag started from is a
        // different song now and the context's section starts after the place the drop would have used
        app.playback.queue = vec![e("a", "queue"), e("b", "queue"), e("c", "queue"), e("x", "context"), e("y", "context")];
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x);
        assert_eq!(sent(&mut rx), vec![Command::MoveInQueue { uri: "spotify:track:y".into(), uid: Some("uy".into()), to: 0, into_queue: false }], "the dragged song moves, found by its uid");
        let order: String = app.playback.queue.iter().map(|q| q.item.uri.rsplit(':').next().unwrap()).collect();
        assert_eq!(order, "abcyx", "shown at once, before x");
    }

    /// The owner's report (2026-11-24): songs swapped in the queue, then a skip, and the highlight stayed on the slot
    /// while the songs moved under it. It stays on its song; a song that left hands it to its nearest neighbour.
    #[test]
    fn the_queue_highlight_follows_its_song_through_a_move_and_a_skip() {
        use singularity_proto::{Event, Item, PlaybackState, QueueEntry};
        let (mut app, _rx) = playing_app(200_000);
        let e = |n: &str, source: &str| QueueEntry { item: Item { uri: format!("spotify:track:{n}"), name: format!("Song {n}"), ..Default::default() }, source: source.into(), uid: format!("u{n}") };
        let state = |app: &App, playing: &str, q: Vec<QueueEntry>| PlaybackState { item: Some(Item { uri: format!("spotify:track:{playing}"), name: format!("Song {playing}"), duration_ms: 200_000, ..Default::default() }), queue: q, ..app.playback.clone() };
        let p = state(&app, "n", vec![e("a", "queue"), e("b", "queue"), e("c", "queue"), e("x", "context")]);
        app.hear(Event::Playback(p));
        render(&mut app, 160, 48);
        let row = |app: &App, i: usize| app.all_hits().iter().find_map(|(r, h)| (*h == Hit::QueueRow(i)).then_some(*r)).unwrap();
        // the highlighted song, as drawn
        let lit = |app: &mut App| {
            let mut t = Terminal::new(TestBackend::new(160, 48)).unwrap();
            t.draw(|f| frame(f, app)).unwrap();
            let buf = t.backend().buffer().clone();
            let sel = app.theme.selection.color();
            let rows: Vec<Rect> = app.all_hits().iter().filter_map(|(r, h)| matches!(h, Hit::QueueRow(_)).then_some(*r)).collect();
            rows.into_iter().filter(|r| buf[(r.x + 1, r.y)].bg == sel).map(|r| (r.x..r.right()).map(|x| buf[(x, r.y)].symbol().to_string()).collect::<String>().trim().to_string()).collect::<Vec<_>>()
        };
        // swap the first two: a dragged onto b
        let mouse = |app: &mut App, kind, r: Rect| app.mouse(MouseEvent { kind, column: r.x + 3, row: r.y, modifiers: KeyModifiers::NONE });
        let (a, b) = (row(&app, 0), row(&app, 1));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), a);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), b);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), b);
        assert!(lit(&mut app).iter().any(|s| s.contains("Song a")) && lit(&mut app).len() == 1, "{:?}", lit(&mut app));
        // Spotify agrees: the same order comes back, the highlight stays on a
        let p = state(&app, "n", vec![e("b", "queue"), e("a", "queue"), e("c", "queue"), e("x", "context")]);
        app.hear(Event::Playback(p));
        assert!(lit(&mut app)[0].contains("Song a"), "{:?}", lit(&mut app));
        // a skip: b plays now, every song moves up a slot, and the highlight moves with a
        let p = state(&app, "b", vec![e("a", "queue"), e("c", "queue"), e("x", "context")]);
        app.hear(Event::Playback(p));
        assert_eq!(app.queue_view.sel, 0);
        assert!(lit(&mut app)[0].contains("Song a"), "{:?}", lit(&mut app));
        // the highlighted song itself plays next: the song after it takes the highlight
        let p = state(&app, "a", vec![e("c", "queue"), e("x", "context")]);
        app.hear(Event::Playback(p));
        assert!(lit(&mut app)[0].contains("Song c"), "{:?}", lit(&mut app));
        // the last one, removed: the one before it
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert!(lit(&mut app)[0].contains("Song x"));
        let p = state(&app, "a", vec![e("c", "queue")]);
        app.hear(Event::Playback(p));
        assert!(lit(&mut app)[0].contains("Song c"), "{:?}", lit(&mut app));
        // a player that gives no uids: the same, by URI
        let bare = |n: &str| QueueEntry { uid: String::new(), ..e(n, "context") };
        app.hear(Event::Playback(state(&app, "a", vec![bare("p"), bare("q"), bare("r")])));
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.hear(Event::Playback(state(&app, "p", vec![bare("q"), bare("r")])));
        assert!(lit(&mut app)[0].contains("Song q"), "{:?}", lit(&mut app));
    }

    /// Songs queued with Home focused leave an unfocused queue Pane at its top, "Next in queue" in view. A highlight the
    /// user never placed stays on the first slot (the newest song, as before); one placed follows its song out of view,
    /// and the list comes to it when the queue gets the focus.
    #[test]
    fn an_unfocused_queue_stays_at_its_top_as_songs_are_queued() {
        use singularity_proto::{Event, Item, PlaybackState, QueueEntry};
        let e = |n: usize, source: &str| QueueEntry { item: Item { uri: format!("spotify:track:s{n}"), name: format!("Song {n}"), ..Default::default() }, source: source.into(), uid: format!("u{n}") };
        for placed in [false, true] {
            let (mut app, _rx) = playing_app(200_000);
            let mut q: Vec<QueueEntry> = (100..140).map(|n| e(n, "context")).collect();
            app.hear(Event::Playback(PlaybackState { queue: q.clone(), ..app.playback.clone() }));
            if placed {
                // the user puts it on the second song and back, by keys
                app.focus_on(Widget::Queue);
                render(&mut app, 160, 48);
                app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
                app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
            }
            app.focus_on(Widget::Home);
            render(&mut app, 160, 48);
            // (more than the queue Pane shows, so a placed highlight goes out of view)
            for n in 0..30 {
                // Play next: in front of the others
                q.insert(0, e(n, "queue"));
                app.hear(Event::Playback(PlaybackState { queue: q.clone(), ..app.playback.clone() }));
                let s = render(&mut app, 160, 48);
                assert!(s.contains("Next in queue"), "placed {placed}, after {} queued:\n{s}", n + 1);
                // (a placed highlight, not drawn, stays on its song below; one never placed on the first slot)
                let sel = if placed { n + 1 } else { 0 };
                assert_eq!((app.queue_view.sel, app.queue_view.top), (sel, 0), "placed {placed}, after {} queued", n + 1);
            }
            // the focus back on the queue: the list comes to its highlight
            app.focus_on(Widget::Queue);
            let s = render(&mut app, 160, 48);
            assert!(app.all_hits().iter().any(|(_, h)| *h == Hit::QueueRow(app.queue_view.sel)), "{s}");
            if placed {
                assert_eq!(app.playback.queue[app.queue_view.sel].item.name, "Song 100");
                assert!(app.queue_view.top > 0);
            } else {
                assert_eq!((app.queue_view.sel, app.queue_view.top), (0, 0), "the newest song, at the top");
            }
        }
    }

    /// The queue emptied: the highlight is unplaced again, and new songs find it on the first slot.
    #[test]
    fn an_emptied_queue_unplaces_its_highlight() {
        use singularity_proto::{Event, Item, PlaybackState, QueueEntry};
        let (mut app, _rx) = playing_app(200_000);
        let e = |n: &str| QueueEntry { item: Item { uri: format!("spotify:track:{n}"), name: format!("Song {n}"), ..Default::default() }, source: "queue".into(), uid: format!("u{n}") };
        app.hear(Event::Playback(PlaybackState { queue: vec![e("a"), e("b")], ..app.playback.clone() }));
        app.focus_on(Widget::Queue);
        render(&mut app, 160, 48);
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert!(app.queue_view.placed);
        app.hear(Event::Playback(PlaybackState { queue: vec![], ..app.playback.clone() }));
        assert!(!app.queue_view.placed);
        app.hear(Event::Playback(PlaybackState { queue: vec![e("c")], ..app.playback.clone() }));
        app.hear(Event::Playback(PlaybackState { queue: vec![e("d"), e("c")], ..app.playback.clone() }));
        assert_eq!(app.queue_view.sel, 0, "unplaced: the first slot, not c");
    }

    /// The highlight follows its song while the queue isn't focused too: a skip with Home focused, then the focus back
    /// on the queue (by Tab, or its popup), and the highlight is on the song it was on.
    #[test]
    fn a_skip_while_the_queue_is_unfocused_leaves_the_highlight_on_its_song() {
        use singularity_proto::{Event, Item, PlaybackState, QueueEntry};
        let (mut app, _rx) = playing_app(200_000);
        let e = |n: &str| QueueEntry { item: Item { uri: format!("spotify:track:{n}"), name: format!("Song {n}"), ..Default::default() }, source: "queue".into(), uid: format!("u{n}") };
        app.hear(Event::Playback(PlaybackState { queue: vec![e("a"), e("b"), e("c"), e("d")], ..app.playback.clone() }));
        app.focus_on(Widget::Queue);
        render(&mut app, 160, 48);
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.playback.queue[app.queue_view.sel].item.name, "Song c");
        app.focus_on(Widget::Home);
        render(&mut app, 160, 48);
        // a skip: a plays, every song up a slot
        app.hear(Event::Playback(PlaybackState { queue: vec![e("b"), e("c"), e("d")], ..app.playback.clone() }));
        render(&mut app, 160, 48);
        app.focus_on(Widget::Queue);
        render(&mut app, 160, 48);
        assert_eq!(app.playback.queue[app.queue_view.sel].item.name, "Song c");
    }

    #[test]
    fn every_row_has_a_heart_asked_about_in_batches() {
        use singularity_proto::{Command, SavedFlag, TrackPage, TrackRow};
        let (mut app, mut rx) = playing_app(200_000);
        app.open("spotify:playlist:big", "Big", "", "playlist");
        let rows: Vec<TrackRow> = (0..500).map(|i| TrackRow { uri: format!("spotify:track:r{i}"), name: format!("Row {i}"), artists: vec!["A".into()], duration_ms: 180_000, playable: true, ..Default::default() }).collect();
        app.track_page(TrackPage { uri: "spotify:playlist:big".into(), offset: 0, total: 500, tracks: rows, header: None });
        sent_all(&mut rx);
        let checks = |rx: &mut tokio::sync::mpsc::Receiver<Command>| sent_all(rx).into_iter().filter_map(|c| if let Command::CheckSaved { uris } = c { Some(uris) } else { None }).collect::<Vec<_>>();
        render(&mut app, 160, 48);
        let first = checks(&mut rx);
        assert_eq!(first.len(), 1, "one batch for the rows in view and ahead");
        assert_eq!(first[0].len(), 50);
        assert_eq!(first[0][0], "spotify:track:r0");
        // scrolling within that window asks nothing; past it, one more batch
        for _ in 0..10 {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            render(&mut app, 160, 48);
        }
        assert!(checks(&mut rx).is_empty());
        for _ in 0..60 {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            render(&mut app, 160, 48);
        }
        let more = checks(&mut rx);
        assert!(!more.is_empty() && more.iter().all(|b| b.len() <= 50) && more.len() <= 2, "{} batches", more.len());
        // Spotify's answer shows; a click on a ♥ toggles it
        app.saved_event(vec![SavedFlag { uri: "spotify:track:r68".into(), saved: true }, SavedFlag { uri: "spotify:track:r69".into(), saved: false }]);
        let s = render(&mut app, 160, 48);
        let line = |s: &str, name: &str| s.lines().find(|l| l.contains(name)).unwrap().to_string();
        assert!(line(&s, "Row 68 ").contains('♥') && line(&s, "Row 69 ").contains('♡'), "{s}");
        let h = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Save(l) if l.uri == "spotify:track:r69").then_some(*r)).unwrap();
        click(&mut app, h.x, h.y);
        assert!(sent_all(&mut rx).contains(&Command::SetSaved { uri: "spotify:track:r69".into(), saved: true }));
        assert!(line(&render(&mut app, 160, 48), "Row 69 ").contains('♥'), "shown at once");
    }

    // ── Stats page (#36) ──

    fn seeded_stats(period: singularity_proto::StatsPeriod) -> singularity_proto::Stats {
        use singularity_proto::StatsRow;
        let row = |kind: &str, i: usize, name: &str, sub: &str| StatsRow {
            name: name.into(),
            uri: Some(format!("spotify:{kind}:{i}")),
            track_uri: format!("spotify:track:t{i}"),
            subtitle: sub.into(),
            minutes: 300 - i as u32 * 25,
            plays: 40 - i as u32 * 3,
            all_time_plays: 90,
        };
        let artists = ["Nova Drift", "Mira Vale", "Glass Harbour With A Name Long Enough To Need Clipping", "Saffron Echo"];
        singularity_proto::Stats {
            period,
            from_day: 20738,
            to_day: 20744,
            minutes: 1234,
            plays: 321,
            streak_days: 5,
            longest_streak_days: 9,
            by_hour: (0..24).map(|h| (h * 7 % 24) as u32 * 10).collect(),
            top_artists: artists.iter().enumerate().map(|(i, a)| row("artist", i, a, "")).collect(),
            top_tracks: (0..12).map(|i| row("track", i, &format!("Track number {i} with a rather long title"), artists[i % 4])).collect(),
            top_albums: (0..3).map(|i| row("album", i, &format!("Album {i}"), artists[i])).collect(),
        }
    }

    fn stats_app() -> (App, tokio::sync::mpsc::Receiver<singularity_proto::Command>) {
        use singularity_proto::{Command, StatsPeriod};
        let (mut app, mut rx) = playing_app(200_000);
        app.run(Action::Stats);
        assert_eq!(sent(&mut rx), vec![Command::GetStats { period: StatsPeriod::Week }]);
        for p in StatsPeriod::ALL {
            app.stats.insert(p, seeded_stats(p));
        }
        (app, rx)
    }

    #[test]
    fn the_stats_page_fits_every_size_without_spilling() {
        use singularity_proto::StatsPeriod;
        let (mut app, _rx) = stats_app();
        for (w, h) in [(80u16, 24u16), (140, 40), (256, 68)] {
            for (i, _) in StatsPeriod::ALL.iter().enumerate() {
                if i > 0 {
                    app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
                }
                let s = render(&mut app, w, h);
                let home = app.layout.compute(Rect::new(0, 1, w, h - 5)).rect_of(Widget::Home).unwrap();
                assert!(s.contains("stats"), "{w}x{h}: titled");
                assert!(s.contains("This week") || (s.contains("Week") && s.contains("All")), "{w}x{h}: every tab: {s}");
                assert!(s.contains("plays"), "{w}x{h}: the summary is in view");
                assert!(s.contains("Nova Drift"), "{w}x{h}: the top artist\n{s}");
                // nothing written over the Pane's right border
                let lines: Vec<&str> = s.lines().collect();
                for y in home.y + 1..home.bottom() - 1 {
                    let c = lines[y as usize].chars().nth((home.right() - 1) as usize).unwrap();
                    assert!(!c.is_alphanumeric(), "{w}x{h}: text over the border at row {y}: {:?}", lines[y as usize]);
                }
            }
            // back to the first tab for the next size; ← stops there and doesn't seek
            for _ in 0..5 {
                app.key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
            }
            assert_eq!(app.page.stats().unwrap().period, StatsPeriod::Week);
        }
        let s = render(&mut app, 256, 68);
        assert!(s.contains("Top artists") && s.contains("Top tracks") && s.contains("Top albums"));
        assert!(s.contains("20 h 34 min · 321 plays · 5-day streak"), "{s}");
        assert!(s.contains("12 – 18 Oct 2026"));
    }

    #[test]
    fn stats_rows_open_artists_and_play_tracks() {
        use singularity_proto::{Command, StatsPeriod};
        let (mut app, mut rx) = stats_app();
        render(&mut app, 140, 40);
        // a click on the top artist opens its page, and Back comes back to Stats
        let r = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::StatsRow(0)).then_some(*r)).unwrap();
        click(&mut app, r.x + 4, r.y);
        assert_eq!(app.page.artist().map(|a| a.uri.as_str()), Some("spotify:artist:0"));
        sent(&mut rx);
        app.run(Action::Back);
        assert!(app.page.stats().is_some());
        assert_eq!(sent(&mut rx), vec![Command::GetStats { period: StatsPeriod::Week }], "asked again on return");
        // Enter on the first track plays it (rows: 4 artists, then tracks)
        render(&mut app, 140, 40);
        for _ in 0..4 {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::Play { uri: Some("spotify:track:t0".into()) }]);
        // a tab click asks for that period; a logged Play refreshes what's shown
        render(&mut app, 140, 40);
        let tab = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::StatsPeriod(StatsPeriod::Year)).then_some(*r)).unwrap();
        click(&mut app, tab.x + 1, tab.y);
        assert_eq!(sent(&mut rx), vec![Command::GetStats { period: StatsPeriod::Year }]);
        app.refresh_stats();
        assert_eq!(sent(&mut rx), vec![Command::GetStats { period: StatsPeriod::Year }]);
        // a row without a link says so instead of doing nothing
        app.stats.get_mut(&StatsPeriod::Year).unwrap().top_artists[0].uri = None;
        render(&mut app, 140, 40);
        let r = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::StatsRow(0)).then_some(*r)).unwrap();
        click(&mut app, r.x + 4, r.y);
        assert!(app.toast.as_ref().is_some_and(|(m, _)| m.contains("Finding its link")));
    }

    #[test]
    fn an_empty_log_says_it_fills_as_you_listen() {
        let (mut app, _rx) = playing_app(200_000);
        app.run(Action::Stats);
        assert!(render(&mut app, 140, 40).contains("counting…"));
        app.stats.insert(Default::default(), singularity_proto::Stats { by_hour: vec![0; 24], ..Default::default() });
        let s = render(&mut app, 140, 40);
        // it wraps rather than being cut
        assert!(s.contains("nothing logged yet in this period") && s.contains("half a short track)"), "{s}");
        let home = app.layout.compute(Rect::new(0, 1, 140, 40 - 5)).rect_of(Widget::Home).unwrap();
        let pane: String = s.lines().map(|l| l.chars().skip(home.x as usize).take(home.width as usize).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(!pane.contains('…'), "nothing cut: {pane}");
    }

    // ── Stats Widgets (#37) ──

    #[test]
    fn stats_widgets_swap_into_every_side_slot_and_fit_their_minimums() {
        use singularity_proto::{Command, ListeningSummary, StatsPeriod};
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        let mut app = App::new(Some(tx));
        app.link = Link::Connected { version: "test".into() };
        let mut minutes = vec![0u32; singularity_proto::LISTENING_DAYS];
        let n = minutes.len();
        minutes[n - 3..].copy_from_slice(&[30, 0, 42]);
        app.listening = Some(ListeningSummary { minutes, today_weekday: 2, streak_days: 1, plays_today: 9, ..Default::default() });
        // every side Slot of every design can show both (a Slot is followed by its place in the layout)
        for d in 0..crate::design::DESIGNS.len() {
            app.set_design(d);
            let sides: Vec<usize> = app.layout.widgets().iter().enumerate().filter(|(_, s)| crate::layouts::options(**s).contains(&Widget::Today)).map(|(i, _)| i).collect();
            for at in sides {
                for want in [Widget::Today, Widget::TopWeek] {
                    for _ in 0..12 {
                        let now = app.layout.panes()[at];
                        if now.holds(want) {
                            break;
                        }
                        app.swap_widget(now.id, 1);
                    }
                    assert_eq!(app.layout.widgets()[at], want, "{}: Slot {at}", crate::design::DESIGNS[d].id);
                    let s = render(&mut app, 160, 48);
                    let title = if want == Widget::Today { "today" } else { "top artists" };
                    assert!(s.contains(title), "{}: {want} in Slot {at}\n{s}", crate::design::DESIGNS[d].id);
                }
                app.set_design(d);
            }
        }
        // swapping "top this week" in asks for the week's stats
        app.set_design(0);
        sent_all(&mut rx);
        while !app.layout.has(Widget::TopWeek) {
            let s = app.layout.panes().into_iter().find(|p| p.widget.is_some_and(|w| crate::layouts::options(w).contains(&Widget::TopWeek))).unwrap();
            app.swap_widget(s.id, 1);
        }
        assert!(sent_all(&mut rx).contains(&Command::GetStats { period: StatsPeriod::Week }));
        // and again after a logged Play
        app.refresh_stats();
        assert_eq!(sent_all(&mut rx), vec![Command::GetStats { period: StatsPeriod::Week }]);

        // the smallest Panes: nothing spills, nothing panics
        app.stats.insert(StatsPeriod::Week, seeded_stats(StatsPeriod::Week));
        for (w, h) in [(12u16, 3u16), (14, 4), (20, 6), (30, 10), (60, 12)] {
            let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, w + 4, h + 2));
            let th = app.theme.clone();
            crate::stats::today(&mut buf, Rect::new(1, 1, w, h), &app, &th);
            crate::stats::top_week(&mut buf, Rect::new(1, 1, w, h), &mut app, &th);
            for y in 0..h + 2 {
                for x in [0, w + 1, w + 2, w + 3] {
                    assert_eq!(buf[(x, y)].symbol(), " ", "{w}x{h}: drawn outside at ({x},{y})");
                }
            }
        }
        let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 30, 8));
        let th = app.theme.clone();
        crate::stats::today(&mut buf, Rect::new(0, 0, 30, 8), &app, &th);
        let rows: Vec<String> = (0..8).map(|y| (0..30).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
        assert!(rows[0].contains("42 min today") && rows[1].contains("9 plays") && rows[2].contains("1-day streak"), "{rows:#?}");
        assert!(rows[5].contains('M') || rows[5].contains('W'), "weekday initials under the week: {rows:#?}");
    }

    /// An App with something for every tiling Widget: a stream, its downloads, a listening log, the week's stats.
    fn widget_app() -> App {
        use singularity_proto::{Delivery, ListeningSummary, StatsPeriod, StreamInfo};
        let mut app = App::new(None);
        app.stream = Some(StreamInfo { codec: "flac".into(), bitrate: 1_400_000, average_bitrate: Some(1_643_334), sample_rate: 44_100, sample_format: "32-bit-float-pcm".into() });
        app.hear(singularity_proto::Event::Engine(EngineStatus::Ready { device_name: "Singularity".into(), active: true, version: "1.2.3".into(), expires_in_days: Some(40) }));
        let now = singularity_proto::now_ms();
        for (i, k) in [900u32, 640, 380, 150, 120, 410, 820, 990, 760, 300].iter().enumerate() {
            app.delivery_event(Delivery { bandwidth_kbps: Some(*k), measured_ms: now - 10_000 + i as u64, stalls_ms: vec![now - 5_000] });
        }
        let minutes: Vec<u32> = (0..singularity_proto::LISTENING_DAYS as u32).map(|d| if d % 5 == 3 { 0 } else { (d * 37) % 190 }).collect();
        app.listening = Some(ListeningSummary { minutes, today_weekday: 3, hours_this_year: 212.4, top_artist: Some("Nova Drift".into()), streak_days: 6, plays: 1820, plays_today: 14, backup_short: None });
        app.stats.insert(StatsPeriod::Week, seeded_stats(StatsPeriod::Week));
        app
    }

    fn widget_text(buf: &ratatui::buffer::Buffer) -> String {
        let a = buf.area;
        (a.y..a.bottom()).map(|y| (a.x..a.right()).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect()
    }

    #[test]
    fn the_stat_widgets_fit_any_pane_and_use_a_big_one() {
        type Draw = fn(&mut ratatui::buffer::Buffer, Rect, &mut App, &Theme);
        let widgets: [(&str, Draw); 5] = [
            ("stream", |b, r, a, t| crate::setup::draw_stream(b, r, a, t)),
            ("top", crate::widgets::top),
            ("listening", |b, r, a, t| crate::widgets::listening(b, r, a, t)),
            ("today", |b, r, a, t| crate::stats::today(b, r, a, t)),
            ("topweek", crate::stats::top_week),
        ];
        let mut app = widget_app();
        let th = app.theme.clone();
        let dump = std::env::var("SGL_DUMP_WIDGETS").is_ok();
        for (name, f) in widgets {
            for w in [1u16, 2, 5, 9, 14, 20, 28, 36, 48, 64, 80, 120, 200] {
                for h in [1u16, 2, 3, 5, 8, 12, 16, 24, 30, 40, 60] {
                    // a frame of untouched cells around the Pane: nothing may land there
                    let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, w + 2, h + 2));
                    f(&mut buf, Rect::new(1, 1, w, h), &mut app, &th);
                    for y in 0..h + 2 {
                        for x in 0..w + 2 {
                            if x == 0 || y == 0 || x == w + 1 || y == h + 1 {
                                assert_eq!(buf[(x, y)].symbol(), " ", "{name} {w}x{h}: drawn outside at ({x},{y})");
                            }
                        }
                    }
                    if dump && [(36, 12), (48, 16), (80, 30), (120, 40)].contains(&(w, h)) {
                        eprintln!("── {name} {w}x{h}\n{}", widget_text(&buf));
                    }
                }
            }
        }
        // the big tiers show their extra detail
        let big = |app: &mut App, f: Draw, w: u16, h: u16| {
            let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, w, h));
            f(&mut buf, Rect::new(0, 0, w, h), app, &th);
            widget_text(&buf)
        };
        let s = big(&mut app, widgets[0].1, 80, 30);
        assert!(s.contains("LOSSLESS") && s.contains("average bitrate") && s.contains("1411 CD") && s.contains("sample rate") && s.contains("need") && s.contains("Singularity · active"), "{s}");
        let s = big(&mut app, widgets[2].1, 120, 40);
        assert!(s.contains("Mon") && s.contains("less") && s.contains("top artist") && s.contains("Nova Drift") && s.contains("streak") && s.contains("the average day") && s.contains("by month"), "{s}");
        let s = big(&mut app, widgets[3].1, 80, 30);
        assert!(s.contains("14 plays") && s.contains("6-day streak") && s.contains("vs the 7-day average") && s.contains("best day"), "{s}");
        app.hits.clear();
        let s = big(&mut app, widgets[4].1, 80, 30);
        assert!(s.contains("20 h 34 min · 321 plays") && s.contains("Saffron Echo") && s.contains('█') && s.contains("when you listened"), "{s}");
        // a tall top this week: each entry is two rows, both clickable
        let r = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::TopWeek(1)).then_some(*r)).unwrap();
        assert_eq!(r.height, 2);
    }

    /// Every Widget but the black holes, as the Widget catalogue draws them in a Pane.
    fn every_widget() -> impl Iterator<Item = Widget> {
        Widget::ALL.iter().copied().filter(|w| !crate::layout::is_hole(Some(*w)))
    }

    /// `widget_app` playing a song with a cover, a long queue, long synced lyrics (30 s in), the meters moving and a
    /// library: something for every Widget to show.
    fn full_app() -> App {
        use singularity_proto::{Item, LibraryItem, LyricLine, Lyrics, QueueEntry, SpectrumFrame};
        let mut app = widget_app();
        app.link = Link::Connected { version: "test".into() };
        let cover = "https://i.scdn.co/image/c";
        app.covers.insert(cover, image::RgbImage::from_pixel(64, 64, image::Rgb([200, 60, 40])));
        app.playback.item = Some(Item { uri: "spotify:track:s".into(), name: "Every Line a Slow Orbit".into(), artists: vec!["Nova Drift".into(), "Mira Vale".into()], duration_ms: 200_000, cover_url: Some(cover.into()), ..Default::default() });
        app.playback.status = PlayStatus::Playing;
        app.playback.context_name = Some("Greatest Orbits".into());
        app.playback.position_ms = 31_000;
        app.playback.timestamp_ms = singularity_proto::now_ms();
        app.playback.queue = (0..14).map(|i| QueueEntry { item: Item { uri: format!("spotify:track:q{i}"), name: format!("Song number {i}"), artists: vec!["Saffron Echo".into()], duration_ms: 150_000 + i * 7_000, ..Default::default() }, source: if i < 3 { "queue" } else { "context" }.into(), uid: format!("u{i}") }).collect();
        let words = ["Light bends where the music falls", "Every line a slow orbit, and the long ones fold over onto the next row when the Pane is narrow", "We drift past the photon sphere", "", "Nothing escapes the chorus"];
        let lines = (0..40).map(|i| LyricLine { start_ms: 2_000 + i * 4_000, text: words[i as usize % words.len()].into(), ..Default::default() }).collect();
        app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), synced: true, lines, source: "LRCLIB".into(), ..Default::default() });
        for i in 0..40u8 {
            app.meters.push(SpectrumFrame { bands: (0..64u8).map(|b| b.wrapping_mul(3).wrapping_add(i)).collect(), level: 180, vu: [200, 150], beat: i % 8 == 0, out_level: 170u8.wrapping_add(i), out_vu: [200, 150], out_bands: [180, 120, 90] });
        }
        let item = |n: usize| LibraryItem { uri: format!("spotify:playlist:p{n}"), name: format!("Playlist {n}"), subtitle: "Playlist · 42 songs".into(), kind: "playlist".into(), image_url: None, depth: 0, own: n.is_multiple_of(2), authors: vec![] };
        app.hear(singularity_proto::Event::Library(singularity_proto::Library { items: (0..30).map(item).collect() }));
        app
    }

    #[test]
    fn every_widget_stays_in_its_pane_at_every_size() {
        // a property sweep: every Widget at every width 1..=24 and then in steps to 300, every height 1..=12 and then in
        // steps to 100, drawn into a buffer with a frame of untouched cells round the Pane; no panic, nothing outside
        let mut app = full_app();
        let th = app.theme.clone();
        let widths = (1u16..=24).chain((26..=300).step_by(23)).chain([300]);
        let heights: Vec<u16> = (1u16..=12).chain((14..=100).step_by(11)).chain([100]).collect();
        // the first failure of each Widget, so one run shows them all
        let mut bad: Vec<(Widget, String)> = vec![];
        for w in widths {
            for &h in &heights {
                for slot in every_widget() {
                    if bad.iter().any(|(s, _)| *s == slot) {
                        continue;
                    }
                    let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, w + 2, h + 2));
                    app.hits.clear();
                    let outer = buf.area;
                    let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::widget_catalogue::draw(&mut buf, outer, Rect::new(1, 1, w, h), slot, &mut app, &th)));
                    if drawn.is_err() {
                        bad.push((slot, format!("{slot} {w}x{h}: panicked")));
                        continue;
                    }
                    let outside = (0..h + 2).flat_map(|y| (0..w + 2).map(move |x| (x, y))).find(|&(x, y)| (x == 0 || y == 0 || x == w + 1 || y == h + 1) && buf[(x, y)].symbol() != " ");
                    if let Some((x, y)) = outside {
                        bad.push((slot, format!("{slot} {w}x{h}: drew outside at ({x},{y})\n{}", widget_text(&buf))));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.iter().map(|(_, m)| m.as_str()).collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn top_this_week_switches_between_artists_and_tracks() {
        use singularity_proto::{Command, StatsPeriod};
        let (mut app, mut rx) = playing_app(200_000);
        while !app.layout.has(Widget::TopWeek) {
            let s = app.layout.panes().into_iter().find(|p| p.widget.is_some_and(|w| crate::layouts::options(w).contains(&Widget::TopWeek))).unwrap();
            app.swap_widget(s.id, 1);
        }
        app.stats.insert(StatsPeriod::Week, seeded_stats(StatsPeriod::Week));
        let s = render(&mut app, 160, 48);
        assert!(s.contains("top artists") && s.contains("Nova Drift"), "{s}");
        let toggle = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::TopWeekToggle).then_some(*r)).unwrap();
        click(&mut app, toggle.x + 3, toggle.y);
        let s = render(&mut app, 160, 48);
        assert!(s.contains("top tracks") && s.contains("Track number 0"), "{s}");
        sent(&mut rx);
        // a track plays on a second click
        let r = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::TopWeek(1)).then_some(*r)).unwrap();
        click(&mut app, r.x + 4, r.y);
        assert!(sent(&mut rx).is_empty());
        click(&mut app, r.x + 4, r.y);
        assert_eq!(sent(&mut rx), vec![Command::Play { uri: Some("spotify:track:t1".into()) }]);
        // back to artists: a click opens one
        let toggle = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::TopWeekToggle).then_some(*r)).unwrap();
        click(&mut app, toggle.x + 3, toggle.y);
        render(&mut app, 160, 48);
        let r = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::TopWeek(0)).then_some(*r)).unwrap();
        click(&mut app, r.x + 4, r.y);
        assert_eq!(app.page.artist().map(|a| a.uri.as_str()), Some("spotify:artist:0"));
    }

    #[test]
    fn every_swappable_pane_keeps_its_arrows_whatever_it_shows() {
        // the owner's case: cycling a narrow Pane onto a long title ("listening · 26 weeks", "starfield · demo") hid
        // the ◂ ▸ and left the Slot stuck there
        for d in 0..crate::design::DESIGNS.len() {
            let mut app = App::new(None);
            app.set_design(d);
            for (w, h) in [(80u16, 24u16), (140, 40)] {
                let swappable = |p: &Pane| p.widget.is_some_and(|w| !crate::layouts::options(w).is_empty() && w != Widget::Well);
                let slots: Vec<(Pane, Rect)> = app.layout.compute(Rect::new(0, 1, w, h - 5)).panes.into_iter().filter(|(p, _)| swappable(p)).collect();
                for (k, (_, rect)) in slots.iter().enumerate() {
                    // walk this Slot through its whole cycle; the arrows are there every step
                    for _ in 0..14 {
                        render(&mut app, w, h);
                        let now = app.layout.compute(Rect::new(0, 1, w, h - 5)).panes.into_iter().filter(|(p, _)| swappable(p)).nth(k).unwrap().0;
                        if rect.width >= 12 {
                            assert!(app.all_hits().iter().any(|(r, h)| *h == Hit::Swap(now.id, 1) && r.y == rect.y), "{} {w}x{h}: no ▸ on {now:?}", crate::design::DESIGNS[d].id);
                        }
                        app.swap_widget(now.id, 1);
                    }
                }
            }
        }
    }

    #[test]
    fn the_wheel_scrolls_an_artist_page_wherever_the_pointer_is() {
        let (mut app, _rx) = playing_app(200_000);
        let mut page = fake_artist();
        let more = page.shelves[0].clone();
        page.shelves.extend((0..6).map(|i| singularity_proto::Shelf { id: String::new(), title: format!("Shelf {i}"), ..more.clone() }));
        app.open("spotify:artist:nova", "Nova Drift", "", "artist");
        app.artist_page(page);
        render(&mut app, 200, 48);
        let wheel = |app: &mut App, x: u16, y: u16| mouse(app, MouseEventKind::ScrollDown, x as f64 + 0.5, y, false);
        // over a popular track's album name (a link of its own): the highlight moves a row (Q279), and the Shelves
        // don't move
        let row = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::TopTrack(2)).then_some(*r)).unwrap();
        let link = app.all_hits().iter().find_map(|(r, h)| (matches!(h, Hit::Link(_)) && r.y == row.y).then_some(*r)).expect("a name link on the row");
        wheel(&mut app, link.x + 1, link.y);
        render(&mut app, 200, 48);
        let a = app.page.artist().unwrap();
        assert_eq!((a.top_sel, a.shelves.offset), (1, 0));
        // below the songs, over the Shelves (Cards or not): the page scrolls by lines
        let home = app.layout.compute(Rect::new(0, 1, 200, 48 - 5)).rect_of(Widget::Home).unwrap();
        wheel(&mut app, home.right() - 3, home.bottom() - 3);
        render(&mut app, 200, 48);
        assert!(app.page.artist().unwrap().shelves.offset > 0, "the Shelves scrolled");
    }

    /// D93 (review of #213): on an artist's page Enter plays the popular track the wheel or the pointer lit last; once
    /// the Shelves move (the wheel or the keys), it goes back to them.
    #[test]
    fn enter_plays_the_popular_track_the_wheel_or_the_pointer_lit() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(200_000);
        app.open("spotify:artist:nova", "Nova Drift", "", "artist");
        app.artist_page(fake_artist());
        render(&mut app, 200, 48);
        sent(&mut rx);
        let enter = |app: &mut App, rx: &mut tokio::sync::mpsc::Receiver<Command>| {
            app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            sent(rx)
        };
        let row = |app: &App, i: usize| app.all_hits().iter().find_map(|(r, h)| (*h == Hit::TopTrack(i)).then_some(*r)).unwrap();
        let plays = |i: u32| vec![Command::PlayFrom { context_uri: "spotify:artist:nova".into(), index: i, track_uri: Some(format!("spotify:track:hit{i}")) }];
        // the wheel over the tracks
        let r = row(&app, 2);
        mouse(&mut app, MouseEventKind::ScrollDown, r.x as f64 + 2.5, r.y, false);
        assert_eq!(enter(&mut app, &mut rx), plays(1));
        // the keys go to the Shelves, and Enter with them
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert!(!enter(&mut app, &mut rx).iter().any(|c| matches!(c, Command::PlayFrom { .. })), "Enter opens the lit Card");
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        render(&mut app, 200, 48);
        // the pointer over a track
        let r = row(&app, 4);
        app.mouse(MouseEvent { kind: MouseEventKind::Moved, column: r.x + 2, row: r.y, modifiers: KeyModifiers::NONE });
        assert_eq!(enter(&mut app, &mut rx), plays(4));
        // the wheel over the Shelves: Enter is theirs again
        let home = app.layout.compute(Rect::new(0, 1, 200, 48 - 5)).rect_of(Widget::Home).unwrap();
        mouse(&mut app, MouseEventKind::ScrollDown, home.right() as f64 - 2.5, home.bottom() - 3, false);
        assert!(app.page.artist().is_some_and(|a| !a.top_lit));
    }

    // ── Ambient Widgets (#44) ──

    #[test]
    fn every_ambient_widget_stays_inside_its_pane_at_any_size() {
        use singularity_proto::{Item, QueueEntry};
        let (mut app, _rx) = playing_app(200_000);
        app.playback.item.as_mut().unwrap().name = "Łódź à la carte, vol. 2!".into();
        app.playback.queue = (0..6).map(|i| QueueEntry { item: Item { uri: format!("spotify:track:q{i}"), name: format!("Song {i}"), duration_ms: 150_000 + i * 30_000, ..Default::default() }, source: if i < 2 { "queue" } else { "context" }.into(), uid: String::new() }).collect();
        app.covers.insert("https://i.scdn.co/image/c", image::RgbImage::from_pixel(64, 64, image::Rgb([200, 60, 40])));
        app.playback.item.as_mut().unwrap().cover_url = Some("https://i.scdn.co/image/c".into());
        let th = app.theme.clone();
        type Draw = fn(&mut ratatui::buffer::Buffer, Rect, &mut App, &crate::theme::Theme);
        let demos: [(&str, Draw); 3] = [("starfield", crate::ambient::starfield), ("marquee", crate::ambient::marquee), ("glow", crate::ambient::glow)];
        for (name, draw) in demos {
            for (w, h) in [(12u16, 3u16), (20, 5), (40, 8), (80, 14), (160, 30)] {
                let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, w + 2, h + 2));
                for _ in 0..3 {
                    draw(&mut buf, Rect::new(1, 1, w, h), &mut app, &th);
                }
                for y in 0..h + 2 {
                    for x in 0..w + 2 {
                        if x == 0 || y == 0 || x == w + 1 || y == h + 1 {
                            assert_eq!(buf[(x, y)].symbol(), " ", "{name} {w}x{h}: drew outside at ({x},{y})");
                        }
                    }
                }
            }
        }
        // the starfield costs next to nothing: 600 stars at 160×30, well under a millisecond a frame in release
        // (a debug build is far slower; this only catches a mistake that makes it heavy)
        let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 160, 30));
        let t0 = std::time::Instant::now();
        for _ in 0..100 {
            crate::ambient::starfield(&mut buf, Rect::new(0, 0, 160, 30), &mut app, &th);
        }
        let per = t0.elapsed().as_secs_f64() * 1000.0 / 100.0;
        assert!(per < 8.0, "starfield {per:.2} ms a frame");
        // the marquee spells the title in big pixels (accents fall back)
        let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 160, 10));
        crate::ambient::marquee(&mut buf, Rect::new(0, 0, 160, 10), &mut app, &th);
        let s: String = (0..10).map(|y| (0..160).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect();
        assert!(s.contains('█') || s.contains('▀'), "{s}");
    }

    // ── Lyrics (#14) ──

    /// A request sent just before the link to the Daemon dropped is never answered: once connected again, the lyrics
    /// are asked for again.
    #[test]
    fn a_reconnect_asks_for_the_lyrics_again() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(200_000);
        app.playback.item.as_mut().unwrap().uri = "spotify:track:s".into();
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::GetLyrics { uri: "spotify:track:s".into(), words: false }]);
        app.link = Link::Connecting;
        app.tick();
        app.link = Link::Connected { version: "test".into() };
        app.on_connected();
        app.tick();
        assert!(sent(&mut rx).contains(&Command::GetLyrics { uri: "spotify:track:s".into(), words: false }), "asked again");
    }

    #[test]
    fn lyrics_follow_the_song_and_a_click_seeks() {
        use singularity_proto::{Command, LyricLine, Lyrics};
        let (mut app, mut rx) = playing_app(200_000);
        app.playback.item.as_mut().unwrap().uri = "spotify:track:s".into();
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::GetLyrics { uri: "spotify:track:s".into(), words: false }], "asked once for the new track");
        app.tick();
        assert!(sent(&mut rx).is_empty());
        // a karaoke Pane coming on screen asks again, for word timing too (D67); once
        app.layout = app.layout.replace(app.layout.pane_of(Widget::Lyrics).unwrap(), Widget::Karaoke).unwrap();
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::GetLyrics { uri: "spotify:track:s".into(), words: true }]);
        app.layout = app.layout.replace(app.layout.pane_of(Widget::Karaoke).unwrap(), Widget::Lyrics).unwrap();
        app.tick();
        assert!(sent(&mut rx).is_empty(), "word timing already asked for: lyrics alone needn't ask again");
        let lines = (0..20).map(|i| LyricLine { start_ms: i * 5_000, text: format!("line {i}"), ..Default::default() }).collect();
        app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), synced: true, lines, source: "Musixmatch".into(), ..Default::default() });
        app.playback.position_ms = 31_000; // line 6 plays
        app.playback.timestamp_ms = singularity_proto::now_ms();
        let s = render(&mut app, 160, 48);
        assert!(s.lines().any(|l| l.contains("0:30") && l.contains("line 6")) && s.contains("lyrics: Musixmatch"), "{s}");
        let l9 = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::Lyric(45_000)).then_some(*r)).unwrap();
        click(&mut app, l9.x + 10, l9.y);
        assert_eq!(sent(&mut rx), vec![Command::Seek { position_ms: 45_000 }]);
        // with the words delayed (`lyrics.delay_ms`), the music goes to where the line will show
        app.config.lyrics.delay_ms = 250;
        click(&mut app, l9.x + 10, l9.y);
        assert_eq!(sent(&mut rx), vec![Command::Seek { position_ms: 45_250 }]);
        app.config.lyrics.delay_ms = 0;
        // none: a calm empty state that says why
        app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), ..Default::default() });
        assert!(render(&mut app, 160, 48).contains("no lyrics for this one"));
        app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), missing: "no lyrics on Spotify or LRCLIB".into(), ..Default::default() });
        assert!(render(&mut app, 160, 48).contains("no lyrics on Spotify or LRCLIB"));
    }

    /// The lyrics Pane alone, `w` columns wide: its rows as text.
    fn lyrics_pane(app: &mut App, w: u16, h: u16) -> Vec<String> {
        let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, w, h));
        app.hits.clear();
        let th = app.theme.clone();
        crate::lyrics::draw(&mut buf, Rect::new(0, 0, w, h), app, &th);
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string()).collect()
    }

    #[test]
    fn long_lyric_lines_wrap_and_the_current_one_stays_whole() {
        use singularity_proto::{LyricLine, Lyrics};
        let (mut app, _rx) = playing_app(400_000);
        app.playback.item.as_mut().unwrap().uri = "spotify:track:s".into();
        let long = "and the long ones fold over onto the next row when the Pane is narrow";
        let lines = (0..30).map(|i| LyricLine { start_ms: i * 5_000, text: if i % 3 == 1 { format!("{i} {long}") } else { format!("line {i}") }, ..Default::default() }).collect();
        app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), synced: true, lines, source: "LRCLIB".into(), ..Default::default() });
        let at = |app: &mut App, ms: u64| {
            app.playback.position_ms = ms;
            app.playback.timestamp_ms = singularity_proto::now_ms();
        };
        for w in [20u16, 26, 34, 60] {
            for line in 0..30u64 {
                at(&mut app, line * 5_000 + 100);
                let rows = lyrics_pane(&mut app, w, 12);
                // the current line's rows are all in view and, joined, are the whole line: nothing cut
                let mut ys: Vec<u16> = app.all_hits().iter().filter(|(_, h)| *h == Hit::Lyric(line * 5_000)).map(|(r, _)| r.y).collect();
                ys.sort();
                // text starts after the stamp column when there is one
                let col = if w >= 36 { 9 } else { 3 };
                let joined = ys.iter().map(|&y| rows[y as usize].chars().skip(col).collect::<String>().trim().to_string()).collect::<Vec<_>>().join(" ");
                let whole = if line % 3 == 1 { format!("{line} {long}") } else { format!("line {line}") };
                assert_eq!(joined, whole, "{w} at line {line}: {rows:#?}");
                assert!(ys.windows(2).all(|p| p[1] == p[0] + 1) && ys.last() < Some(&11), "{w} at line {line}: {rows:#?}");
                // no line's tail alone on the top row: every line shown starts with its timestamp
                if w >= 36 && !ys.contains(&1) {
                    assert!(rows[1].trim().is_empty() || rows[1].contains(':'), "{w} at line {line}: {rows:#?}");
                }
            }
        }
        // the timestamp only on a line's first row, the bar on all of them
        at(&mut app, 5_100);
        let rows = lyrics_pane(&mut app, 40, 12);
        let i = rows.iter().position(|r| r.contains("0:05  │ 1 and")).unwrap();
        assert!(rows[i + 1].starts_with("       │ ") && !rows[i + 1].contains(':'), "{rows:#?}");
        // the rows are kept between frames: another song with as many lines, at the same width, is wrapped afresh
        app.playback.item.as_mut().unwrap().uri = "spotify:track:t".into();
        let lines = (0..30).map(|i| LyricLine { start_ms: i * 5_000, text: format!("another song {i}"), ..Default::default() }).collect();
        app.lyrics_event(Lyrics { uri: "spotify:track:t".into(), synced: true, lines, source: "LRCLIB".into(), ..Default::default() });
        let rows = lyrics_pane(&mut app, 40, 12);
        assert!(rows.iter().any(|r| r.contains("another song 1")) && !rows.iter().any(|r| r.contains("long")), "{rows:#?}");
    }

    /// The owner's report (2026-11-05): a tall Pane put a blank row between lyric lines, which read as each line split
    /// in two, and a wide one centred a narrow column. Lines follow each other row by row from the left edge.
    /// The exception since #53 (the owner's contact sheet marks, "centre it so a large Pane looks balanced"): a big Pane
    /// (120 columns and more) holds them as a block in its middle, still row by row, `[mm:ss] text` like a log.
    #[test]
    fn lyric_lines_follow_each_other_from_the_left_edge_and_a_big_pane_centres_them() {
        use singularity_proto::{LyricLine, Lyrics};
        let (mut app, _rx) = playing_app(400_000);
        app.playback.item.as_mut().unwrap().uri = "spotify:track:s".into();
        let lines = (0..200).map(|i| LyricLine { start_ms: i * 5_000, text: format!("line {i} of the song"), ..Default::default() }).collect();
        app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), synced: true, lines, source: "LRCLIB".into(), ..Default::default() });
        app.playback.position_ms = 300_100;
        app.playback.timestamp_ms = singularity_proto::now_ms();
        for (w, h) in [(72u16, 27u16), (40, 12), (90, 30), (120, 36), (160, 48), (256, 64)] {
            let rows = lyrics_pane(&mut app, w, h);
            let body = &rows[..h as usize - 1];
            // the block: the stamps and the song's widest line ("line 199 of the song"), 9 + 20 columns, in the middle
            // of the Pane's 1-column margins; its lines go past ten minutes, so the stamps take 5 columns
            let col = if w >= 120 { 1 + (w as usize - 2 - 29) / 2 } else { 1 };
            assert!(body[1..].iter().all(|r| r.chars().skip(col + 9).collect::<String>().starts_with("line ") && r.chars().take(col).all(|c| c == ' ')) && body[0].is_empty(), "{w}x{h}: every row a line, from column {col}: {rows:#?}");
            let i = body.iter().position(|r| r.contains("line 60 of")).unwrap();
            assert_eq!(i, 1 + (h as usize - 2) / 3, "{w}x{h}: the current line a third down");
            assert!(body[i + 1].contains("line 61 of"), "{w}x{h}: the next line on the next row: {rows:#?}");
        }
    }

    #[test]
    fn unsynced_lyrics_scroll_by_rows_and_stop_at_the_end() {
        use singularity_proto::{LyricLine, Lyrics};
        let (mut app, _rx) = playing_app(400_000);
        app.playback.item.as_mut().unwrap().uri = "spotify:track:s".into();
        let lines = (0..10).map(|i| LyricLine { start_ms: 0, text: format!("line {i} with words enough to wrap"), ..Default::default() }).collect();
        app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), synced: false, lines, source: "LRCLIB".into(), ..Default::default() });
        assert!(app.lyrics.wheel_lyrics(1_000));
        let rows = lyrics_pane(&mut app, 20, 8);
        assert!(rows[6].contains("wrap") && rows[7].trim() == "LRCLIB · unsynced", "the last row of the last line ends the view: {rows:#?}");
        // clamped, so the wheel turns back at once
        app.lyrics.wheel_lyrics(-1);
        let back = lyrics_pane(&mut app, 20, 8);
        assert_eq!(back[1..7], rows[0..6], "a row back: {back:#?}");
    }

    #[test]
    fn unsynced_lyrics_follow_the_song_until_the_wheel_takes_over() {
        use singularity_proto::{LyricLine, Lyrics};
        let (mut app, _rx) = playing_app(400_000);
        app.playback.item.as_mut().unwrap().uri = "spotify:track:s".into();
        let lines = (0..60).map(|i| LyricLine { start_ms: 0, text: format!("line {i}"), ..Default::default() }).collect();
        app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), synced: false, lines, source: "LRCLIB".into(), ..Default::default() });
        let at = |app: &mut App, ms: u64| {
            app.playback.position_ms = ms;
            app.playback.timestamp_ms = singularity_proto::now_ms();
        };
        // the start: from the top; halfway: about the middle of the words a third of the way down the view
        at(&mut app, 0);
        let rows = lyrics_pane(&mut app, 30, 13);
        assert_eq!((rows[0].trim(), rows[1].trim()), ("", "line 0"), "{rows:#?}");
        at(&mut app, 200_000);
        let rows = lyrics_pane(&mut app, 30, 13);
        assert_eq!(rows[4].trim(), "line 30", "{rows:#?}");
        // the wheel moves the view: it stays where the reader put it as the song goes on
        app.lyrics.wheel_lyrics(-3);
        let held = lyrics_pane(&mut app, 30, 13);
        assert_eq!(held[7].trim(), "line 30", "{held:#?}");
        at(&mut app, 300_000);
        assert_eq!(lyrics_pane(&mut app, 30, 13), held);
    }

    // ── Album & artist pages, history (#11) ──

    fn fake_artist() -> singularity_proto::ArtistPage {
        use singularity_proto::{Card, Shelf, TrackRow};
        let top = (0..10).map(|i| TrackRow { uri: format!("spotify:track:hit{i}"), name: format!("Hit {i}"), artists: vec!["Nova Drift".into()], album: "Orbits".into(), album_uri: Some("spotify:album:orbits".into()), duration_ms: 200_000, playable: true, ..Default::default() }).collect();
        let card = |n: &str| Card { uri: format!("spotify:album:{n}"), name: n.into(), subtitle: "2024 · Album".into(), image_url: None, kind: "album".into() };
        singularity_proto::ArtistPage { uri: "spotify:artist:nova".into(), name: "Nova Drift".into(), monthly_listeners: Some(1_234_567), image_url: None, top_tracks: top, shelves: vec![Shelf { id: String::new(), title: "Albums".into(), kind: "shelf".into(), cards: vec![card("orbits"), card("drift")] }] }
    }

    #[test]
    fn names_are_links_and_history_walks_back_and_forth() {
        use singularity_proto::Command;
        let (mut app, mut rx) = library_app();
        render(&mut app, 160, 48);
        let r = side_rect(&app, 1);
        click(&mut app, r.x + 3, r.y);
        sent(&mut rx);
        let mut p = page(0, 10, 10);
        for (i, t) in p.tracks.iter_mut().enumerate() {
            t.artist_uris = vec![format!("spotify:artist:a{i}")];
            t.album_uri = Some("spotify:album:orbits".into());
        }
        p.tracks[0].artist_uris = vec!["spotify:artist:nova".into()];
        app.track_page(p);
        render(&mut app, 200, 48);
        // sort the list, so we can see it's remembered later
        app.run(Action::SortTitle);
        let s = render(&mut app, 200, 48);
        assert!(s.contains("Title ↑"));
        // click an artist's name in a row: their page opens
        let link = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Link(l) if l.uri == "spotify:artist:nova").then_some(*r)).unwrap();
        click(&mut app, link.x, link.y);
        assert_eq!(sent(&mut rx), vec![Command::GetArtist { uri: "spotify:artist:nova".into() }]);
        app.artist_page(fake_artist());
        let s = render(&mut app, 200, 48);
        assert!(s.contains("Nova Drift") && s.contains("1 234 567 monthly listeners") && s.contains("Popular") && s.contains("Hit 0") && s.contains("Albums"), "{s}");
        // a release opens its track list
        let card = card_rect_any(&app);
        click(&mut app, card.x + 2, card.y + 1);
        assert_eq!(sent(&mut rx), vec![Command::GetTracks { uri: "spotify:album:orbits".into() }]);
        // back: the artist (from cache), back again: Liked Songs, still sorted
        app.key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
        assert!(app.page.artist().is_some() && sent(&mut rx).is_empty(), "no refetch");
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.list_view().map(|v| (v.uri.as_str(), v.sort.is_some())), Some(("spotify:collection", true)));
        // forward again
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT));
        assert!(app.page.artist().is_some());
        // double-click a popular track: the artist's context from there
        render(&mut app, 200, 48);
        let row = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::TopTrack(2)).then_some(*r)).unwrap();
        click(&mut app, row.x + 6, row.y);
        click(&mut app, row.x + 6, row.y);
        assert_eq!(sent(&mut rx), vec![Command::PlayFrom { context_uri: "spotify:artist:nova".into(), index: 2, track_uri: Some("spotify:track:hit2".into()) }]);
    }

    fn card_rect_any(app: &App) -> Rect {
        app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Card(_)).then_some(*r)).unwrap()
    }

    // ── Search (#10) ──

    #[test]
    fn search_while_typing_with_chips_and_recents() {
        use singularity_proto::{Card, Command, SearchResults, TrackRow};
        let (mut app, mut rx) = playing_app(1);
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
        assert!(matches!(app.page, crate::app::Page::Search));
        for c in "nova".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            app.tick();
        }
        assert!(sent(&mut rx).is_empty(), "nothing while typing");
        std::thread::sleep(crate::search::DEBOUNCE + std::time::Duration::from_millis(20));
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::Search { query: "nova".into() }]);
        let card = |n: &str, k: &str| Card { uri: format!("spotify:{k}:{n}"), name: n.into(), subtitle: k.into(), image_url: None, kind: k.into() };
        let tracks = (0..8).map(|i| TrackRow { uri: format!("spotify:track:n{i}"), name: format!("Nova song {i}"), artists: vec!["Nova Drift".into()], artist_uris: vec!["spotify:artist:nova".into()], duration_ms: 200_000, playable: true, ..Default::default() }).collect();
        app.searching_mut().unwrap().receive(SearchResults { query: "nova".into(), top: vec![card("Nova Drift", "artist")], tracks, artists: vec![card("Nova Drift", "artist")], albums: vec![card("Event Horizon", "album")], playlists: vec![], podcasts: vec![], episodes: vec![], audiobooks: vec![], error: None });
        let s = render(&mut app, 200, 64);
        assert!(s.contains("Songs") && s.contains("Nova song 4") && !s.contains("Nova song 5"), "All shows five songs:\n{s}");
        assert!(s.contains("Top results") && s.contains("Albums"));
        // the Songs chip by keyboard: all eight
        app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert!(render(&mut app, 200, 64).contains("Nova song 7"));
        // Albums chip by mouse; opening one remembers the search
        let chip = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::Chip(3)).then_some(*r)).unwrap();
        click(&mut app, chip.x + 1, chip.y);
        render(&mut app, 200, 64);
        let c = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Card(_)).then_some(*r)).unwrap();
        click(&mut app, c.x + 2, c.y + 1);
        assert_eq!(sent(&mut rx), vec![Command::GetTracks { uri: "spotify:album:Event Horizon".into() }]);
        assert_eq!(app.search.recent(), ["nova"]);
        // back to the search, results and chip intact
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.searching().map(|s| (s.query(), s.chip)), Some(("nova", 3)));
        // an empty query lists recent searches
        for _ in 0..4 {
            app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }
        let s = render(&mut app, 200, 64);
        assert!(s.contains("Recent searches") && s.contains("  nova"), "{s}");
    }

    /// Owner, after #55: in the smallest Home, search found songs you couldn't see or scroll to. There the songs fill the
    /// rows under the chips (the highlight's window follows ↓ and the wheel), then the Shelves take their place, and
    /// ↑ (or the wheel up) from the Shelves' top brings the songs back.
    #[test]
    fn a_tiny_homes_search_shows_its_results_and_scrolls_through_them() {
        use crate::layout::{Axis, Node, Size, Widget};
        use singularity_proto::{Card, SearchResults, TrackRow};
        let (mut app, _rx) = playing_app(1);
        let (sw, sh) = crate::needs::smallest(Widget::Home);
        for w in [sw, 40] {
            app.layout = Node::split(Axis::Vertical, Size::Cells(sh), Node::split(Axis::Horizontal, Size::Cells(w), Node::pane(Widget::Home), Node::pane(Widget::Lyrics)), Node::pane(Widget::Queue)).into();
            app.focus = app.layout.pane_of(Widget::Home);
            render(&mut app, 100, 30);
            app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
            for c in "nova".chars() {
                app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            }
            let tracks = (1..=4).map(|i| TrackRow { uri: format!("spotify:track:t{i}"), name: format!("S{i}"), duration_ms: 60_000, ..Default::default() }).collect();
            let artists = vec![Card { uri: "spotify:artist:a".into(), name: "Arty".into(), subtitle: String::new(), image_url: None, kind: "artist".into() }];
            receive_search(&mut app, SearchResults { query: "nova".into(), tracks, artists, ..Default::default() });
            // the Pane's rows inside its frame: the bar, the chips, then the first two songs
            let inside = |app: &mut App| -> Vec<String> {
                let s = render(app, 100, 30);
                let by = s.lines().position(|r| r.contains('⌕')).expect("the search bar");
                s.lines().skip(by).take(sh as usize - 2).map(|r| r.chars().skip(1).take(w as usize - 2).collect::<String>()).collect()
            };
            let rows = inside(&mut app);
            assert!(rows[2].contains("S1") && rows[3].contains("S2"), "{w} wide: {rows:#?}");
            // ↑ (or ←, →) on the first song: nothing moves, and the Shelves get no highlight of their own (review of #79:
            // the Shelves showed while Enter played the hidden song)
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            for code in [KeyCode::Up, KeyCode::Left, KeyCode::Right, KeyCode::Up] {
                app.key(KeyEvent::new(code, KeyModifiers::NONE));
                assert!(app.searching().is_some_and(|s| s.track_sel == Some(0) && s.shelves.sel.is_none()), "{code:?}");
            }
            assert_eq!(inside(&mut app)[2..], rows[2..], "the songs still show");
            // ↓ to the last song: the window follows it
            for _ in 0..3 {
                app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            }
            let rows = inside(&mut app);
            assert!(rows[3].contains("S4"), "{rows:#?}");
            // ↓ once more: into the Shelves, which take the songs' place
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            let rows = inside(&mut app);
            assert!(rows[2..].iter().any(|r| r.contains("Art")) && !rows.iter().any(|r| r.contains("S4")), "{rows:#?}");
            // ↑ from their top: the last song again
            app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
            assert_eq!(app.searching().and_then(|s| s.track_sel), Some(3));
            assert!(inside(&mut app)[3].contains("S4"));
            // the wheel: over the last song down into the Shelves, and up again
            let y = render(&mut app, 100, 30).lines().position(|r| r.contains('⌕')).unwrap() as u16 + 3;
            let wheel = |app: &mut App, kind: MouseEventKind| app.mouse(MouseEvent { kind, column: 3, row: y, modifiers: KeyModifiers::NONE });
            // (the highlight goes with them, Q279)
            wheel(&mut app, MouseEventKind::ScrollDown);
            assert!(app.searching().is_some_and(|s| s.showing_shelves() && s.track_sel.is_none() && s.shelves.sel.is_some()));
            assert!(!inside(&mut app).iter().any(|r| r.contains("S4")));
            wheel(&mut app, MouseEventKind::ScrollUp);
            assert!(app.searching().is_some_and(|s| !s.showing_shelves() && s.track_sel == Some(3)));
            assert!(inside(&mut app)[3].contains("S4"));
            app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        }
        // a Home with room keeps its headings
        app.layout = Node::split(Axis::Vertical, Size::Cells(20), Node::pane(Widget::Home), Node::pane(Widget::Queue)).into();
        app.focus = app.layout.pane_of(Widget::Home);
        render(&mut app, 100, 30);
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
        for c in "nova".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        let tracks = vec![TrackRow { uri: "spotify:track:t1".into(), name: "S1".into(), ..Default::default() }];
        receive_search(&mut app, SearchResults { query: "nova".into(), tracks, ..Default::default() });
        let s = render(&mut app, 100, 30);
        assert!(s.contains("Songs") && s.contains("S1"), "{s}");
    }

    /// #82 (owner Q136): in a Search Pane, short or with room, a highlighted song is the only highlight: ↑ on the
    /// first song, ← and → do nothing (they gave a Shelf a second highlight, and Enter still played the song); Home
    /// and End go to the first and last song, PgUp and PgDn page through the songs.
    #[test]
    fn a_search_keeps_one_highlight_and_pages_through_its_songs() {
        use crate::layout::{Axis, Node, Size, Widget};
        use singularity_proto::{Card, SearchResults, TrackRow};
        let (_, sh) = crate::needs::smallest(Widget::Home);
        for (height, short) in [(20, false), (sh, true)] {
            let (mut app, _rx) = playing_app(1);
            app.layout = Node::split(Axis::Vertical, Size::Cells(height), Node::pane(Widget::Home), Node::pane(Widget::Queue)).into();
            app.focus = app.layout.pane_of(Widget::Home);
            render(&mut app, 100, 30);
            app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
            for c in "nova".chars() {
                app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            }
            let tracks = (1..=30).map(|i| TrackRow { uri: format!("spotify:track:t{i}"), name: format!("S{i}"), duration_ms: 60_000, ..Default::default() }).collect();
            let artists = vec![Card { uri: "spotify:artist:a".into(), name: "Arty".into(), subtitle: String::new(), image_url: None, kind: "artist".into() }];
            receive_search(&mut app, SearchResults { query: "nova".into(), tracks, artists, ..Default::default() });
            render(&mut app, 100, 30);
            assert!(app.searching().is_some_and(|s| s.short == short && s.shelves.sel.is_none()), "{height}");
            let key = |app: &mut App, code: KeyCode| {
                app.key(KeyEvent::new(code, KeyModifiers::NONE));
                render(app, 100, 30);
                app.searching().map(|s| (s.track_sel, s.shelves.sel.is_some())).unwrap()
            };
            // All: five songs
            assert_eq!(key(&mut app, KeyCode::Down), (Some(0), false), "{height}: the first song");
            for code in [KeyCode::Up, KeyCode::Left, KeyCode::Right, KeyCode::PageUp, KeyCode::Home, KeyCode::Up] {
                assert_eq!(key(&mut app, code), (Some(0), false), "{height}, {code:?}: the first song stays the only highlight");
            }
            assert_eq!(key(&mut app, KeyCode::End), (Some(4), false), "{height}: the last song");
            assert_eq!(key(&mut app, KeyCode::Right), (Some(4), false), "{height}");
            assert_eq!(key(&mut app, KeyCode::Home), (Some(0), false), "{height}");
            // Songs: all thirty, more than show; PgDn and PgUp move a window's worth, and stop at the ends
            assert_eq!(key(&mut app, KeyCode::Tab), (None, false));
            assert_eq!(key(&mut app, KeyCode::Down), (Some(0), false));
            let page = app.searching().map(|s| s.song_rows).unwrap();
            assert!(page > 1 && page < 30, "{height}: {page}");
            assert_eq!(key(&mut app, KeyCode::PageDown), (Some(page), false), "{height}");
            for _ in 0..30 / page + 1 {
                key(&mut app, KeyCode::PageDown);
            }
            assert_eq!(key(&mut app, KeyCode::PageDown), (Some(29), false), "{height}: the last song");
            assert_eq!(key(&mut app, KeyCode::PageUp), (Some(29 - page), false), "{height}");
            for code in [KeyCode::Left, KeyCode::Right] {
                assert_eq!(key(&mut app, code), (Some(29 - page), false), "{height}, {code:?}");
            }
            for _ in 0..30 / page + 1 {
                key(&mut app, KeyCode::PageUp);
            }
            assert_eq!(key(&mut app, KeyCode::PageUp), (Some(0), false), "{height}: the first song");
            assert_eq!(key(&mut app, KeyCode::End), (Some(29), false), "{height}");
            assert_eq!(key(&mut app, KeyCode::Home), (Some(0), false), "{height}");
            // ↓ past the last song still goes into the Shelves (under All, where there are some): one highlight there
            assert_eq!(key(&mut app, KeyCode::BackTab), (None, false));
            assert_eq!(key(&mut app, KeyCode::Down), (Some(0), false));
            let songs = app.searching().map(|s| s.songs()).unwrap();
            for _ in 0..songs - 1 {
                key(&mut app, KeyCode::Down);
            }
            assert_eq!(key(&mut app, KeyCode::Down).0, None, "{height}");
            assert!(app.searching().is_some_and(|s| s.shelves.sel.is_some()), "{height}");
        }
    }

    /// #82 review: a right-click on a Card while a song is highlighted gave the Card its highlight beside the song's;
    /// after Esc both showed and Enter played the song. The Card's menu takes the highlight from the song.
    #[test]
    fn a_cards_menu_takes_the_highlight_from_the_search_song() {
        use crate::layout::{Axis, Node, Size, Widget};
        use singularity_proto::{Card, Command, SearchResults, TrackRow};
        let (mut app, mut rx) = playing_app(1);
        app.layout = Node::split(Axis::Vertical, Size::Cells(20), Node::pane(Widget::Home), Node::pane(Widget::Queue)).into();
        app.focus = app.layout.pane_of(Widget::Home);
        render(&mut app, 100, 30);
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
        for c in "nova".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        let tracks = (1..=3).map(|i| TrackRow { uri: format!("spotify:track:t{i}"), name: format!("S{i}"), duration_ms: 60_000, ..Default::default() }).collect();
        let artists = vec![Card { uri: "spotify:artist:a".into(), name: "Arty".into(), subtitle: String::new(), image_url: None, kind: "artist".into() }];
        receive_search(&mut app, SearchResults { query: "nova".into(), tracks, artists, ..Default::default() });
        render(&mut app, 100, 30);
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        render(&mut app, 100, 30);
        assert_eq!(app.searching().map(|s| (s.track_sel, s.shelves.sel.is_some())), Some((Some(0), false)));
        let card = app.hits.iter().find_map(|(r, h)| matches!(h, crate::app::Hit::Card(_)).then_some(*r)).expect("a Card");
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: card.x + 1, row: card.y + 1, modifiers: KeyModifiers::NONE });
        assert!(app.popup.is_some(), "the Card's menu");
        assert_eq!(app.searching().map(|s| (s.track_sel, s.shelves.sel.is_some())), Some((None, true)), "the Card's highlight only");
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        render(&mut app, 100, 30);
        assert_eq!(app.searching().map(|s| (s.track_sel, s.shelves.sel.is_some())), Some((None, true)));
        sent(&mut rx);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!sent(&mut rx).iter().any(|c| matches!(c, Command::Play { uri: Some(u) } if u.starts_with("spotify:track:"))), "Enter doesn't play the song");
    }

    #[test]
    fn picking_the_recent_search_just_cleared_runs_it_again() {
        // #8: Esc cleared the query but the Client still thought "nova" was sent, so picking it sent nothing
        use singularity_proto::{Command, SearchResults};
        let (mut app, mut rx) = playing_app(1);
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
        for c in "nova".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        std::thread::sleep(crate::search::DEBOUNCE + std::time::Duration::from_millis(20));
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::Search { query: "nova".into() }]);
        receive_search(&mut app, SearchResults { query: "nova".into(), ..Default::default() });
        remember_search(&mut app, "nova");
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        // Enter on the empty query picks the highlighted recent search: it goes out at once, no debounce
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::Search { query: "nova".into() }], "the picked search runs again");
    }

    #[test]
    fn a_failed_search_says_so_and_enter_asks_again() {
        use singularity_proto::{Command, SearchResults};
        let (mut app, mut rx) = playing_app(1);
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
        for c in "nova".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        std::thread::sleep(crate::search::DEBOUNCE + std::time::Duration::from_millis(20));
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::Search { query: "nova".into() }]);
        app.searching_mut().unwrap().receive(SearchResults { query: "nova".into(), error: Some("Spotify didn't answer within 12 s".into()), ..Default::default() });
        let s = render(&mut app, 120, 40);
        assert!(s.contains("search failed: Spotify didn't answer") && !s.contains("searching…"), "{s}");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.tick();
        assert_eq!(sent(&mut rx), vec![Command::Search { query: "nova".into() }], "the same words go out again");
        assert!(render(&mut app, 120, 40).contains("searching…"));
    }

    /// Search with `words` typed and, if `found`, three songs by one artist found for them (else nothing found);
    /// `answered: false` leaves it waiting for Spotify.
    fn searched(words: &str, answered: bool, found: bool) -> (App, tokio::sync::mpsc::Receiver<singularity_proto::Command>) {
        use singularity_proto::{SearchResults, TrackRow};
        let (mut app, rx) = playing_app(1);
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
        for c in words.chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        if answered {
            let tracks = if found { (0..3).map(|i| TrackRow { uri: format!("spotify:track:n{i}"), name: format!("Nova song {i}"), artists: vec!["Nova Drift".into()], artist_uris: vec!["spotify:artist:nova".into()], duration_ms: 200_000, playable: true, ..Default::default() }).collect() } else { vec![] };
            receive_search(&mut app, SearchResults { query: words.into(), tracks, ..Default::default() });
        }
        render(&mut app, 120, 40);
        (app, rx)
    }

    /// Where a hit box of a song row of Search's results is (a row, its artist link or its ♥).
    fn on_song_row(app: &App, want: impl Fn(&Hit) -> bool) -> Rect {
        let rows: Vec<Rect> = app.all_hits().iter().filter(|(_, h)| matches!(h, Hit::SearchTrack(_))).map(|(r, _)| *r).collect();
        app.all_hits().iter().find(|(r, h)| want(h) && rows.iter().any(|s| s.y == r.y)).map(|(r, _)| *r).expect("no such hit on a song row")
    }

    /// #181 (Q210 B): a search is kept as a recent search when a result is used, also through the ways that were
    /// missed (an artist name in a song row, the song's menu, its ♥), and its words are kept when Esc clears them or
    /// Search is left, if their results showed. One entry per search, the same words never twice.
    #[test]
    fn every_way_of_using_a_search_keeps_it_as_a_recent_search() {
        // the artist name in a song row: the artist's page opens
        let (mut app, _rx) = searched("nova", true, true);
        let r = on_song_row(&app, |h| matches!(h, Hit::Link(l) if l.name == "Nova Drift"));
        click(&mut app, r.x, r.y);
        assert!(matches!(app.page, crate::app::Page::Artist(_)), "the artist's page");
        assert_eq!(app.search.recent(), ["nova"], "the artist link");
        // the song's menu: kept once an item is used, not when it is only opened and closed
        let (mut app, _rx) = searched("nova", true, true);
        let r = on_song_row(&app, |h| matches!(h, Hit::SearchTrack(1)));
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: r.x + 2, row: r.y, modifiers: KeyModifiers::NONE });
        assert!(app.menu().is_some(), "the song's menu");
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.search.recent().is_empty(), "a menu closed unused: {:?}", app.search.recent());
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: r.x + 2, row: r.y, modifiers: KeyModifiers::NONE });
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.menu().is_none());
        assert_eq!(app.search.recent(), ["nova"], "the song's menu");
        // a Card's menu (Q224): the same, kept once an item is used (Play), not when it is only opened and closed
        let (mut app, _rx) = searched("nova", false, false);
        let artists = vec![singularity_proto::Card { uri: "spotify:artist:nova".into(), name: "Nova Drift".into(), subtitle: String::new(), image_url: None, kind: "artist".into() }];
        receive_search(&mut app, singularity_proto::SearchResults { query: "nova".into(), artists, ..Default::default() });
        render(&mut app, 120, 40);
        let card = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Card(_)).then_some(*r)).expect("a Card");
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: card.x + 1, row: card.y + 1, modifiers: KeyModifiers::NONE });
        assert!(app.menu().is_some(), "the Card's menu");
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.search.recent().is_empty(), "a Card's menu closed unused: {:?}", app.search.recent());
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: card.x + 1, row: card.y + 1, modifiers: KeyModifiers::NONE });
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.menu().is_none());
        assert_eq!(app.search.recent(), ["nova"], "a Card's menu");
        // the song's ♥
        let (mut app, mut rx) = searched("nova", true, true);
        let r = on_song_row(&app, |h| matches!(h, Hit::Save(l) if l.uri == "spotify:track:n0"));
        click(&mut app, r.x, r.y);
        assert!(sent(&mut rx).iter().any(|c| matches!(c, singularity_proto::Command::SetSaved { uri, .. } if uri == "spotify:track:n0")), "the ♥ likes it");
        assert_eq!(app.search.recent(), ["nova"], "the ♥");
        // Esc with the results shown: the words are kept, and cleared
        let (mut app, _rx) = searched("nova", true, true);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.searching().map(|s| s.query()), Some(""));
        assert_eq!(app.search.recent(), ["nova"], "Esc with results shown");
        // Esc with none shown: not yet answered, or nothing found
        for (answered, why) in [(false, "no answer yet"), (true, "nothing found")] {
            let (mut app, _rx) = searched("nova", answered, false);
            app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert_eq!(app.searching().map(|s| s.query()), Some(""));
            assert!(app.search.recent().is_empty(), "Esc with {why}: {:?}", app.search.recent());
        }
        // leaving Search with the results shown (back), and before they showed
        let (mut app, _rx) = searched("nova", true, true);
        app.run(crate::app::Action::Back);
        assert!(app.searching().is_none(), "Search was left");
        assert_eq!(app.search.recent(), ["nova"], "Search left with results shown");
        let (mut app, _rx) = searched("nova", false, false);
        app.run(crate::app::Action::Stats);
        assert!(app.searching().is_none());
        assert!(app.search.recent().is_empty(), "Search left before an answer: {:?}", app.search.recent());
        // a song played while the words typed on since have no answer yet: the words it answers are kept
        let (mut app, _rx) = searched("red", true, true);
        for c in " hot".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.search.recent(), ["red"], "the words the results answer, not those typed on");
        // one entry per search, not one per typing pause; the same words aren't kept twice in a row
        let (mut app, _rx) = searched("red", true, true);
        for c in " hot".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        let tracks = app.search.results().unwrap().tracks.clone();
        receive_search(&mut app, singularity_proto::SearchResults { query: "red hot".into(), tracks, ..Default::default() });
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.search.recent(), ["red hot"], "a song played");
        app.run(crate::app::Action::Back);
        assert_eq!(app.search.recent(), ["red hot"], "the pause at “red” isn't kept, nor “red hot” twice");
    }

    // ── Devices (#13) ──

    #[test]
    fn a_long_device_list_scrolls_with_its_selection() {
        use singularity_proto::Device;
        let (mut app, _rx) = playing_app(1);
        app.hear(singularity_proto::Event::Devices { devices: (0..30).map(|i| Device { id: format!("d{i}"), name: format!("Speaker {i:02}"), kind: "speaker".into(), active: i == 0, volume: None, is_engine: i == 0 }).collect() });
        app.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        let s = render(&mut app, 100, 20);
        assert!(s.contains("Speaker 00") && !s.contains("Speaker 29") && s.contains("Start a Jam"), "{s}");
        for _ in 0..29 {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        let s = render(&mut app, 100, 20);
        assert!(s.contains("Speaker 29") && !s.contains("◉ Speaker 00") && s.contains("Start a Jam"), "the selection stays in view: {s}");
        assert!(app.all_hits().iter().any(|(_, h)| *h == Hit::DeviceRow(29)), "rows keep their own index");
    }

    #[test]
    fn device_picker_moves_playback_and_the_bar_says_where() {
        use singularity_proto::{Command, Device};
        let (mut app, mut rx) = playing_app(1);
        let dev = |id: &str, name: &str, active: bool, engine: bool| Device { id: id.into(), name: name.into(), kind: "speaker".into(), active, volume: Some(50), is_engine: engine };
        app.hear(singularity_proto::Event::Devices { devices: vec![dev("solo", "Singularity", true, true), dev("phone", "Pixel", false, false)] });
        let s = render(&mut app, 160, 48);
        assert!(s.contains("this computer"));
        app.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::GetDevices]);
        let s = render(&mut app, 160, 48);
        assert!(s.contains("Play on") && s.contains("Singularity (this one)") && s.contains("♪ playing"), "{s}");
        let row = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::DeviceRow(1)).then_some(*r)).unwrap();
        click(&mut app, row.x + 3, row.y);
        assert_eq!(sent(&mut rx), vec![Command::Transfer { device_id: "phone".into() }]);
        assert!(!app.is_open(crate::app::Modal::Devices));
        // now the phone plays: the bar says so
        app.hear(singularity_proto::Event::Devices { devices: vec![dev("solo", "Singularity", false, true), dev("phone", "Pixel", true, false)] });
        assert!(render(&mut app, 160, 48).contains("⧉ playing on Pixel"));
    }

    // ── popups own the mouse ──

    /// What a stray event could move behind a popup.
    fn behind(app: &App) -> String {
        // (the library's and the queue's popups have their Panes' selection: it isn't behind them)
        let side = (!app.is_open(crate::app::Modal::Library)).then_some(app.sidebar.sel);
        let queue = (!app.is_open(crate::app::Modal::Queue)).then_some(app.queue_view.sel);
        format!("{:?} {:?} {:?} {} {} {:?}", side, queue, app.focused(), app.playback.volume, app.home_view.offset, app.playback.position_ms)
    }

    /// Every mouse event the terminal can send, at points all over the screen: nothing behind the popup moves.
    fn sweep(app: &mut App, w: u16, h: u16, what: &str) {
        // Settings is a page, not a popup: its Panes beside it still take clicks, but the wheel stays on the page
        let wheel_only = what == "settings";
        let before = behind(app);
        for y in (0..h).step_by(2) {
            for x in (0..w).step_by(3) {
                for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
                    for kind in [MouseEventKind::ScrollDown, MouseEventKind::ScrollUp, MouseEventKind::ScrollLeft, MouseEventKind::ScrollRight, MouseEventKind::Drag(MouseButton::Left), MouseEventKind::Down(MouseButton::Right), MouseEventKind::Moved].into_iter().filter(|k| !wheel_only || matches!(k, MouseEventKind::ScrollDown | MouseEventKind::ScrollUp | MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight)) {
                        app.pointer(MouseEvent { kind, column: x, row: y, modifiers }, x as f64 + 0.5, false);
                        assert_eq!(behind(app), before, "{what}: {kind:?} at ({x},{y}) moved something behind the popup");
                    }
                }
            }
        }
    }

    #[test]
    fn the_wheel_and_the_mouse_never_reach_the_panes_behind_a_popup() {
        use singularity_proto::{Item, QueueEntry};
        let feed: singularity_proto::HomeFeed = serde_json::from_str(include_str!("../tests/fixtures/home.json")).unwrap();
        // each popup by name, and how to open it
        type Open = (&'static str, fn(&mut App));
        let opens: [Open; 6] = [
            ("devices", |a| a.run(Action::Devices)),
            ("palette", |a| a.run(Action::Palette)),
            ("help", |a| a.run(Action::Help)),
            ("health", |a| a.run(Action::Health)),
            ("menu", |a| a.open_queue_menu(0, Some((20, 10)))),
            ("settings", |a| a.run(Action::Settings)),
        ];
        for (name, open) in opens {
            for (w, h) in [(200u16, 60u16), (90, 30)] {
                let (mut app, _rx) = library_app();
                app.hear(singularity_proto::Event::Catalogue(CatalogueStatus::Ready { username: "u".into(), country: "SE".into(), premium: true }));
                app.hear(singularity_proto::Event::Home(feed.clone()));
                app.playback.queue = (0..8).map(|i| QueueEntry { item: Item { uri: format!("spotify:track:q{i}"), name: format!("Song {i}"), duration_ms: 150_000, ..Default::default() }, source: "queue".into(), uid: format!("u{i}") }).collect();
                app.hear(singularity_proto::Event::Devices { devices: vec![singularity_proto::Device { id: "a".into(), name: "Speaker".into(), kind: "speaker".into(), active: true, volume: Some(50), is_engine: true }] });
                render(&mut app, w, h);
                open(&mut app);
                render(&mut app, w, h);
                sweep(&mut app, w, h, name);
                // and after another frame of the popup, still
                render(&mut app, w, h);
                sweep(&mut app, w, h, name);
            }
        }
    }

    #[test]
    fn the_wheel_drives_the_popup_even_off_its_edge() {
        let (mut app, _rx) = library_app();
        app.hear(singularity_proto::Event::Devices { devices: (0..60).map(|i| singularity_proto::Device { id: format!("d{i}"), name: format!("Dev {i}"), kind: "speaker".into(), active: i == 0, volume: Some(50), is_engine: false }).collect() });
        render(&mut app, 160, 48);
        app.run(Action::Devices);
        render(&mut app, 160, 48);
        assert_eq!(app.devices_sel(), Some(0));
        // far outside the popup, on the Library, the wheel still moves the popup's highlight and nothing else
        mouse(&mut app, MouseEventKind::ScrollDown, 1.5, 10, false);
        mouse(&mut app, MouseEventKind::ScrollDown, 1.5, 10, false);
        assert_eq!((app.devices_sel(), app.sidebar.sel, app.sidebar.top), (Some(2), 0, 0));
        // a click outside only closes it
        click(&mut app, 1, 10);
        assert!(!app.is_open(crate::app::Modal::Devices));
        assert_eq!(app.sidebar.sel, 0, "the click that closed the popup didn't open a library row");
        // the Settings page keeps the wheel when the pointer drifts onto the Library
        app.run(Action::Settings);
        render(&mut app, 160, 48);
        mouse(&mut app, MouseEventKind::ScrollDown, 1.5, 10, false);
        assert_eq!(app.sidebar.sel, 0);
        assert_eq!(app.page.settings().unwrap().sel, 1, "the Settings page's highlight moved");
    }

    /// Open popup `m` with more in it than fits (a list longer than its box, text taller than a short screen).
    fn open_modal(app: &mut App, m: crate::app::Modal) {
        use crate::app::Modal;
        use singularity_proto::{Device, EngineKind, LibraryItem};
        match m {
            Modal::Palette => app.run(Action::Palette),
            Modal::Picker => app.open_picker(crate::looks::PickerKind::Theme),
            Modal::DeleteDesign => {
                app.open_popup(crate::app::Popup::DeleteDesign(crate::looks::DeleteAsk { file: "mine".into(), name: "Mine".into(), back: None }));
            }
            Modal::AudioPermission => app.open_popup(crate::app::Popup::AudioPermission { player: "Soloist".into() }),
            Modal::Naming => app.open_popup(crate::app::Popup::Naming(crate::app::Naming::playlist())),
            Modal::WidgetPicker => app.open_widget_picker(app.layout.pane_of(Widget::Stream).unwrap()),
            // a Design without their Panes (D87), with more than fits in them
            Modal::Library | Modal::Queue => {
                let w = if m == Modal::Library { Widget::Library } else { Widget::Queue };
                let own = (0..40).map(|i| LibraryItem { uri: format!("spotify:playlist:l{i}"), name: format!("List {i}"), subtitle: String::new(), kind: "playlist".into(), image_url: None, depth: 0, own: false, authors: vec![] });
                app.library.as_mut().unwrap().items.extend(own);
                app.playback.queue = (0..40).map(|i| singularity_proto::QueueEntry { item: singularity_proto::Item { uri: format!("spotify:track:q{i}"), name: format!("Song {i}"), duration_ms: 150_000, ..Default::default() }, source: "queue".into(), uid: format!("u{i}") }).collect();
                app.layout = app.layout.close(app.layout.pane_of(w).unwrap(), app.pane_area()).unwrap();
                app.run(if m == Modal::Library { Action::ShowLibrary } else { Action::ShowQueue });
            }
            Modal::Details => {
                let description = (0..40).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
                app.open_popup(crate::app::Popup::Details(crate::playlists::Details { uri: "spotify:playlist:p".into(), name: "Night Drive".into(), description, on_description: true, known: true, scroll: Default::default() }));
            }
            Modal::Adding => {
                let own = (0..30).map(|i| LibraryItem { uri: format!("spotify:playlist:o{i}"), name: format!("Mine {i}"), subtitle: String::new(), kind: "playlist".into(), image_url: None, depth: 0, own: true, authors: vec![] });
                app.library.as_mut().unwrap().items.extend(own);
                app.ask_add(vec!["spotify:track:x".into()], "Song");
            }
            Modal::Cover => app.open_popup(crate::app::Popup::Cover(crate::cover::CoverForm { playlist: "spotify:playlist:p".into(), name: "Night Drive".into(), path: String::new(), ready: None, error: None })),
            Modal::Wizard => {
                app.engine_kind = EngineKind::Soloist;
                app.setup.rekey = true;
                app.setup.forced = true;
            }
            Modal::Devices => {
                app.hear(singularity_proto::Event::Devices { devices: (0..40).map(|i| Device { id: format!("d{i}"), name: format!("Dev {i}"), kind: "speaker".into(), active: i == 0, volume: Some(50), is_engine: i == 0 }).collect() });
                app.run(Action::Devices);
            }
            Modal::Health => {
                app.hear(singularity_proto::Event::Health(singularity_proto::Health { missing_tools: vec!["tar".into()], audio_output: Some("speakers".into()), ..Default::default() }));
                app.stream = Some(singularity_proto::StreamInfo { codec: "vorbis".into(), bitrate: 320_000, average_bitrate: None, sample_rate: 44_100, sample_format: "f32".into() });
                app.run(Action::Health);
            }
            // (longer than any menu is, so it holds more than fits on a roomy screen too)
            Modal::Menu => {
                app.open_queue_menu(0, Some((20, 3)));
                let m = app.menu_mut().unwrap();
                let more: Vec<_> = (0..50).map(|i| (format!("Item {i}"), m.items[0].1)).collect();
                m.items.extend(more);
            }
            Modal::Help => app.run(Action::Help),
            // with more in the Tray than fits, so it scrolls
            Modal::Arrange => {
                let off: Vec<Widget> = Widget::ALL.iter().copied().filter(|w| !app.layout.has(*w)).collect();
                app.layout = crate::arrangement::Arrangement::new(app.layout.plan().clone(), off);
                app.enter_arrange();
            }
            Modal::Login => app.hear(singularity_proto::Event::Catalogue(CatalogueStatus::LoginPending { url: "https://example.com/pair".into(), code: "ABCD".into() })),
        }
    }

    /// Where popup `m` is scrolled to: its list's highlight (Q279: the wheel moves it, and the list follows) or its
    /// text's offset; None where there's nothing to scroll.
    fn modal_at(app: &App, m: crate::app::Modal) -> Option<usize> {
        use crate::app::Modal;
        match m {
            Modal::Palette | Modal::Picker | Modal::WidgetPicker | Modal::Library | Modal::Queue | Modal::Adding | Modal::Devices | Modal::Menu => modal_sel(app, m),
            Modal::Details => app.details().map(|d| d.scroll.offset()),
            Modal::Wizard => Some(app.wizard_scroll.offset()),
            Modal::Health => app.text_scroll(m).map(|s| s.offset()),
            Modal::Help => app.text_scroll(m).map(|s| s.offset()),
            Modal::Naming | Modal::Cover | Modal::Login | Modal::DeleteDesign | Modal::AudioPermission => None,
            Modal::Arrange => app.arrange.tray_first(),
        }
    }

    /// Popup `m`'s highlight, where it has a list.
    fn modal_sel(app: &App, m: crate::app::Modal) -> Option<usize> {
        use crate::app::Modal;
        match m {
            Modal::Palette => app.palette().map(|p| p.selected),
            Modal::Picker => app.picker().map(|p| p.sel),
            Modal::WidgetPicker => app.widget_picker().map(|p| p.sel),
            Modal::Library => Some(app.sidebar.sel),
            Modal::Queue => Some(app.queue_view.sel),
            Modal::Adding => app.adding().map(|a| a.sel),
            Modal::Devices => app.devices_sel(),
            Modal::Menu => app.menu().map(|m| m.selected),
            Modal::Details | Modal::Wizard | Modal::Health | Modal::Help | Modal::Naming | Modal::Cover | Modal::Login | Modal::DeleteDesign | Modal::AudioPermission | Modal::Arrange => None,
        }
    }

    /// The row popup `m`'s highlight is on, as drawn (on the devices picker's Jam row, after the devices, the last
    /// device, which shows with it); None where it has no list.
    fn modal_row(app: &App, m: crate::app::Modal) -> Option<Hit> {
        use crate::app::Modal;
        let sel = modal_sel(app, m)?;
        Some(match m {
            Modal::Palette => Hit::PaletteItem(sel),
            Modal::Picker => Hit::PickerItem(sel),
            Modal::WidgetPicker => Hit::PickWidget(sel),
            Modal::Library => Hit::Side(sel),
            Modal::Queue => Hit::QueueRow(sel),
            Modal::Adding => Hit::AddPick(sel),
            Modal::Devices => Hit::DeviceRow(app.devices_row()?),
            Modal::Menu => Hit::MenuItem(sel),
            Modal::Details | Modal::Wizard | Modal::Health | Modal::Help | Modal::Naming | Modal::Cover | Modal::Login | Modal::DeleteDesign | Modal::AudioPermission | Modal::Arrange => return None,
        })
    }

    /// Whether popup `m` is a list, which holds more than fits at the smallest full-size screen.
    fn is_list(m: crate::app::Modal) -> bool {
        use crate::app::Modal;
        matches!(m, Modal::Palette | Modal::Picker | Modal::WidgetPicker | Modal::Library | Modal::Queue | Modal::Adding | Modal::Devices | Modal::Menu)
    }

    /// Every popup there is (`Modal::ALL`), at a roomy and at the smallest full-size screen: the wheel, in
    /// Ghostty's bursts of three, inside it, on its border and far outside, moves a list's highlight one row a notch
    /// (Q279), the list following it so it stays on screen, and text one row a notch; it stops at the ends; nothing
    /// behind it moves.
    #[test]
    fn the_wheel_scrolls_every_popup_and_nothing_else() {
        use crate::app::Modal;
        use singularity_proto::{Item, QueueEntry};
        use std::time::{Duration, Instant};
        assert!(Modal::ALL.len() >= 14);
        for &m in Modal::ALL {
            for (w, h) in [(160u16, 48u16), (crate::mini::MIN_W + 30, crate::mini::MIN_H)] {
                let what = format!("{m:?} at {w}x{h}");
                let (mut app, _rx) = library_app();
                app.playback.queue = (0..8).map(|i| QueueEntry { item: Item { uri: format!("spotify:track:q{i}"), name: format!("Song {i}"), duration_ms: 150_000, ..Default::default() }, source: "queue".into(), uid: format!("u{i}") }).collect();
                render(&mut app, w, h);
                open_modal(&mut app, m);
                assert_eq!(app.modal(), Some(m), "{what}: the opener opens it, on top");
                app.toast = None;
                render(&mut app, w, h);
                let before = behind(&app);
                let start = modal_at(&app, m);
                // the popup's box (Arrange mode has none: the Panes are the thing)
                let r = app.overlays.first().copied().unwrap_or(Rect::new(w / 4, h / 4, w / 2, h / 2));
                let points = [(r.x + r.width / 2, r.y + r.height / 2), (r.x, r.y + r.height / 2), (r.right().saturating_sub(1), r.y), (0, 0), (w - 1, h - 1)];
                let (mut wheel, mut t) = (crate::term::WheelSteps::default(), Instant::now());
                // one notch: three reports a microsecond apart, as the terminal sends them
                let mut notch = |app: &mut App, kind: MouseEventKind, n: usize| {
                    let (x, y) = points[n % points.len()];
                    t += Duration::from_millis(40);
                    let mut steps = vec![];
                    for i in 0..3 {
                        steps.extend(wheel.push(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE }, t + Duration::from_micros(i)));
                    }
                    steps.extend(wheel.settle(t + Duration::from_millis(5)));
                    for m in steps {
                        app.pointer(m, x as f64 + 0.5, false);
                    }
                };
                // a list's highlight moves at most a row a notch and shows after every one; each notch that moves
                // what's shown changes the box (checked on the drawn buffer)
                let mut spin = |app: &mut App, kind: MouseEventKind, notches: std::ops::Range<usize>| {
                    for n in notches {
                        let (at, was) = (modal_at(app, m), drawn(app, w, h));
                        notch(app, kind, n);
                        assert_eq!(behind(app), before, "{what}: the wheel moved something behind the popup");
                        assert_eq!(app.modal(), Some(m), "{what}: the wheel closed the popup");
                        let now = drawn(app, w, h);
                        if let (Some(a), Some(b)) = (at, modal_at(app, m)) {
                            assert!(a.abs_diff(b) <= 1, "{what}: notch {n} moved it from {a} to {b}");
                        }
                        if let Some(row) = modal_row(app, m) {
                            assert!(app.all_hits().iter().any(|(_, h)| *h == row), "{what}: notch {n}: the highlight ({row:?}) isn't on screen");
                        }
                        if modal_at(app, m) != at && m != Modal::Arrange {
                            let r = app.overlays.first().copied().unwrap();
                            let changed = (r.top()..r.bottom()).any(|y| (r.left()..r.right()).any(|x| now[(x, y)] != was[(x, y)]));
                            assert!(changed, "{what}: notch {n} moved it but the box shows the same");
                        }
                    }
                };
                // up to one end, a notch back, on to the other end; an end it stops at is a real one (the next
                // frame doesn't pull it back)
                spin(&mut app, MouseEventKind::ScrollUp, 0..60);
                let top = modal_at(&app, m);
                render(&mut app, w, h);
                assert_eq!(modal_at(&app, m), top, "{what}: scrolled past its top");
                spin(&mut app, MouseEventKind::ScrollDown, 0..1);
                let one = modal_at(&app, m);
                spin(&mut app, MouseEventKind::ScrollDown, 1..60);
                let end = modal_at(&app, m);
                render(&mut app, w, h);
                assert_eq!(modal_at(&app, m), end, "{what}: scrolled past its end");
                let (Some(top), Some(one), Some(end)) = (top, one, end) else {
                    assert_eq!((start, top, one, end), (None, None, None, None), "{what}: nothing to scroll");
                    assert!(!is_list(m), "{what}: a list whose highlight doesn't move");
                    continue;
                };
                // lists move at any size; text scrolls where it's taller than the screen
                let text = matches!(m, Modal::Help | Modal::Health | Modal::Wizard);
                if !text || h == crate::mini::MIN_H {
                    assert_eq!(one.abs_diff(top), 1, "{what}: one notch, one row");
                    assert!(end.abs_diff(top) >= if text { 1 } else { 2 }, "{what}: it scrolls on to its other end ({top} → {end})");
                }
            }
        }
    }

    /// Q279: in every list popup, holding more than fits on the smallest full-size screen, the wheel moves the
    /// highlight a row a notch and the list follows it, all the way to the end; Enter then acts on the row the wheel
    /// went to (it shows: nothing acts on a row unseen).
    #[test]
    fn the_wheel_moves_a_popups_highlight_and_the_list_follows() {
        use crate::app::Modal;
        let (w, h) = (crate::mini::MIN_W + 30, crate::mini::MIN_H);
        for &m in Modal::ALL.iter().filter(|m| is_list(**m)) {
            let (mut app, _rx) = popup_app();
            render(&mut app, w, h);
            open_modal(&mut app, m);
            app.toast = None;
            render(&mut app, w, h);
            let shows = |app: &App| modal_row(app, m).is_some_and(|row| app.all_hits().iter().any(|(_, x)| *x == row));
            assert!(shows(&app), "{m:?}: the highlight shows when it opens");
            // from the top, down a notch at a time to the far end: a row a notch, always on screen
            for _ in 0..60 {
                app.mouse(MouseEvent { kind: MouseEventKind::ScrollUp, column: 0, row: 0, modifiers: KeyModifiers::NONE });
            }
            render(&mut app, w, h);
            let mut moves = 0;
            loop {
                let was = modal_sel(&app, m).unwrap();
                app.mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: 0, row: 0, modifiers: KeyModifiers::NONE });
                render(&mut app, w, h);
                let now = modal_sel(&app, m).unwrap();
                if now == was {
                    break;
                }
                assert_eq!(now, was + 1, "{m:?}: a notch, a row");
                assert!(shows(&app), "{m:?}: the highlight on {now} isn't on screen");
                moves += 1;
                assert!(moves < 200, "{m:?}: the wheel never stops");
            }
            assert!(moves >= 3, "{m:?}: the list holds more than fits ({moves} rows)");
            // Enter acts on the row the wheel went to (a notch back up, off the devices picker's Jam row)
            app.mouse(MouseEvent { kind: MouseEventKind::ScrollUp, column: 0, row: 0, modifiers: KeyModifiers::NONE });
            render(&mut app, w, h);
            assert!(shows(&app), "{m:?}");
            app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert_ne!(app.modal(), Some(m), "{m:?}: Enter on the row the wheel went to did nothing");
        }
    }

    /// The library app with a queue (the queue menu has a row to open on).
    fn popup_app() -> (App, tokio::sync::mpsc::Receiver<singularity_proto::Command>) {
        use singularity_proto::{Item, QueueEntry};
        let (mut app, rx) = library_app();
        app.playback.queue = (0..8).map(|i| QueueEntry { item: Item { uri: format!("spotify:track:q{i}"), name: format!("Song {i}"), duration_ms: 150_000, ..Default::default() }, source: "queue".into(), uid: format!("u{i}") }).collect();
        (app, rx)
    }

    /// The screen as drawn: every cell, symbol and colours.
    fn drawn(app: &mut App, w: u16, h: u16) -> Buffer {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| frame(f, app)).unwrap();
        t.backend().buffer().clone()
    }

    /// D83: a popup opened while the setup wizard shows is the one on top. It's drawn over the wizard (its box looks
    /// as it does without the wizard), it takes the click and it takes the keys (Esc closes it, the wizard stays).
    #[test]
    fn a_popup_opened_over_the_wizard_is_on_top_for_the_eye_the_mouse_and_the_keys() {
        use crate::app::Modal;
        let (w, h) = (160u16, 48u16);
        let popups: Vec<Modal> = Modal::ALL.iter().copied().filter(|m| !matches!(m, Modal::Wizard | Modal::Login | Modal::Arrange)).collect();
        assert!(popups.len() >= 11);
        let over_wizard = |m: Modal| {
            let (mut app, rx) = popup_app();
            render(&mut app, w, h);
            open_modal(&mut app, Modal::Wizard);
            open_modal(&mut app, m);
            app.toast = None;
            (app, rx)
        };
        for m in popups {
            // the popup alone: its box, as it looks
            let (mut alone, _rx) = popup_app();
            render(&mut alone, w, h);
            open_modal(&mut alone, m);
            alone.toast = None;
            let want = drawn(&mut alone, w, h);
            let r = alone.overlays.first().copied().expect("a popup has a box");
            // over the wizard: drawn on top
            let (mut app, _rx) = over_wizard(m);
            let got = drawn(&mut app, w, h);
            for y in r.top()..r.bottom() {
                for x in r.left()..r.right() {
                    assert_eq!(got[(x, y)], want[(x, y)], "{m:?}: drawn under the wizard at {x},{y}");
                }
            }
            assert_eq!(app.modal(), Some(m), "{m:?}: on top for the mouse and the wheel");
            // the keys: Esc closes the popup, not the wizard
            app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert_eq!(app.modal(), Some(Modal::Wizard), "{m:?}: Esc went to the wizard");
            // the click: outside its box, it closes the popups a click closes; the forms stay; the wizard stays either way
            let (mut app, _rx) = over_wizard(m);
            render(&mut app, w, h);
            click(&mut app, 0, 0);
            let closes = matches!(m, Modal::Palette | Modal::Picker | Modal::DeleteDesign | Modal::AudioPermission | Modal::WidgetPicker | Modal::Library | Modal::Queue | Modal::Adding | Modal::Devices | Modal::Menu | Modal::Help);
            assert_eq!(app.modal(), Some(if closes { Modal::Wizard } else { m }), "{m:?}: the click");
            // the click on its first row, inside its box: the row is chosen (the popup has done its job and gone)
            let (mut app, _rx) = over_wizard(m);
            render(&mut app, w, h);
            let row = app.all_hits().iter().find(|(_, hit)| matches!(hit, Hit::PaletteItem(0) | Hit::PickerItem(0) | Hit::PickWidget(0) | Hit::AddPick(0) | Hit::DeviceRow(0) | Hit::MenuItem(0)) || (m == Modal::Library && *hit == Hit::Side(0))).map(|(r, _)| *r);
            if let Some(r) = row {
                click(&mut app, r.x + 1, r.y);
                assert_ne!(app.modal(), Some(m), "{m:?}: the click on its row went to the wizard");
                assert!(app.layers().contains(&Modal::Wizard), "{m:?}: the wizard stays");
            } else {
                assert!(!matches!(m, Modal::Palette | Modal::Picker | Modal::WidgetPicker | Modal::Library | Modal::Adding | Modal::Devices | Modal::Menu), "{m:?}: a list popup has rows to click");
            }
        }
    }

    /// D83: popups don't nest; opening one replaces the one open.
    #[test]
    fn opening_a_popup_replaces_the_one_open() {
        use crate::app::Modal;
        let (mut app, _rx) = popup_app();
        render(&mut app, 160, 48);
        open_modal(&mut app, Modal::Menu);
        app.run(Action::Palette);
        assert_eq!(app.modal(), Some(Modal::Palette));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.modal(), None, "the menu went when the palette opened");
        render(&mut app, 160, 48);
        assert!(app.overlays.is_empty(), "nothing left on screen: {:?}", app.overlays);
    }

    #[test]
    fn tall_popups_show_their_last_lines_when_scrolled() {
        let (mut app, _rx) = library_app();
        let (w, h) = (crate::mini::MIN_W + 30, crate::mini::MIN_H);
        app.run(Action::Help);
        let s = render(&mut app, w, h);
        assert!(s.contains("command palette") && !s.contains("quit the Client"), "{s}");
        // ↓ scrolls the help rather than closing it; the wheel takes it to its end
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.text_scroll(crate::app::Modal::Help).map(|s| s.offset()), Some(1));
        for _ in 0..20 {
            app.mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: 0, row: 0, modifiers: KeyModifiers::NONE });
        }
        let s = render(&mut app, w, h);
        assert!(s.contains("quit the Client") && s.contains("keys.toml"), "{s}");
        app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert!(!app.is_open(crate::app::Modal::Help));
        // a long playlist description shows its end; the wheel backs up to its start
        let description = (0..40).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
        app.open_popup(crate::app::Popup::Details(crate::playlists::Details { uri: "spotify:playlist:p".into(), name: "Night Drive".into(), description, on_description: true, known: true, scroll: Default::default() }));
        let s = render(&mut app, w, h);
        assert!(s.contains("word39") && !s.contains("word0 "), "{s}");
        for _ in 0..10 {
            app.mouse(MouseEvent { kind: MouseEventKind::ScrollUp, column: 0, row: 0, modifiers: KeyModifiers::NONE });
        }
        let s = render(&mut app, w, h);
        assert!(s.contains("› word0 ") && !s.contains("word39"), "{s}");
        // typing comes back to the end
        app.key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
        assert!(render(&mut app, w, h).contains("word39!"));
    }

    /// The device list changing while the picker is open: Enter goes to the device that was highlighted, or to the Jam's
    /// row if that was; a device that went away leaves the highlight on a device.
    #[test]
    fn the_device_picker_keeps_its_highlight_when_the_list_changes() {
        use singularity_proto::{Command, Device};
        // (sorted as the Daemon sorts them: the active one first, then by name)
        let devs = |active: &str, names: &[&str]| {
            let mut devices: Vec<Device> = names.iter().map(|n| Device { id: n.to_lowercase(), name: n.to_string(), kind: "speaker".into(), active: *n == active, volume: Some(50), is_engine: *n == "Desk" }).collect();
            devices.sort_by(|x, y| y.active.cmp(&x.active).then_with(|| x.name.cmp(&y.name)));
            singularity_proto::Event::Devices { devices }
        };
        // open with `action`, ↓ `down` times, the list becomes `after`, Enter
        let enter = |before: singularity_proto::Event, action: Action, down: usize, after: singularity_proto::Event| {
            let (mut app, mut rx) = playing_app(1);
            app.hear(before);
            app.run(action);
            (0..down).for_each(|_| app.key(KeyEvent::from(KeyCode::Down)));
            app.hear(after);
            sent(&mut rx);
            app.key(KeyEvent::from(KeyCode::Enter));
            sent(&mut rx)
        };
        let to = |id: &str| vec![Command::Transfer { device_id: id.into() }];
        let three = || devs("Desk", &["Desk", "Kitchen", "Phone"]);
        assert_eq!(enter(three(), Action::Devices, 1, devs("Desk", &["Bedroom", "Desk", "Kitchen", "Phone"])), to("kitchen"));
        assert_eq!(enter(three(), Action::Devices, 1, devs("Phone", &["Desk", "Kitchen", "Phone"])), to("kitchen"));
        // gone: the last device, not the Jam's row below it
        assert_eq!(enter(three(), Action::Devices, 2, devs("Desk", &["Desk", "Kitchen"])), to("kitchen"));
        assert_eq!(enter(three(), Action::Devices, 1, devs("", &[])), [], "no device left: no Jam either");
        // the Jam's row, whether it was gone to, or the picker opened for it (before any device was known too)
        assert_eq!(enter(three(), Action::Devices, 3, devs("Desk", &["Bedroom", "Desk", "Kitchen", "Phone"])), [Command::StartJam]);
        assert_eq!(enter(three(), Action::Jam, 0, devs("Desk", &["Desk", "Kitchen"])), [Command::StartJam]);
        assert_eq!(enter(devs("", &[]), Action::Jam, 0, three()), [Command::StartJam]);
        assert_eq!(enter(devs("", &[]), Action::Devices, 0, devs("", &["Kitchen", "Phone"])), to("kitchen"));
    }

    /// A seek by key or wheel goes out once it settles: not to the next song, if that starts meanwhile. A volume
    /// change isn't about the song, and still goes.
    #[test]
    fn a_settling_seek_never_lands_in_the_next_song() {
        use singularity_proto::Command;
        let seek_then = |next: &str| {
            let (mut app, mut rx) = playing_app(240_000);
            app.playback.item.as_mut().unwrap().uri = "spotify:track:now".into();
            app.playback.volume = 50;
            let mut p = app.playback.clone();
            p.item.as_mut().unwrap().uri = next.into();
            app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
            render(&mut app, 160, 40);
            let vbar = app.all_hits().iter().find_map(|(_, h)| match h { Hit::Bar(Bar::Volume, r) => Some(*r), _ => None }).unwrap();
            mouse(&mut app, MouseEventKind::ScrollDown, vbar.x as f64 + 1.5, vbar.y, false);
            app.playback_event(p);
            std::thread::sleep(crate::app::NUDGE_SETTLE + std::time::Duration::from_millis(20));
            app.tick();
            sent(&mut rx).into_iter().filter(|c| matches!(c, Command::Seek { .. } | Command::SetVolume { .. })).collect::<Vec<_>>()
        };
        assert_eq!(seek_then("spotify:track:next"), [Command::SetVolume { percent: 49 }]);
        assert!(matches!(seek_then("spotify:track:now")[..], [Command::Seek { .. }, Command::SetVolume { percent: 49 }]));
    }

    /// The song ends while the seek bar is held: the bar lets go of it, so neither more dragging nor the release seeks
    /// in the next one, and the bar shows the new song's own position. The volume bar stays held.
    #[test]
    fn a_seek_bar_held_through_a_song_change_never_seeks_the_next_song() {
        use singularity_proto::Command;
        for next in ["spotify:track:next", "spotify:track:now"] {
            let (mut app, mut rx) = playing_app(240_000);
            app.playback.item.as_mut().unwrap().uri = "spotify:track:now".into();
            render(&mut app, 160, 40);
            let bar = seek_bar(&app);
            let x = bar.x as f64 + 30.5;
            mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, bar.y, false);
            mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 2.0, bar.y, false);
            let mut p = app.playback.clone();
            p.item.as_mut().unwrap().uri = next.into();
            (p.position_ms, p.timestamp_ms) = (0, singularity_proto::now_ms());
            app.playback_event(p);
            let changed = next != "spotify:track:now";
            assert_eq!(app.display_position(app.playback.timestamp_ms) == 0, changed, "{next}");
            mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 3.0, bar.y, false);
            mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 3.0, bar.y, false);
            let seeks = sent(&mut rx).into_iter().filter(|c| matches!(c, Command::Seek { .. })).count();
            assert_eq!(seeks, usize::from(!changed), "{next}");
        }
        // the volume is no song's: held on, and sent
        let (mut app, mut rx) = playing_app(240_000);
        render(&mut app, 160, 40);
        let vbar = app.all_hits().iter().find_map(|(_, h)| match h { Hit::Bar(Bar::Volume, r) => Some(*r), _ => None }).unwrap();
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), vbar.x as f64 + 3.5, vbar.y, false);
        let mut p = app.playback.clone();
        p.item.as_mut().unwrap().uri = "spotify:track:next".into();
        app.playback_event(p);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), vbar.x as f64 + 3.5, vbar.y, false);
        assert!(sent(&mut rx).iter().any(|c| matches!(c, Command::SetVolume { .. })));
    }

    /// Play in a Card's menu highlights that Card where it is: on an artist page, not the one in its place on Home.
    #[test]
    fn play_on_an_artists_card_leaves_homes_highlight() {
        use singularity_proto::Command;
        let (mut app, mut rx) = home_app();
        app.focus_on(Widget::Home);
        render(&mut app, 200, 64);
        app.key(KeyEvent::from(KeyCode::Down));
        app.key(KeyEvent::from(KeyCode::Right));
        let home = app.home_view.sel;
        assert!(home.is_some());
        app.open("spotify:artist:nova", "Nova Drift", "", "artist");
        app.artist_page(fake_artist());
        render(&mut app, 200, 64);
        let card = crate::home::CardRef { shelf: 0, card: 0 };
        assert_ne!(home, Some(card));
        app.open_menu(card, None);
        sent(&mut rx);
        app.key(KeyEvent::from(KeyCode::Enter));
        assert!(matches!(&sent(&mut rx)[..], [Command::Play { uri: Some(_) }]));
        assert_eq!(app.home_view.sel, home);
        assert_eq!(app.page.artist().unwrap().shelves.sel, Some(card));
    }

    /// A Shelf scrolled to its end stays full when more of its Cards fit, or when a new feed gives it fewer.
    #[test]
    fn a_shelf_scrolled_to_its_end_stays_full() {
        use singularity_proto::{Card, HomeFeed, Shelf};
        let feed = |n: usize| {
            let card = |n: usize| Card { uri: format!("spotify:playlist:{n}"), name: format!("Mix {n}"), subtitle: String::new(), image_url: None, kind: "playlist".into() };
            singularity_proto::Event::Home(HomeFeed { fetched_unix_ms: 0, shelves: vec![Shelf { id: "s".into(), title: "Made For You".into(), kind: "shelf".into(), cards: (0..n).map(card).collect() }] })
        };
        let cards = |app: &App| app.all_hits().iter().filter_map(|(_, h)| match h { Hit::Card(c) => Some(c.card), _ => None }).collect::<Vec<_>>();
        let scrolled = || {
            let (mut app, _rx) = playing_app(1);
            app.layout = crate::layout::Node::pane(Widget::Home).into();
            app.focus_on(Widget::Home);
            app.hear(feed(12));
            render(&mut app, 60, 48);
            (0..13).for_each(|_| app.key(KeyEvent::from(KeyCode::Right)));
            render(&mut app, 60, 48);
            assert_eq!(cards(&app).last(), Some(&11));
            app
        };
        let narrow = cards(&scrolled()).len();
        let mut app = scrolled();
        render(&mut app, 200, 48);
        let wide = cards(&app);
        let (mut fresh, _rx) = playing_app(1);
        fresh.layout = app.layout.clone();
        fresh.hear(feed(12));
        render(&mut fresh, 200, 48);
        assert_eq!((wide.len(), wide.last()), (cards(&fresh).len(), Some(&11)), "{wide:?}");
        assert!(wide.len() > narrow);
        let mut app = scrolled();
        app.hear(feed(narrow + 1));
        render(&mut app, 60, 48);
        assert_eq!(cards(&app), (1..=narrow).collect::<Vec<_>>());
    }

    /// An artist page in a Pane dragged short: its popular songs, and where they're clicked, end above the border.
    #[test]
    fn popular_songs_stay_inside_a_short_pane() {
        use crate::layout::{Axis, Node, Size};
        for h in 6..=12 {
            let (mut app, _rx) = playing_app(1);
            app.layout = Node::split(Axis::Vertical, Size::Cells(h), Node::pane(Widget::Home), Node::pane(Widget::Queue)).into();
            app.focus_on(Widget::Home);
            app.open("spotify:artist:nova", "Nova Drift", "", "artist");
            let row = |i: usize| singularity_proto::TrackRow { uri: format!("spotify:track:{i}"), name: format!("Tune {i}"), playable: true, ..Default::default() };
            app.artist_page(singularity_proto::ArtistPage { top_tracks: (0..10).map(row).collect(), ..fake_artist() });
            let s = render(&mut app, 100, 40);
            let pane = app.plan().panes.iter().find(|p| p.pane.widget == Some(Widget::Home)).unwrap().rect;
            assert_eq!(pane.height, h);
            let inside = |y: u16| y > pane.y && y < pane.bottom() - 1;
            let drawn: Vec<u16> = (0..).zip(s.lines()).filter(|(_, l)| l.contains("Tune ")).map(|(y, _)| y).collect();
            let clicked: Vec<u16> = app.all_hits().iter().filter(|(_, x)| matches!(x, Hit::TopTrack(_))).map(|(r, _)| r.y).collect();
            assert!(!drawn.is_empty() && drawn.iter().all(|y| inside(*y)), "{h}: {drawn:?} in {pane:?}");
            assert_eq!(clicked, drawn, "{h}");
            // the wheel moves the highlight through the rest, always on a row that shows
            for sel in 1..=4 {
                mouse(&mut app, MouseEventKind::ScrollDown, 20.5, drawn[0], false);
                let s = render(&mut app, 100, 40);
                assert_eq!(app.page.artist().unwrap().top_sel, sel, "{h}");
                assert!(s.contains(&format!("Tune {sel} ")), "{h}: {sel}\n{s}");
            }
        }
    }

    /// Ctrl+letters aren't text: not in the palette's search, a list's filter or a name. AltGr's characters (Ctrl+Alt
    /// in some terminals) are.
    #[test]
    fn ctrl_letters_arent_typed_into_text_fields() {
        let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        let alt_gr = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL | KeyModifiers::ALT);
        let (mut app, _rx) = library_app();
        app.key(ctrl('k'));
        app.key(ctrl('k'));
        app.key(alt_gr('@'));
        assert_eq!(app.palette().unwrap().query, "@");
        app.key(KeyEvent::from(KeyCode::Esc));
        app.ask_new_playlist();
        app.key(ctrl('k'));
        app.key(alt_gr('@'));
        assert_eq!(app.naming().unwrap().text, "@");
        app.key(KeyEvent::from(KeyCode::Esc));
        app.open("spotify:playlist:p", "P", "", "playlist");
        app.track_page(page(0, 10, 10));
        app.focus_on(Widget::Home);
        app.key(KeyEvent::from(KeyCode::Char('/')));
        assert!(app.list_view().unwrap().filtering);
        app.key(ctrl('f'));
        app.key(alt_gr('@'));
        assert_eq!(app.list_view().unwrap().filter, "@");
    }

    // ── Jam (D64) ──

    fn jam(owner: bool, guests: &[&str]) -> singularity_proto::Jam {
        use singularity_proto::JamMember;
        let mut members = vec![JamMember { id: "m0".into(), name: "me".into(), owner: true, listening: true }];
        members.extend(guests.iter().enumerate().map(|(i, g)| JamMember { id: format!("m{}", i + 1), name: g.to_string(), owner: false, listening: true }));
        singularity_proto::Jam { session_id: "s".into(), owner, host: Some("Singularity".into()), host_is_engine: true, invite: owner.then(|| "https://open.spotify.com/socialsession/FakeJamToken123".into()), queue_only: false, members }
    }

    #[test]
    fn a_jam_starts_from_the_picker_shows_its_invite_and_ends_on_a_second_enter() {
        use singularity_proto::{Command, Device};
        let (mut app, mut rx) = playing_app(1);
        let dev = |id: &str, name: &str, active: bool, engine: bool| Device { id: id.into(), name: name.into(), kind: "speaker".into(), active, volume: Some(50), is_engine: engine };
        app.hear(singularity_proto::Event::Devices { devices: vec![dev("solo", "Singularity", true, true), dev("phone", "Pixel", false, false)] });
        app.run(Action::Jam);
        sent(&mut rx);
        let s = render(&mut app, 160, 60);
        assert!(s.contains("✚ Start a Jam on Singularity"), "{s}");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::StartJam]);
        assert!(app.is_open(crate::app::Modal::Devices), "the picker stays open for the invite");
        // the Daemon answers: the invite, its QR and the guest show, and the bar says a Jam runs
        app.hear(singularity_proto::Event::Jam { jam: Some(jam(true, &["Guest Friend"])) });
        let s = render(&mut app, 160, 60);
        assert!(s.contains("◎ Jam on Singularity · 1 guest") && s.contains("socialsession/FakeJamToken123") && s.contains("♪ Guest Friend"), "{s}");
        // the QR's finder pattern (the visuals draw half blocks too)
        assert!(s.contains("█▀▀▀▀▀█"), "the QR is drawn when there's room: {s}");
        assert!(s.contains("◎ Jam · 1"), "{s}");
        // a short terminal: no room for the QR, the link stays
        let s = render(&mut app, 160, 24);
        assert!(s.contains("socialsession/FakeJamToken123") && !s.contains("█▀▀▀▀▀█"), "{s}");
        // ending asks again
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![]);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::EndJam]);
        // someone else's Jam can't be ended from here
        app.hear(singularity_proto::Event::Jam { jam: Some(jam(false, &[])) });
        app.key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![]);
    }

    // ── Like/follow (#22) ──

    fn flag(uri: &str, saved: bool) -> singularity_proto::SavedFlag {
        singularity_proto::SavedFlag { uri: uri.into(), saved }
    }

    fn liked_app() -> (App, tokio::sync::mpsc::Receiver<singularity_proto::Command>) {
        let (mut app, mut rx) = library_app();
        app.playback.item = Some(singularity_proto::Item { uri: "spotify:track:new".into(), name: "Fresh".into(), artists: vec!["Nova Drift".into()], duration_ms: 200_000, ..Default::default() });
        render(&mut app, 160, 48);
        let r = side_rect(&app, 1);
        click(&mut app, r.x + 3, r.y);
        app.track_page(page(0, 5, 5));
        app.tick();
        sent(&mut rx);
        (app, rx)
    }

    fn liked_uris(app: &App) -> Vec<String> {
        app.open.list("spotify:collection").unwrap().rows().iter().map(|r| r.uri.clone()).collect()
    }

    #[test]
    fn the_heart_likes_at_once_and_rolls_back_when_spotify_refuses() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(200_000);
        app.playback.item.as_mut().unwrap().uri = "spotify:track:fail".into();
        app.tick();
        assert!(sent_all(&mut rx).contains(&Command::CheckSaved { uris: vec!["spotify:track:fail".into()] }), "the ♥ asks about the new track");
        app.tick();
        assert!(sent_all(&mut rx).is_empty(), "once");
        app.saved_event(vec![flag("spotify:track:fail", false)]);
        let s = render(&mut app, 160, 48);
        assert!(s.contains("Song ♡"), "{s}");
        // click the heart
        let h = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Save(_)).then_some(*r)).unwrap();
        click(&mut app, h.x, h.y);
        assert_eq!(sent(&mut rx), vec![Command::SetSaved { uri: "spotify:track:fail".into(), saved: true }]);
        assert!(render(&mut app, 160, 48).contains("Song ♥"), "shown before Spotify answers");
        // Spotify refuses: the old value comes back
        app.saved_event(vec![flag("spotify:track:fail", false)]);
        assert!(render(&mut app, 160, 48).contains("Song ♡"));
        // the key does the same
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::SetSaved { uri: "spotify:track:fail".into(), saved: true }]);
        assert_eq!(app.is_saved("spotify:track:fail"), Some(true));
    }

    #[test]
    fn quick_double_toggles_settle_on_the_last_answer() {
        let (mut app, mut rx) = playing_app(200_000);
        app.playback.item.as_mut().unwrap().uri = "spotify:track:x".into();
        app.run(Action::Like);
        app.run(Action::Like);
        assert_eq!(sent(&mut rx).len(), 2);
        assert_eq!(app.is_saved("spotify:track:x"), Some(false));
        // the first answer is stale: the second toggle is still out
        app.saved_event(vec![flag("spotify:track:x", true)]);
        assert_eq!(app.is_saved("spotify:track:x"), Some(false));
        app.saved_event(vec![flag("spotify:track:x", false)]);
        assert_eq!(app.is_saved("spotify:track:x"), Some(false));
    }

    #[test]
    fn liked_songs_follow_likes_without_a_reload() {
        use singularity_proto::Command;
        let (mut app, mut rx) = liked_app();
        assert_eq!(app.is_saved("spotify:track:t3"), Some(true), "everything in Liked Songs is liked");
        // like what's playing: it lands on top
        app.run(Action::Like);
        assert_eq!(sent(&mut rx), vec![Command::SetSaved { uri: "spotify:track:new".into(), saved: true }]);
        assert_eq!(liked_uris(&app)[0], "spotify:track:new");
        let s = render(&mut app, 160, 48);
        assert!(s.contains("6 songs") && s.contains("Fresh"), "{s}");
        assert_eq!(app.library.as_ref().unwrap().items[0].subtitle, "6 songs", "the sidebar counts along");
        // unlike row 3 (t2) from its menu
        let row = app.all_hits().iter().find_map(|(r, h)| (*h == Hit::Track(3)).then_some(*r)).unwrap();
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: row.x + 5, row: row.y, modifiers: KeyModifiers::NONE });
        let m = app.menu().unwrap();
        let i = m.items.iter().position(|(l, _)| l == "Remove from Liked Songs").expect("menu offers removal");
        app.menu_mut().unwrap().selected = i;
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(sent(&mut rx), vec![Command::SetSaved { uri: "spotify:track:t2".into(), saved: false }]);
        assert!(!liked_uris(&app).contains(&"spotify:track:t2".to_string()));
        assert!(!render(&mut app, 160, 48).contains("Song 0003"));
        // Spotify refuses: the row comes back where it was
        app.saved_event(vec![flag("spotify:track:t2", true)]);
        assert_eq!(liked_uris(&app)[3], "spotify:track:t2");
        assert_eq!(app.open.list("spotify:collection").unwrap().total, 6);
        assert!(sent(&mut rx).is_empty(), "no reload");
    }

    #[test]
    fn menus_ask_and_reword_save_when_the_answer_arrives() {
        use singularity_proto::Command;
        let (mut app, mut rx) = playing_app(200_000);
        let item = singularity_proto::Item { uri: "spotify:track:q".into(), name: "Q".into(), ..Default::default() };
        app.playback.queue = vec![singularity_proto::QueueEntry { item, source: "queue".into(), uid: "u".into() }];
        app.open_queue_menu(0, Some((10, 10)));
        assert_eq!(sent_all(&mut rx), vec![Command::CheckSaved { uris: vec!["spotify:track:q".into()] }]);
        assert!(app.menu().unwrap().items.iter().any(|(l, _)| l == "Save to Liked Songs"));
        app.saved_event(vec![flag("spotify:track:q", true)]);
        assert!(app.menu().unwrap().items.iter().any(|(l, _)| l == "Remove from Liked Songs"));
    }

    #[test]
    fn artists_are_followed_and_playlists_need_a_second_click_to_go() {
        use singularity_proto::Command;
        let (mut app, mut rx) = library_app();
        app.open("spotify:artist:nova", "Nova Drift", "", "artist");
        assert!(sent_all(&mut rx).contains(&Command::CheckSaved { uris: vec!["spotify:artist:nova".into()] }));
        app.artist_page(fake_artist());
        let s = render(&mut app, 160, 48);
        assert!(s.contains("+ Follow"), "{s}");
        let b = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Save(l) if l.uri == "spotify:artist:nova").then_some(*r)).unwrap();
        click(&mut app, b.x + 1, b.y);
        assert_eq!(sent(&mut rx), vec![Command::SetSaved { uri: "spotify:artist:nova".into(), saved: true }]);
        assert!(render(&mut app, 160, 48).contains("✓ Following"));
        // a saved playlist: the first click only asks
        app.open("spotify:playlist:p", "Night Drive", "", "playlist");
        sent(&mut rx);
        app.saved_event(vec![flag("spotify:playlist:p", true)]);
        let s = render(&mut app, 160, 48);
        assert!(s.contains("♥ Saved"), "{s}");
        let b = app.all_hits().iter().find_map(|(r, h)| matches!(h, Hit::Save(l) if l.uri == "spotify:playlist:p").then_some(*r)).unwrap();
        click(&mut app, b.x + 1, b.y);
        assert!(sent(&mut rx).is_empty());
        click(&mut app, b.x + 1, b.y);
        assert_eq!(sent(&mut rx), vec![Command::SetSaved { uri: "spotify:playlist:p".into(), saved: false }]);
        assert!(render(&mut app, 160, 48).contains("♡ Save"));
    }

    /// An empty Pane (a split's, D87) is drawn as a frame without a title round one quiet line, "empty", and the focus
    /// on it is on no Widget.
    #[test]
    fn an_empty_pane_is_drawn_as_a_frame_saying_empty() {
        let mut app = App::new(None);
        use crate::layout::{Axis, Node, Size};
        app.layout = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(Widget::Home), Node::empty()).into();
        let gap = app.layout.panes()[1];
        assert_eq!(gap.widget, None);
        app.focus = Some(gap.id);
        assert_eq!(app.focused(), None);
        assert!(!app.is_focused(Widget::Home));
        let s = render(&mut app, 120, 40);
        let r = app.layout.compute(app.body).rect(gap.id).unwrap();
        let rows: Vec<String> = s.lines().skip(r.y as usize).take(r.height as usize).map(|l| l.chars().skip(r.x as usize).take(r.width as usize).collect()).collect();
        assert!(rows[0].starts_with('┌') || rows[0].starts_with('╭'), "a frame: {:?}", rows[0]);
        assert!(!rows[0].chars().any(char::is_alphanumeric) && rows[0].contains("┌──"), "no title: {:?}", rows[0]);
        let inside: Vec<String> = rows[1..rows.len() - 1].iter().map(|l| l.chars().skip(1).take(r.width as usize - 2).collect::<String>().trim().to_string()).collect();
        assert_eq!(inside.iter().filter(|l| !l.is_empty()).collect::<Vec<_>>(), ["empty"], "only \"empty\" inside:\n{}", rows.join("\n"));
        assert_eq!(inside.iter().position(|l| !l.is_empty()), Some((inside.len() - 1) / 2), "in the middle");
        assert!(app.all_hits().iter().any(|(_, h)| *h == Hit::Focus(gap.id)), "a click focuses it");
        // v on it: nothing to swap, and it isn't the hole's, so the Disk look stays
        let (look, layout) = (app.hole.look, app.layout.clone());
        app.run(Action::NextLook);
        assert_eq!((app.hole.look, &app.layout), (look, &layout));
    }
}
