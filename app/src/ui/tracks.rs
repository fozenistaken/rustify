use std::cmp::Ordering;

use crate::web_api::library::Track;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Default,
    Title,
    Artist,
    Album,
    Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Sort {
    pub key: SortKey,
    pub reverse: bool,
}

impl Sort {
    pub fn click(self, key: SortKey) -> Sort {
        match (self.key == key, self.reverse) {
            (false, _) => Sort { key, reverse: false },
            (true, false) => Sort { key, reverse: true },
            (true, true) => Sort::default(),
        }
    }
}

fn fold(s: &str) -> String {
    s.to_lowercase()
}

fn compare(a: &Track, b: &Track, key: SortKey) -> Ordering {
    match key {
        SortKey::Default => Ordering::Equal,
        SortKey::Title => fold(&a.name).cmp(&fold(&b.name)),
        SortKey::Artist => fold(&a.artist_line()).cmp(&fold(&b.artist_line())),
        SortKey::Album => {
            let name = |t: &Track| t.album.as_ref().map(|x| fold(&x.name)).unwrap_or_default();
            name(a).cmp(&name(b))
        }
        SortKey::Duration => a.duration_ms.cmp(&b.duration_ms),
    }
}

pub fn view(tracks: &[Track], sort: Sort, filter: &str) -> Vec<usize> {
    let needle = fold(filter.trim());
    let mut out: Vec<usize> = (0..tracks.len())
        .filter(|&i| {
            needle.is_empty() || {
                let t = &tracks[i];
                fold(&t.name).contains(&needle)
                    || fold(&t.artist_line()).contains(&needle)
                    || t.album.as_ref().is_some_and(|a| fold(&a.name).contains(&needle))
            }
        })
        .collect();
    if sort.key != SortKey::Default {
        out.sort_by(|&x, &y| compare(&tracks[x], &tracks[y], sort.key).then(x.cmp(&y)));
    }
    if sort.reverse {
        out.reverse();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_api::library::Named;

    fn t(name: &str, artist: &str, album: &str, ms: u64) -> Track {
        Track {
            uri: format!("spotify:track:{name}"),
            name: name.into(),
            artists: vec![Named { name: artist.into(), uri: String::new() }],
            album: Some(Named { name: album.into(), uri: String::new() }),
            duration_ms: ms,
            cover: None,
            art: None,
        }
    }

    #[test]
    fn sort_cycles_and_orders() {
        let list = vec![t("b", "Zed", "x", 300), t("A", "Ann", "y", 100), t("c", "Bo", "a", 200)];
        assert_eq!(view(&list, Sort::default(), ""), vec![0, 1, 2]);
        let s = Sort::default().click(SortKey::Title);
        assert_eq!(view(&list, s, ""), vec![1, 0, 2]);
        let s = s.click(SortKey::Title);
        assert!(s.reverse);
        assert_eq!(view(&list, s, ""), vec![2, 0, 1]);
        assert_eq!(s.click(SortKey::Title), Sort::default());
        assert_eq!(view(&list, Sort::default().click(SortKey::Duration), ""), vec![1, 2, 0]);
        assert_eq!(view(&list, Sort::default().click(SortKey::Album), ""), vec![2, 0, 1]);
        assert_eq!(view(&list, Sort::default().click(SortKey::Artist), ""), vec![1, 2, 0]);
    }

    #[test]
    fn filter_matches_title_artist_album_case_blind() {
        let list = vec![t("Song", "Zed", "x", 1), t("Other", "ANN", "y", 1), t("Third", "Bo", "Annual", 1)];
        assert_eq!(view(&list, Sort::default(), " ann "), vec![1, 2]);
        assert!(view(&list, Sort::default(), "nothing").is_empty());
    }
}
