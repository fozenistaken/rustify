#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Home,
    Liked,
    Playlist(String),
    Album(String),
    Artist(String),
    Show(String),
    Search(String),
    Settings,
    Profile,
    Equalizer,
    Dj,
}

impl Route {
    pub fn from_uri(uri: &str) -> Option<Route> {
        let mut parts = uri.split(':');
        if parts.next()? != "spotify" {
            return None;
        }
        let kind = parts.next()?;
        let id = parts.next()?.to_owned();
        match (kind, parts.next()) {
            ("playlist", None) => Some(Route::Playlist(id)),
            ("album", None) => Some(Route::Album(id)),
            ("artist", None) => Some(Route::Artist(id)),
            ("show", None) => Some(Route::Show(id)),
            ("user", Some("collection")) => Some(Route::Liked),
            _ => None,
        }
    }
}

pub fn id_of(uri: &str) -> &str {
    uri.rsplit(':').next().unwrap_or(uri)
}

pub struct History {
    back: Vec<Route>,
    current: Route,
    forward: Vec<Route>,
}

impl Default for History {
    fn default() -> Self {
        Self { back: Vec::new(), current: Route::Home, forward: Vec::new() }
    }
}

impl History {
    pub fn current(&self) -> &Route {
        &self.current
    }

    pub fn push(&mut self, r: Route) -> bool {
        if r == self.current {
            return false;
        }
        if matches!((&self.current, &r), (Route::Search(_), Route::Search(_))) {
            self.current = r;
            return true;
        }
        self.back.push(std::mem::replace(&mut self.current, r));
        self.forward.clear();
        true
    }

    pub fn previous(&self) -> Option<&Route> {
        self.back.last()
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn back(&mut self) -> bool {
        let Some(r) = self.back.pop() else { return false };
        self.forward.push(std::mem::replace(&mut self.current, r));
        true
    }

    pub fn forward(&mut self) -> bool {
        let Some(r) = self.forward.pop() else { return false };
        self.back.push(std::mem::replace(&mut self.current, r));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_clears_forward_and_back_forward_round_trip() {
        let mut h = History::default();
        assert!(h.push(Route::Liked));
        assert!(h.push(Route::Album("a".into())));
        assert!(h.back());
        assert_eq!(h.current(), &Route::Liked);
        assert!(h.forward());
        assert_eq!(h.current(), &Route::Album("a".into()));
        h.back();
        h.push(Route::Artist("b".into()));
        assert!(!h.can_forward());
        h.back();
        h.back();
        assert_eq!(h.current(), &Route::Home);
        assert!(!h.back());
    }

    #[test]
    fn same_route_is_not_pushed_and_typing_replaces_search() {
        let mut h = History::default();
        assert!(!h.push(Route::Home));
        h.push(Route::Search("a".into()));
        h.push(Route::Search("ab".into()));
        assert!(h.back());
        assert_eq!(h.current(), &Route::Home);
    }

    #[test]
    fn the_profile_page_is_part_of_the_history_and_has_no_uri() {
        let mut h = History::default();
        assert!(h.push(Route::Profile));
        assert!(!h.push(Route::Profile));
        assert!(h.back() && h.forward());
        assert_eq!(h.current(), &Route::Profile);
        assert_eq!(Route::from_uri("spotify:user:me"), None);
    }

    #[test]
    fn routes_from_uris() {
        assert_eq!(Route::from_uri("spotify:playlist:x"), Some(Route::Playlist("x".into())));
        assert_eq!(Route::from_uri("spotify:user:me:collection"), Some(Route::Liked));
        assert_eq!(Route::from_uri("spotify:track:x"), None);
        assert_eq!(id_of("spotify:album:abc"), "abc");
    }
}
