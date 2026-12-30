//! Whether the terminal's window can be seen (#235, D97): minimised, on another desktop or (macOS) behind another app's
//! window, the Client draws only `pace::AWAY_FPS` frames a second, also while music plays.
//!
//! Terminals say nothing of this to the programs in them, only when they gain and lose the focus, so the window system
//! is asked instead, once a second and only while the terminal isn't focused. The OS-specific half is one adapter per OS
//! (`sight/linux.rs`: KWin over D-Bus; `sight/macos.rs`: the window server's list). Whatever can't be told counts as in
//! sight: a Visual must never look choppy to someone watching it (D62). That includes another tab in front: to us it
//! looks the same as another split beside ours.

use singularity_config::host::Host;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::watch;

#[cfg_attr(target_os = "macos", path = "sight/macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "sight/linux.rs")]
mod os;

/// How often the window system is asked while the terminal isn't focused.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The terminal window's title while the Client runs, by which its window is told from the terminal's others.
pub const TITLE: &str = "Singularity";
/// Keep the terminal's title aside and set ours.
pub const TITLE_ON: &str = "\x1b[22;0t\x1b]2;Singularity\x1b\\";
/// Put the old title back.
pub const TITLE_OFF: &str = "\x1b[23;0t";

/// Whether the terminal's window is out of sight, kept up to date by a task of its own.
pub struct Sight {
    hidden: Arc<AtomicBool>,
    focused: watch::Sender<bool>,
}

impl Sight {
    /// Start looking. `back` is called when the window comes back into sight, so the next frame needn't wait.
    pub fn watch(back: impl Fn() + Send + 'static) -> Sight {
        let hidden = Arc::new(AtomicBool::new(false));
        let (focused, mut focus) = watch::channel(true);
        let out = hidden.clone();
        tokio::spawn(async move {
            let mut window = os::Window::new(ancestors(&Host::this(), std::process::id()));
            loop {
                if *focus.borrow_and_update() {
                    // in front of the user: find out which window that is, then wait for the focus to go
                    window.focused().await;
                    if focus.changed().await.is_err() {
                        return;
                    }
                    continue;
                }
                let now = window.hidden().await;
                // (the focus may have come back while the window system was asked: that answer is stale)
                let now = now && !*focus.borrow();
                if out.swap(now, Ordering::Relaxed) && !now {
                    back();
                }
                tokio::select! {
                    r = focus.changed() => if r.is_err() { return },
                    _ = tokio::time::sleep(LOOK_EVERY) => {}
                }
            }
        });
        Sight { hidden, focused }
    }

    /// The terminal gained or lost the focus. A focused window is in sight, at once.
    pub fn focus(&self, focused: bool) {
        self.focused.send_if_modified(|f| std::mem::replace(f, focused) != focused);
        if focused {
            self.hidden.store(false, Ordering::Relaxed);
        }
    }

    pub fn hidden(&self) -> bool {
        self.hidden.load(Ordering::Relaxed) && !*self.focused.borrow()
    }
}

/// The processes this one was started from, nearest first: the shell, and the terminal further up. (Under tmux they end
/// at its server, so no window is found and the Client counts as in sight.)
fn ancestors(host: &Host, pid: u32) -> Vec<u32> {
    let mut up = vec![];
    let mut at = pid;
    while let Some(p) = host.parent_of(at).filter(|p| *p > 1 && !up.contains(p) && up.len() < 32) {
        up.push(p);
        at = p;
    }
    up
}

/// A window as the macOS adapter sees it, front to back. Here so it is tested on both OSes.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shown {
    pid: u32,
    /// 0 for an ordinary window; menus, the Dock and overlays have others
    layer: i64,
    alpha: f64,
    /// x, y, width, height
    bounds: [f64; 4],
}

/// Is every window of the terminal out of sight? `on_screen`: the windows on the current Space, front to back,
/// minimised and hidden ones left out. Which of the terminal's windows is ours can't be told, so one in sight is enough.
/// A window counts as covered only by a single opaque window of another app that hides all of it (terminals are often
/// see-through, so the terminal's own don't count).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn out_of_sight(on_screen: &[Shown], ancestors: &[u32]) -> bool {
    let ours = |w: &Shown| w.layer == 0 && ancestors.contains(&w.pid);
    let covers = |a: &Shown, b: &Shown| {
        let ([ax, ay, aw, ah], [bx, by, bw, bh]) = (a.bounds, b.bounds);
        ax <= bx && ay <= by && ax + aw >= bx + bw && ay + ah >= by + bh
    };
    !on_screen.iter().enumerate().filter(|(_, w)| ours(w)).any(|(i, w)| {
        !on_screen[..i].iter().any(|front| front.layer == 0 && front.alpha >= 1.0 && !ancestors.contains(&front.pid) && covers(front, w))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TERMINAL: u32 = 7;
    const BROWSER: u32 = 9;

    fn window(pid: u32, bounds: [f64; 4]) -> Shown {
        Shown { pid, layer: 0, alpha: 1.0, bounds }
    }

    #[test]
    fn a_window_is_out_of_sight_when_it_is_gone_or_fully_covered() {
        let ours = window(TERMINAL, [100.0, 100.0, 800.0, 600.0]);
        let full = window(BROWSER, [0.0, 0.0, 1440.0, 900.0]);
        let up = [5, TERMINAL];
        assert!(!out_of_sight(&[ours], &up));
        assert!(out_of_sight(&[full], &up), "minimised, hidden or on another Space: not in the list");
        assert!(out_of_sight(&[full, ours], &up), "behind a full-size window");
        assert!(!out_of_sight(&[ours, full], &up), "in front of it");
        let part = window(BROWSER, [200.0, 0.0, 1240.0, 900.0]);
        assert!(!out_of_sight(&[part, ours], &up), "a strip still shows");
        assert!(!out_of_sight(&[Shown { alpha: 0.9, ..full }, ours], &up), "seen through");
        assert!(!out_of_sight(&[Shown { layer: 25, ..full }, ours], &up), "an overlay, not a window");
        assert!(!out_of_sight(&[window(TERMINAL, full.bounds), ours], &up), "the terminal's own may be see-through");
        let other = window(TERMINAL, [1000.0, 0.0, 400.0, 300.0]);
        assert!(!out_of_sight(&[other, full, ours], &up), "another window of the terminal shows: it may be ours");
    }

    #[test]
    fn the_ancestors_end_below_init() {
        let up = ancestors(&Host::this(), std::process::id());
        assert!(!up.contains(&std::process::id()) && !up.contains(&1) && !up.contains(&0), "{up:?}");
    }

    #[tokio::test]
    async fn a_focused_terminal_is_always_in_sight() {
        let s = Sight { hidden: Arc::new(AtomicBool::new(true)), focused: watch::channel(false).0 };
        assert!(s.hidden());
        s.focus(true);
        assert!(!s.hidden(), "at once, without asking");
        s.focus(false);
        assert!(!s.hidden(), "until the window system says otherwise");
    }
}
