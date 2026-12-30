//! The library's size rule (#56): one list up to medium sizes, columns of bigger covers in wide and big Panes, and the
//! keys, the wheel and clicks across those columns.

use super::*;
use crate::app::Link;
use crate::layout::{Axis, Node, Size, Widget};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use singularity_proto::{Library, LibraryItem};

#[test]
fn the_size_rule_keeps_small_and_medium_panes_one_list_and_gives_wide_big_ones_columns() {
    let one_line = Shape { cols: 1, cover: 1 };
    let two_lines = Shape { cols: 1, cover: 2 };
    let cols = |cols, cover| Shape { cols, cover };
    // (the contact sheet's Panes, inside their frames)
    for (what, w, h, want) in [
        ("tiny", 18, 4, one_line),
        ("narrow-tall", 22, 28, one_line),
        ("wide-short", 98, 6, one_line),
        ("medium", 58, 18, one_line),
        // the library popup (#38) stays under 24 rows
        ("the popup", 54, 21, one_line),
        ("wide but not tall", 160, 23, one_line),
        ("narrow but tall", 31, 60, one_line),
        ("the two-line list", 40, 30, two_lines),
        // two columns of 38 and the gap between them
        ("almost room for two columns", 77, 40, two_lines),
        ("two columns", 78, 24, cols(2, 3)),
        ("big", 118, 38, cols(3, 4)),
        ("full screen", 178, 47, cols(3, 5)),
        // the cover grows with the room: the height caps it (seven entries a column) and so does the width (the name
        // beside it), never past six rows
        ("wide and short", 178, 24, cols(3, 3)),
        ("two narrow columns, tall", 78, 60, cols(2, 5)),
        ("three wide columns, tall", 240, 60, cols(3, 6)),
        ("never more than three columns", 260, 66, cols(3, 6)),
    ] {
        assert_eq!(Shape::of(w, h), want, "{what} ({w}×{h})");
    }
    // a blank row between entries in columns (covers never touch); one list keeps its look
    assert_eq!((one_line.pitch(), two_lines.pitch(), cols(3, 4).pitch()), (1, 2, 5));
}

#[test]
fn columns_share_the_entries_evenly_when_they_all_fit_and_fill_up_when_they_dont() {
    let s = Shape::of(118, 38);
    // seven entries of four rows and a gap fit a column (the last needs no gap)
    assert_eq!((s.rows(38, 21), s.rows(38, 22), s.rows(38, 10), s.rows(38, 500), s.rows(38, 1)), (7, 7, 4, 7, 1));
    // one list: as many as fit
    assert_eq!((Shape::of(58, 18).rows(18, 3), Shape::of(40, 30).rows(30, 3)), (18, 15));
    // columns side by side with a gap, inside the Pane
    let r = Rect::new(10, 5, 118, 38);
    let cols: Vec<Rect> = (0..3).map(|c| s.column(r, c)).collect();
    assert!(cols.windows(2).all(|p| p[1].x > p[0].right()), "{cols:?}");
    assert!(cols.iter().all(|c| c.y == r.y && c.height == r.height && c.right() <= r.right() && c.width >= COL_W), "{cols:?}");
}

#[test]
fn the_window_follows_the_highlight_an_entry_at_a_time_in_one_list_and_a_column_at_a_time_in_columns() {
    // one list (as before): the window moves only when the highlight leaves it
    assert_eq!((first(0, 0, 10, 1, 60), first(9, 0, 10, 1, 60), first(10, 0, 10, 1, 60), first(5, 3, 10, 1, 60), first(2, 3, 10, 1, 60)), (0, 0, 1, 3, 2));
    // never past the end
    assert_eq!((first(59, 0, 10, 1, 60), first(3, 55, 10, 1, 60), first(0, 0, 10, 1, 4)), (50, 3, 0));
    // columns of 12, three of them: the highlight in the fourth column moves the window one column on
    assert_eq!((first(35, 0, 12, 3, 100), first(36, 0, 12, 3, 100), first(40, 12, 12, 3, 100), first(11, 12, 12, 3, 100)), (0, 12, 12, 0));
    // the window stops where the last column (96 to 99) shows
    assert_eq!((first(99, 0, 12, 3, 100), first(99, 0, 12, 3, 30)), (72, 0));
}

fn lib(kind: &str, subtitle: &str, authors: &[&str]) -> LibraryItem {
    LibraryItem {
        uri: "spotify:album:a".into(),
        name: "A".into(),
        subtitle: subtitle.into(),
        kind: kind.into(),
        image_url: None,
        depth: 0,
        own: false,
        authors: authors.iter().map(|a| a.to_string()).collect(),
    }
}

#[test]
fn the_author_tag_names_the_first_author_whole_and_never_all_of_them() {
    for (kind, sub, authors, want) in [
        // the Daemon's names, whole: a comma inside one isn't a list
        ("album", "Tyler, The Creator", &["Tyler, The Creator"][..], "Tyler, The Creator"),
        ("album", "Tyler, The Creator, Kali Uchis", &["Tyler, The Creator", "Kali Uchis"], "Tyler, The Creator & more"),
        ("album", "Nova Drift", &["Nova Drift"], "Nova Drift"),
        ("playlist", "Playlist · Nova Drift", &["Nova Drift"], "Nova Drift"),
        ("show", "Podcast · Pub", &["Pub"], "Pub"),
        ("show", "Audiobook · Ada Quill", &["Ada Quill"], "Ada Quill"),
        // a book keeps Spotify's access line first (D58)
        ("show", "Listen free until Oct 31 · Ada Quill, Rowan Tide", &["Ada Quill", "Rowan Tide"], "Listen free until Oct 31 · Ada Quill & more"),
        // without names (a Home Card's subtitle, an older Daemon): only what Spotify already ends with "and more", or a
        // list of three or more, is shortened; anything else stays whole
        ("playlist", "Mira Vale, Lumen Fields and more", &[], "Mira Vale & more"),
        ("playlist", "Nova Drift, Mira Vale & more", &[], "Nova Drift & more"),
        ("album", "Nova Drift, Mira Vale, Lumen Fields", &[], "Nova Drift & more"),
        ("album", "Earth, Wind & Fire", &[], "Earth, Wind & Fire"),
        ("album", "Tyler, The Creator", &[], "Tyler, The Creator"),
        ("playlist", "Playlist", &[], "Playlist"),
        ("playlist", "Your personal DJ", &[], "Your personal DJ"),
        ("liked", "250 songs", &[], "250 songs"),
        ("artist", "Artist", &[], "Artist"),
        ("folder", "", &[], ""),
    ] {
        assert_eq!(tag(&lib(kind, sub, authors)), want, "{kind} {sub:?} {authors:?}");
    }
}

fn app(items: usize) -> App {
    let (tx, rx) = tokio::sync::mpsc::channel(4096);
    std::mem::forget(rx);
    let mut app = App::new(Some(tx));
    app.link = Link::Connected { version: "test".into() };
    let item = |n: usize| LibraryItem {
        uri: format!("spotify:playlist:p{n}"),
        name: format!("Mix {n}"),
        subtitle: "Mira Vale, Lumen Fields and more".into(),
        kind: "playlist".into(),
        image_url: None,
        depth: 0,
        own: false,
        authors: vec![],
    };
    app.hear(singularity_proto::Event::Library(Library { items: (0..items).map(item).collect() }));
    // the library takes most of a big screen, beside Home
    app.layout = Node::split(Axis::Horizontal, Size::Ratio(0.8), Node::pane(Widget::Library), Node::pane(Widget::Home)).into();
    app.focus_on(Widget::Library);
    app
}

fn render(app: &mut App) -> String {
    let (w, h) = (160, 48);
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::frame(f, app)).unwrap();
    let buf = t.backend().buffer().clone();
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

fn entry(app: &App, row: usize) -> Option<Rect> {
    app.hits.iter().find_map(|(r, h)| (*h == Hit::Side(row)).then_some(*r))
}

fn key(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn a_big_library_pane_shows_columns_that_keys_the_wheel_and_clicks_cross() {
    let mut app = app(100);
    let s = render(&mut app);
    let side = app.sidebar;
    assert_eq!(side.cols, 3, "a big library Pane has three columns\n{s}");
    let rows = side.rows;
    assert!(rows >= 6 && side.visible == 3 * rows, "{rows} rows a column, {} shown", side.visible);
    // Home is on the line of places; the columns start level with each other, side by side
    let (top, second) = (entry(&app, 1).unwrap(), entry(&app, 1 + rows).unwrap());
    assert_eq!((second.y, entry(&app, 0).unwrap().y), (top.y, top.y - 2));
    assert!(second.x >= top.right(), "{top:?} {second:?}");
    assert_eq!(entry(&app, 1 + 2 * rows).unwrap().y, top.y);
    // an entry as tall as its bigger cover, and a blank row before the next (covers never touch)
    let cover = top.height;
    assert!(cover >= 4, "{cover}");
    assert_eq!(entry(&app, 2).unwrap().y, top.y + cover + 1);
    // a glyph standing in for a cover is level with the name, not the tag under it
    let line = |y: u16| s.lines().nth(y as usize).unwrap().to_string();
    let mix = top.y;
    assert!(line(mix).contains('≡') && line(mix).contains("Mix 0"), "{}", line(mix));
    assert!((mix + 1..mix + cover).all(|y| !line(y).contains('≡')), "the glyph is on the name row only");
    // the short author tag, not the whole list of them
    assert!(s.contains("Mira Vale & more") && !s.contains("Lumen Fields"), "{s}");

    // ↓ goes from Home down a column, then on to the top of the next one
    for _ in 0..1 + rows {
        key(&mut app, KeyCode::Down);
    }
    render(&mut app);
    assert_eq!(app.sidebar.sel, 1 + rows);
    assert_eq!((app.sidebar.top, entry(&app, 1 + rows).unwrap().x), (0, second.x));
    // past the last column on screen, the window moves a column on, and the highlight shows
    for _ in 0..2 * rows {
        key(&mut app, KeyCode::Down);
    }
    render(&mut app);
    assert_eq!((app.sidebar.sel, app.sidebar.top), (1 + 3 * rows, rows));
    assert!(entry(&app, 1 + 3 * rows).is_some() && entry(&app, 1).is_none());
    // ↑ back into the first column brings it back
    for _ in 0..2 * rows + 1 {
        key(&mut app, KeyCode::Up);
    }
    render(&mut app);
    assert_eq!((app.sidebar.sel, app.sidebar.top), (rows, 0));

    // the wheel moves the highlight an entry a notch, as ↓ does (Q279): to the top of the next column, then past the
    // last column on screen, the window a column on
    let at = entry(&app, 2).unwrap();
    let wheel = |app: &mut App, kind: MouseEventKind, notches: usize| {
        for _ in 0..notches {
            app.pointer(MouseEvent { kind, column: at.x + 1, row: at.y, modifiers: KeyModifiers::NONE }, at.x as f64 + 1.5, false);
        }
    };
    wheel(&mut app, MouseEventKind::ScrollDown, 1);
    render(&mut app);
    assert_eq!((app.sidebar.sel, app.sidebar.top), (1 + rows, 0));
    wheel(&mut app, MouseEventKind::ScrollDown, 2 * rows);
    render(&mut app);
    assert_eq!((app.sidebar.sel, app.sidebar.top), (1 + 3 * rows, rows));
    assert!(entry(&app, 1 + 3 * rows).is_some() && entry(&app, 1).is_none());
    // on to the end, which shows with the highlight on it
    wheel(&mut app, MouseEventKind::ScrollDown, 200);
    render(&mut app);
    assert_eq!(app.sidebar.sel, crate::sidebar::len(&app) - 1);
    assert!(entry(&app, app.sidebar.sel).is_some(), "the highlight shows");
    // and back to the top
    wheel(&mut app, MouseEventKind::ScrollUp, 200);
    render(&mut app);
    assert_eq!((app.sidebar.sel, app.sidebar.top), (0, 0));

    // a click on an entry in the third column opens that one
    let row = app.sidebar.top + 2 * rows + 2;
    let r = entry(&app, row).unwrap();
    app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: r.x + 8, row: r.y + 1, modifiers: KeyModifiers::NONE });
    app.mouse(MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column: r.x + 8, row: r.y + 1, modifiers: KeyModifiers::NONE });
    assert_eq!(app.sidebar.sel, row);
    assert_eq!(app.list_view().map(|v| v.uri.clone()), Some(format!("spotify:playlist:p{}", row - FIXED)));
}

#[test]
fn a_short_library_spreads_over_the_columns() {
    let mut app = app(20);
    render(&mut app);
    // 20 entries in three columns of seven
    assert_eq!((app.sidebar.cols, app.sidebar.rows), (3, 7));
    let (a, b, c) = (entry(&app, 1).unwrap(), entry(&app, 8).unwrap(), entry(&app, 15).unwrap());
    assert!(a.y == b.y && b.y == c.y && a.x < b.x && b.x < c.x);
    assert!(entry(&app, 20).is_some());
}

#[test]
fn a_shrunk_pane_keeps_the_highlight_in_view() {
    let mut app = app(100);
    render(&mut app);
    for _ in 0..70 {
        key(&mut app, KeyCode::Down);
    }
    render(&mut app);
    assert!(entry(&app, 70).is_some());
    // the same library in a narrow Pane: one list, and the window still holds the highlight
    app.layout = Node::split(Axis::Horizontal, Size::Ratio(0.2), Node::pane(Widget::Library), Node::pane(Widget::Home)).into();
    render(&mut app);
    assert_eq!(app.sidebar.cols, 1);
    assert!(entry(&app, 70).is_some(), "top {} visible {}", app.sidebar.top, app.sidebar.visible);
}

/// The columns' line of places (D99): Home and Liked Songs over the hairline, one row each side of nothing else, and
/// not in the grid; a click opens each, the keys go through both and on into the grid.
#[test]
fn home_and_liked_songs_are_one_line_over_the_columns() {
    let mut app = app(12);
    let mut items = app.library.take().unwrap().items;
    items.insert(0, LibraryItem { uri: "spotify:collection".into(), name: "Liked Songs".into(), ..lib("liked", "250 songs", &[]) });
    items.insert(1, LibraryItem { uri: "spotify:folder:f".into(), name: "Folder".into(), ..lib("folder", "", &[]) });
    app.hear(singularity_proto::Event::Library(Library { items }));
    let s = render(&mut app);
    let (home, liked, folder) = (entry(&app, 0).unwrap(), entry(&app, 1).unwrap(), entry(&app, 2).unwrap());
    let line = |y: u16| s.lines().nth(y as usize).unwrap();
    assert!(line(home.y).contains("⌂ Home    ♥ Liked Songs 250 songs"), "{s}");
    assert!(line(home.y).contains("12 saved"), "folders and Liked Songs aren't counted: {s}");
    assert!(line(home.y + 1).contains("────") && home.y == liked.y && home.right() <= liked.x && folder.y == home.y + 2, "{s}");
    assert_eq!((s.matches("⌂").count(), s.matches("Liked Songs").count()), (1, 1), "{s}");
    // ↓ from Home to Liked Songs, then the grid, whose window doesn't move
    for want in 1..4 {
        key(&mut app, KeyCode::Down);
        render(&mut app);
        assert_eq!((app.sidebar.sel, app.sidebar.top), (want, 0));
    }
    let click = |app: &mut App, r: Rect| {
        for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
            app.mouse(MouseEvent { kind, column: r.x + 2, row: r.y, modifiers: KeyModifiers::NONE });
        }
    };
    click(&mut app, liked);
    assert_eq!(app.list_view().map(|v| v.uri.as_str()), Some(crate::tracks::LIKED));
    click(&mut app, home);
    assert!(matches!(app.page, crate::app::Page::Home));
}

/// At every size with columns the line of places keeps inside the Pane and the last entry shows whole.
#[test]
fn the_places_and_the_columns_fit_every_size() {
    let mut app = app(100);
    let th = app.theme.clone();
    for (w, h) in [(78, 24), (78, 25), (90, 31), (118, 38), (178, 47), (240, 60)] {
        let r = Rect::new(0, 0, w, h);
        app.hits.clear();
        draw(&mut Buffer::empty(r), r, &mut app, &th);
        assert!(app.sidebar.cols > 1 && app.sidebar.rows >= 5, "{w}×{h}: {:?}", app.sidebar.rows);
        assert!(app.hits.iter().all(|(e, _)| e.right() <= r.right() && e.bottom() <= r.bottom()), "{w}×{h}");
    }
}
