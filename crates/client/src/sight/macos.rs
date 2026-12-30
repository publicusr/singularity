//! The terminal's window on macOS: the window server's list of the windows on screen. Its owners and places can be read
//! without a permission (the titles would need Screen Recording, so they aren't asked for).

use super::{Shown, out_of_sight};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType, CGRect};
use objc2_core_graphics::{CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID};

pub struct Window {
    ancestors: Vec<u32>,
    /// a window of the terminal was on screen while it was focused; without one (tmux, ssh) nothing can be told
    known: bool,
}

impl Window {
    pub fn new(ancestors: Vec<u32>) -> Window {
        Window { ancestors, known: false }
    }

    pub async fn focused(&mut self) {
        self.known = on_screen().is_some_and(|w| !out_of_sight(&w, &self.ancestors));
    }

    pub async fn hidden(&mut self) -> bool {
        self.known && on_screen().is_some_and(|w| out_of_sight(&w, &self.ancestors))
    }
}

/// The windows on the current Space, front to back.
fn on_screen() -> Option<Vec<Shown>> {
    let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements, 0)?;
    // SAFETY: the list is documented to hold one dictionary per window, with strings for keys
    let list = unsafe { CFRetained::cast_unchecked::<objc2_core_foundation::CFArray<CFDictionary<CFString, CFType>>>(list) };
    Some(list.iter().filter_map(|w| shown(&w)).collect())
}

fn shown(w: &CFDictionary<CFString, CFType>) -> Option<Shown> {
    let number = |key: &CFString| w.get(key)?.downcast_ref::<CFNumber>()?.as_f64();
    let bounds = w.get(unsafe { kCGWindowBounds })?;
    let mut r = CGRect::default();
    // SAFETY: `r` lives through the call; a dictionary that isn't a rectangle makes it return false
    if !unsafe { CGRectMakeWithDictionaryRepresentation(bounds.downcast_ref::<CFDictionary>(), &mut r) } {
        return None;
    }
    // SAFETY: the keys are constants of the framework
    let (pid, layer, alpha) = unsafe { (number(kCGWindowOwnerPID)?, number(kCGWindowLayer)?, number(kCGWindowAlpha).unwrap_or(1.0)) };
    Some(Shown { pid: pid as u32, layer: layer as i64, alpha, bounds: [r.origin.x, r.origin.y, r.size.width, r.size.height] })
}
