//! Wrapped: a year of listening, worked out from the play history.
//!
//! A play is recorded when a song starts, so the time listened is the gap to
//! the next play, capped at the song's length: a skip counts for as long as it
//! played. A play counts towards the top lists after 30 seconds (or half a
//! shorter song).

use std::collections::HashMap;

use model::Track;

use crate::HistoryRow;

/// Days since 1970-01-01 to (year, month 1–12, day) (Howard Hinnant's `civil_from_days`).
pub fn civil(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + i64::from(m <= 2)) as i32;
    (y, m, d)
}

/// (year, month, day) to days since 1970-01-01.
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The year's first and next year's first second.
/// shortcut: UTC, not the local time zone, so a play in the last or first hours of
/// the year can land in its neighbour; read the zone from the OS if that matters.
pub fn year_bounds(year: i32) -> (i64, i64) {
    (days_from_civil(year, 1, 1) * 86_400, days_from_civil(year + 1, 1, 1) * 86_400)
}

pub fn date_of(secs: i64) -> (i32, u32, u32) {
    civil(secs.div_euclid(86_400))
}

/// The year whose Wrapped is offered on `now`: from December 27 through January.
pub fn season(now: i64) -> Option<i32> {
    match date_of(now) {
        (y, 12, d) if d >= 27 => Some(y),
        (y, 1, _) => Some(y - 1),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopSong {
    pub track: Track,
    pub plays: u32,
    pub minutes: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopArtist {
    pub name: String,
    pub id: Option<String>,
    pub plays: u32,
    pub minutes: u32,
    /// The cover of the artist's most played song.
    pub image: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopAlbum {
    pub name: String,
    pub id: Option<String>,
    pub artist: String,
    pub plays: u32,
    pub image: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wrapped {
    pub year: i32,
    pub plays: u32,
    pub minutes: u32,
    pub songs: u32,
    pub artists: u32,
    pub top_songs: Vec<TopSong>,
    pub top_artists: Vec<TopArtist>,
    pub top_albums: Vec<TopAlbum>,
    /// Minutes listened in each month.
    pub months: [u32; 12],
    /// Days with any listening, and the longest run of them.
    pub days: u32,
    pub streak: u32,
    /// The day with the most listening: (month, day, minutes).
    pub top_day: Option<(u32, u32, u32)>,
    pub first: Option<Track>,
}

const MIN_PLAY_SECS: i64 = 30;
const FALLBACK_LENGTH: i64 = 180;

/// `rows`: the year's plays, oldest first (`Database::history_between`).
pub fn compute(year: i32, rows: &[HistoryRow]) -> Wrapped {
    let mut w = Wrapped { year, first: rows.first().map(|r| r.track.clone()), ..Default::default() };
    let mut songs: HashMap<&str, TopSong> = HashMap::new();
    let mut artists: HashMap<String, TopArtist> = HashMap::new();
    let mut albums: HashMap<(String, String), TopAlbum> = HashMap::new();
    let mut days: HashMap<i64, i64> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let length = row.track.duration_sec.map(i64::from).filter(|d| *d > 0).unwrap_or(FALLBACK_LENGTH);
        let listened = match rows.get(i + 1) {
            Some(next) => (next.played_at - row.played_at).clamp(0, length),
            None => length,
        };
        if listened < MIN_PLAY_SECS.min(length / 2) {
            continue;
        }
        let minutes = (listened / 60) as u32;
        w.plays += 1;
        w.minutes += minutes;
        let day = row.played_at.div_euclid(86_400);
        *days.entry(day).or_default() += listened;
        w.months[(civil(day).1 - 1) as usize] += minutes;

        let t = &row.track;
        let song = songs.entry(t.video_id.as_str()).or_insert_with(|| TopSong { track: t.clone(), plays: 0, minutes: 0 });
        song.plays += 1;
        song.minutes += minutes;
        let artist_name = t.artists.first().map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Unknown Artist".into());
        let artist = artists.entry(artist_name.clone()).or_insert_with(|| TopArtist {
            name: artist_name.clone(),
            id: t.artists.first().and_then(|a| a.id.clone()),
            plays: 0,
            minutes: 0,
            image: None,
        });
        artist.plays += 1;
        artist.minutes += minutes;
        if artist.id.is_none() {
            artist.id = t.artists.first().and_then(|a| a.id.clone());
        }
        if let Some(album) = &t.album {
            let entry = albums.entry((album.name.clone(), artist_name.clone())).or_insert_with(|| TopAlbum {
                name: album.name.clone(),
                id: album.id.clone(),
                artist: artist_name.clone(),
                plays: 0,
                image: t.thumbnail.clone(),
            });
            entry.plays += 1;
        }
    }
    w.songs = songs.len() as u32;
    w.artists = artists.len() as u32;

    let mut top_songs: Vec<TopSong> = songs.into_values().collect();
    top_songs.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.minutes.cmp(&a.minutes)).then(a.track.title.cmp(&b.track.title)));
    let mut top_artists: Vec<TopArtist> = artists.into_values().collect();
    for a in &mut top_artists {
        a.image = top_songs.iter().find(|s| s.track.artists.first().is_some_and(|x| x.name == a.name)).and_then(|s| s.track.thumbnail.clone());
    }
    top_artists.sort_by(|a, b| b.minutes.cmp(&a.minutes).then(b.plays.cmp(&a.plays)).then(a.name.cmp(&b.name)));
    let mut top_albums: Vec<TopAlbum> = albums.into_values().collect();
    top_albums.sort_by(|a, b| b.plays.cmp(&a.plays).then(a.name.cmp(&b.name)));
    top_songs.truncate(10);
    top_artists.truncate(5);
    top_albums.truncate(5);
    (w.top_songs, w.top_artists, w.top_albums) = (top_songs, top_artists, top_albums);

    let mut listened_days: Vec<i64> = days.keys().copied().collect();
    listened_days.sort_unstable();
    w.days = listened_days.len() as u32;
    let mut run = 0u32;
    for (i, d) in listened_days.iter().enumerate() {
        run = if i > 0 && listened_days[i - 1] == d - 1 { run + 1 } else { 1 };
        w.streak = w.streak.max(run);
    }
    w.top_day = days.iter().max_by_key(|(d, secs)| (**secs, -**d)).map(|(d, secs)| {
        let (_, m, day) = civil(*d);
        (m, day, (*secs / 60) as u32)
    });
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: &str, album: Option<&str>, secs: u32) -> Track {
        serde_json::from_value(serde_json::json!({
            "video_id": id, "title": id, "explicit": false, "duration_sec": secs,
            "artists": [{ "name": artist, "id": null }],
            "album": album.map(|a| serde_json::json!({ "name": a, "id": null })),
        }))
        .unwrap()
    }

    #[test]
    fn dates_round_trip() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(days_from_civil(2026, 12, 27)), (2026, 12, 27));
        assert_eq!(civil(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        let (from, to) = year_bounds(2026);
        assert_eq!((date_of(from), date_of(to - 1)), ((2026, 1, 1), (2026, 12, 31)));
        assert_eq!(season(days_from_civil(2026, 12, 27) * 86_400), Some(2026));
        assert_eq!(season(days_from_civil(2027, 1, 10) * 86_400 + 5), Some(2026));
        assert_eq!(season(days_from_civil(2026, 12, 26) * 86_400), None);
    }

    #[test]
    fn skips_count_for_what_played() {
        let day = days_from_civil(2026, 3, 2) * 86_400;
        let rows = vec![
            HistoryRow { track: song("a", "Frank Ocean", Some("Blonde"), 240), played_at: day },
            // Skipped after 10 seconds: not a play.
            HistoryRow { track: song("b", "SZA", Some("SOS"), 200), played_at: day + 240 },
            HistoryRow { track: song("a", "Frank Ocean", Some("Blonde"), 240), played_at: day + 250 },
            HistoryRow { track: song("c", "Frank Ocean", None, 180), played_at: day + 86_400 },
        ];
        let w = compute(2026, &rows);
        assert_eq!((w.plays, w.minutes, w.songs, w.artists), (3, 11, 2, 1));
        assert_eq!(w.top_songs[0].track.video_id, "a");
        assert_eq!((w.top_artists[0].name.as_str(), w.top_artists[0].plays), ("Frank Ocean", 3));
        assert_eq!((w.top_albums[0].name.as_str(), w.top_albums[0].plays), ("Blonde", 2));
        assert_eq!((w.days, w.streak, w.months[2]), (2, 2, 11));
        assert_eq!(w.top_day, Some((3, 2, 8)));
        assert_eq!(w.first.unwrap().video_id, "a");
    }
}
