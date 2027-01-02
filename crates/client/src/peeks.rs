//! What Widgets look up by themselves: an album's songs (the record), an artist's page (nearby). Asked for quietly
//! (`Command::Peek`: a failure shows no toast), once each, and kept apart from the pages the user opens.

use crate::app::App;
use singularity_proto::{ArtistPage, Command, TrackPage};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// At most this many answers are kept.
const KEPT: usize = 64;

/// What a look came back with.
#[derive(Clone, Debug)]
pub enum Look {
    Tracks(Arc<TrackPage>),
    #[allow(dead_code)]
    Artist(Arc<ArtistPage>),
    Failed,
}

#[derive(Default)]
pub struct Peeks {
    /// None: asked, not answered yet
    looks: HashMap<String, Option<Look>>,
    /// what was asked for, oldest first
    order: VecDeque<String>,
}

impl Peeks {
    pub fn answer(&mut self, uri: &str, tracks: Option<TrackPage>, artist: Option<ArtistPage>) {
        if let Some(slot) = self.looks.get_mut(uri) {
            *slot = Some(match (tracks, artist) {
                (Some(t), _) => Look::Tracks(Arc::new(t)),
                (_, Some(a)) => Look::Artist(Arc::new(a)),
                _ => Look::Failed,
            });
        }
    }

    /// The Daemon is there (again): what it never answered, or couldn't, is asked for once more when it's next wanted.
    pub fn connected(&mut self) {
        self.looks.retain(|_, l| matches!(l, Some(Look::Tracks(_) | Look::Artist(_))));
        self.order.retain(|u| self.looks.contains_key(u));
    }
}

impl App {
    /// What `uri` (an album, a playlist or an artist) holds; asks for it the first time. None until the answer.
    pub(crate) fn look_up(&mut self, uri: &str) -> Option<Look> {
        if let Some(l) = self.peeks.looks.get(uri) {
            return l.clone();
        }
        if !matches!(self.link, crate::app::Link::Connected { .. }) || !self.send_ok(Command::Peek { uri: uri.into() }) {
            return None;
        }
        let p = &mut self.peeks;
        p.looks.insert(uri.into(), None);
        p.order.push_back(uri.into());
        if p.order.len() > KEPT && let Some(old) = p.order.pop_front() {
            p.looks.remove(&old);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_thing_is_asked_for_once_and_again_after_a_failure_and_a_reconnect() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        let mut a = App::new(Some(tx));
        assert!(a.look_up("spotify:album:1").is_none() && rx.try_recv().is_err(), "no Daemon, nothing asked");
        a.link = crate::app::Link::Connected { version: "test".into() };
        let mut asked = || std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| matches!(c, Command::Peek { .. })).count();
        assert!(a.look_up("spotify:album:1").is_none() && a.look_up("spotify:album:1").is_none());
        assert_eq!(asked(), 1);
        a.hear(singularity_proto::Event::Peeked { uri: "spotify:album:1".into(), tracks: None, artist: None });
        assert!(matches!(a.look_up("spotify:album:1"), Some(Look::Failed)));
        assert_eq!(asked(), 0);
        a.peeks.connected();
        assert!(a.look_up("spotify:album:1").is_none());
        a.hear(singularity_proto::Event::Peeked { uri: "spotify:album:1".into(), tracks: Some(TrackPage::default()), artist: None });
        assert!(matches!(a.look_up("spotify:album:1"), Some(Look::Tracks(_))));
        a.peeks.connected();
        assert!(a.look_up("spotify:album:1").is_some(), "an answer is kept");
        for i in 0..100 {
            a.look_up(&format!("spotify:artist:{i}"));
        }
        assert_eq!(a.peeks.looks.len(), KEPT);
    }
}
