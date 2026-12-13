//! Screenshot mode, for the README's pictures: off unless its variables are set.
//!
//! - `SONORA_SHOWCASE_NAME=skidium`: the account name shown (sidebar, the
//!   home strapline that names the account).
//! - `SONORA_SHOWCASE_HIDE=title|title`: home songs whose titles start with
//!   one of these are left out...
//! - `SONORA_SHOWCASE_FILL=artist|artist`: ...and their places taken by songs
//!   of these artists, in turn.

use model::{HomePage, ItemKind, MusicItem};
use providers::youtube::{Account, SearchFilter, YouTube};

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn list(name: &str) -> Vec<String> {
    var(name).map(|v| v.split('|').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

pub fn account(mut a: Account) -> Account {
    if let Some(name) = var("SONORA_SHOWCASE_NAME") {
        a.name = name;
    }
    a
}

pub fn home(yt: &YouTube, mut page: HomePage) -> HomePage {
    let name = var("SONORA_SHOWCASE_NAME");
    let real = yt.account().ok().map(|a| a.name);
    if let (Some(name), Some(real)) = (&name, &real) {
        for shelf in &mut page.shelves {
            if shelf.strapline.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(real)) {
                shelf.strapline = Some(name.to_uppercase());
            }
        }
    }
    let hide = list("SONORA_SHOWCASE_HIDE");
    if hide.is_empty() {
        return page;
    }
    // Look-alike Cyrillic and Latin letters count as the same ("ХТТ", "XTT").
    let fold = providers::youtube::fold_title;
    let hidden = |item: &MusicItem| hide.iter().any(|h| fold(&item.title).starts_with(&fold(h)));
    // Songs of the chosen artists not already on the page, taken in turn.
    let shown: Vec<String> = page.shelves.iter().flat_map(|s| s.items.iter().map(|i| i.id.clone())).collect();
    let mut pools: Vec<std::vec::IntoIter<MusicItem>> = list("SONORA_SHOWCASE_FILL")
        .iter()
        .map(|artist| {
            let songs = yt.search(artist, Some(SearchFilter::Songs)).map(|r| r.songs).unwrap_or_default();
            songs
                .into_iter()
                .filter(|s| s.kind == ItemKind::Song && !shown.contains(&s.id) && !hidden(s))
                .filter(|s| s.artists.first().is_some_and(|a| a.name.eq_ignore_ascii_case(artist)))
                .collect::<Vec<_>>()
                .into_iter()
        })
        .collect();
    let mut turn = 0;
    for shelf in &mut page.shelves {
        let mut kept = Vec::with_capacity(shelf.items.len());
        for item in shelf.items.drain(..) {
            if !hidden(&item) {
                kept.push(item);
                continue;
            }
            for _ in 0..pools.len() {
                let pool = turn % pools.len();
                turn += 1;
                if let Some(mut song) = pools[pool].next() {
                    // Home's song rows show no length.
                    song.duration_sec = None;
                    song.subtitle = format!("Song • {}", model::join_artists(&song.artists));
                    kept.push(song);
                    break;
                }
            }
        }
        shelf.items = kept;
    }
    page
}
