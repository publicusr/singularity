//! The terminal's window on Linux: KWin (KDE Plasma) says over D-Bus whether a window is minimised and on which desktop
//! it is. Other desktops offer nothing a program may ask, so there the Client always counts as in sight. KWin doesn't
//! say what covers a window, so one behind another counts as in sight too.

use std::collections::HashMap;
use std::time::Duration;
use zbus::Connection;
use zbus::OwnedVariant;

const KWIN: &str = "org.kde.KWin";
/// An answer that takes longer than this counts as none.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long the terminal gets to show our title before its window is looked for.
const TITLE_SHOWS: Duration = Duration::from_secs(1);

/// What KWin says of a window: its properties by name.
type Info = HashMap<String, OwnedVariant>;
/// One of the windows KWin finds: its id (`<n>_{uuid}`), caption, icon, kind, relevance, the rest.
type Found = (String, String, String, i32, f64, Info);

pub struct Window {
    ancestors: Vec<u32>,
    kwin: Option<Connection>,
    /// KWin's id of the terminal's window, once found
    id: Option<String>,
}

impl Window {
    pub fn new(ancestors: Vec<u32>) -> Window {
        Window { ancestors, kwin: None, id: None }
    }

    /// The terminal is focused: find its window by our title and the process that owns it (a title can be anyone's).
    /// Looked for each time, as a tab can be moved to another window; one not found now (another split's title shows)
    /// is the one found before.
    pub async fn focused(&mut self) {
        // (only in a KDE session is there a KWin to ask; elsewhere D-Bus isn't touched)
        if !std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d == "KDE")) {
            return;
        }
        if self.kwin.is_none() {
            self.kwin = Connection::session().await.ok();
        }
        tokio::time::sleep(TITLE_SHOWS).await;
        let Some(found) = self.ask::<Vec<Found>>("/WindowsRunner", "org.kde.krunner1", "Match", &(super::TITLE,)).await else { return };
        for (id, ..) in found {
            let Some(id) = id.split_once('_').map(|(_, id)| id.to_string()) else { continue };
            if let Some(w) = self.info(&id).await
                && text(&w, "caption").is_some_and(|c| c.starts_with(super::TITLE))
                && w.get("pid").and_then(number).is_some_and(|p| self.ancestors.contains(&p))
            {
                self.id = Some(id);
                return;
            }
        }
    }

    pub async fn hidden(&mut self) -> bool {
        let Some(id) = &self.id else { return false };
        let Some(w) = self.info(id).await else { return false };
        let current = self
            .ask::<OwnedVariant>("/VirtualDesktopManager", "org.freedesktop.DBus.Properties", "Get", &("org.kde.KWin.VirtualDesktopManager", "current"))
            .await
            .and_then(|v| String::try_from(v).ok());
        out_of_sight(&w, current.as_deref())
    }

    async fn info(&self, id: &str) -> Option<Info> {
        self.ask("/KWin", KWIN, "getWindowInfo", &(id,)).await
    }

    async fn ask<T: serde::de::DeserializeOwned + zbus::zvariant::Type>(&self, path: &str, interface: &str, method: &str, body: &(impl serde::Serialize + zbus::zvariant::DynamicType + Sync)) -> Option<T> {
        let call = self.kwin.as_ref()?.call_method(Some(KWIN), path, Some(interface), method, body);
        tokio::time::timeout(PATIENCE, call).await.ok()?.ok()?.body().deserialize().ok()
    }
}

/// Is this window minimised, or on another desktop than `current`? (On no desktop in particular: on all of them.)
fn out_of_sight(w: &Info, current: Option<&str>) -> bool {
    let minimised = w.get("minimized").and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
    let desktops = w.get("desktops").and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
    minimised || current.is_some_and(|c| !desktops.is_empty() && !desktops.iter().any(|d| d == c))
}

fn text(w: &Info, key: &str) -> Option<String> {
    w.get(key).and_then(|v| <&str>::try_from(v).ok()).map(String::from)
}

fn number(v: &OwnedVariant) -> Option<u32> {
    u32::try_from(v).ok().or_else(|| i32::try_from(v).ok().and_then(|n| n.try_into().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    fn window(minimised: bool, desktops: &[&str]) -> Info {
        let v = |v: Variant<'_>| v.try_to_owned().unwrap();
        HashMap::from([("minimized".into(), v(minimised.into())), ("desktops".into(), v(desktops.to_vec().into()))])
    }

    #[test]
    fn minimised_or_on_another_desktop_is_out_of_sight() {
        assert!(!out_of_sight(&window(false, &["a"]), Some("a")));
        assert!(out_of_sight(&window(true, &["a"]), Some("a")));
        assert!(out_of_sight(&window(false, &["b"]), Some("a")));
        assert!(!out_of_sight(&window(false, &["b", "a"]), Some("a")));
        assert!(!out_of_sight(&window(false, &[]), Some("a")), "on every desktop");
        assert!(!out_of_sight(&window(false, &["b"]), None) && !out_of_sight(&Info::new(), Some("a")), "can't be told: in sight");
    }

    /// An answer of any other shape is refused whole, and the window never found.
    #[test]
    fn the_answers_have_the_shape_kwin_sends() {
        use zbus::zvariant::Type;
        assert_eq!(<Vec<Found>>::SIGNATURE.to_string(), "a(sssida{sv})");
        assert_eq!(Info::SIGNATURE.to_string(), "a{sv}");
    }

    #[tokio::test]
    async fn without_kwin_the_window_is_in_sight() {
        assert!(!Window::new(vec![1]).hidden().await);
    }
}
