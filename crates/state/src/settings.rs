//! Every setting the app keeps, in one serialisable tree. The web app scatters
//! these over localStorage keys (`bitchord:player`, `bitchord:theme`,
//! `bitchord:sleep-timer`, lyrics and Discord option stores); here they are
//! one JSON file written by `storage::SettingsStore`.
//!
//! Defaults match the web app's. Every field has a serde default so a file
//! from an older build loads cleanly.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    System,
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn cycled(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FullScreenTheme {
    #[default]
    Simple,
    Glassy,
}

/// Crossfade lengths the web app offers; the native slider allows every whole second between.
pub const CROSSFADE_CHOICES: [u32; 5] = [0, 3, 6, 9, 12];
pub const CROSSFADE_MAX_SEC: f32 = 12.0;
pub const SPEED_MIN: f32 = 0.5;
pub const SPEED_MAX: f32 = 2.0;
pub const AUTOMIX_BAR_CHOICES: [u32; 4] = [4, 8, 16, 32];

/// The ten bands of the graphic equalizer, in Hz.
pub const EQ_BANDS_HZ: [f32; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const EQ_GAIN_DB: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EqPreset {
    Flat,
    BassBoost,
    TrebleBoost,
    Vocal,
    Rock,
    Pop,
    Jazz,
    Classical,
    Electronic,
    Loudness,
    Custom,
}

impl EqPreset {
    pub const ALL: [EqPreset; 11] = [
        Self::Flat,
        Self::BassBoost,
        Self::TrebleBoost,
        Self::Vocal,
        Self::Rock,
        Self::Pop,
        Self::Jazz,
        Self::Classical,
        Self::Electronic,
        Self::Loudness,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::BassBoost => "Bass Booster",
            Self::TrebleBoost => "Treble Booster",
            Self::Vocal => "Vocal Booster",
            Self::Rock => "Rock",
            Self::Pop => "Pop",
            Self::Jazz => "Jazz",
            Self::Classical => "Classical",
            Self::Electronic => "Electronic",
            Self::Loudness => "Loudness",
            Self::Custom => "Custom",
        }
    }

    /// Gains in dB for [EQ_BANDS_HZ]; `None` for Custom, which keeps the user's own.
    pub fn gains(self) -> Option<[f32; 10]> {
        Some(match self {
            Self::Flat => [0.0; 10],
            Self::BassBoost => [6.0, 5.0, 4.0, 2.5, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            Self::TrebleBoost => [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 5.0, 6.0],
            Self::Vocal => [-2.0, -2.0, -1.0, 1.0, 3.0, 3.5, 3.0, 1.5, 0.0, -1.0],
            Self::Rock => [4.5, 3.5, 2.0, 0.5, -1.0, -0.5, 1.0, 2.5, 3.5, 4.0],
            Self::Pop => [-1.0, 0.0, 1.5, 3.0, 3.5, 2.5, 1.0, 0.0, -0.5, -1.0],
            Self::Jazz => [3.0, 2.0, 1.0, 1.5, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0],
            Self::Classical => [4.0, 3.0, 2.0, 1.0, -1.0, -1.0, 0.0, 2.0, 3.0, 3.5],
            Self::Electronic => [4.5, 4.0, 1.0, 0.0, -2.0, 2.0, 1.0, 1.5, 4.0, 5.0],
            Self::Loudness => [6.0, 4.0, 0.0, 0.0, -2.0, 0.0, -1.0, -5.0, 5.0, 1.0],
            Self::Custom => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqualizerSettings {
    pub enabled: bool,
    pub preset: EqPreset,
    pub bands_db: [f32; 10],
    /// Pre-amplification, applied before the bands, to leave headroom for boosts.
    pub preamp_db: f32,
}

impl Default for EqualizerSettings {
    fn default() -> Self {
        Self { enabled: false, preset: EqPreset::Flat, bands_db: [0.0; 10], preamp_db: 0.0 }
    }
}

impl EqualizerSettings {
    pub fn apply_preset(&mut self, preset: EqPreset) {
        self.preset = preset;
        if let Some(gains) = preset.gains() {
            self.bands_db = gains;
        }
    }

    pub fn set_band(&mut self, band: usize, db: f32) {
        if let Some(slot) = self.bands_db.get_mut(band) {
            *slot = db.clamp(-EQ_GAIN_DB, EQ_GAIN_DB);
            self.preset = EqPreset::Custom;
        }
    }
}

/// The player's settings (web: `bitchord:player`), plus the native-only DSP options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackSettings {
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// Keep playing similar music (YouTube Music radio) when the queue runs out.
    pub autoplay: bool,
    pub volume: f32,
    pub muted: bool,
    /// 0 is off; 0–12 s.
    pub crossfade_sec: f32,
    /// Gapless between tracks when crossfade and Automix are off.
    pub gapless: bool,
    /// Load the next song while this one plays, so skipping to it is instant.
    /// Off: it is only got ready in the last 30 s, for the handover.
    pub preload_next: bool,
    /// Beat-matched, phrase-aligned blends. Overrides `crossfade_sec`.
    pub automix: bool,
    pub automix_bars: u32,
    /// 0.5×–2.0×.
    pub speed: f32,
    /// Keep pitch when the speed changes.
    pub keep_pitch: bool,
    pub skip_silence: bool,
    /// Level tracks to −14 LUFS using YouTube's loudness figure or ReplayGain tags.
    pub normalize: bool,
    pub show_nerd_stats: bool,
    /// Play a music video as its catalogue song.
    pub prefer_music_only: bool,
    /// Try modules (Hi-Res sources) before YouTube's own stream.
    pub direct_source_stream: bool,
    /// The output device by name; `None` is the system default.
    pub output_device: Option<String>,
    pub equalizer: EqualizerSettings,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            shuffle: false,
            repeat: RepeatMode::Off,
            autoplay: true,
            volume: 1.0,
            muted: false,
            crossfade_sec: 0.0,
            gapless: true,
            preload_next: true,
            automix: false,
            automix_bars: 16,
            speed: 1.0,
            keep_pitch: true,
            skip_silence: false,
            normalize: false,
            show_nerd_stats: false,
            prefer_music_only: false,
            direct_source_stream: false,
            output_device: None,
            equalizer: EqualizerSettings::default(),
        }
    }
}

impl PlaybackSettings {
    pub fn set_crossfade(&mut self, seconds: f32) {
        self.crossfade_sec = seconds.clamp(0.0, CROSSFADE_MAX_SEC).round();
    }

    pub fn set_speed(&mut self, speed: f32) {
        // Steps of 0.05×, as the speed menu offers.
        self.speed = ((speed.clamp(SPEED_MIN, SPEED_MAX) * 20.0).round()) / 20.0;
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if self.volume > 0.0 {
            self.muted = false;
        }
    }

    /// The gain the engine applies: volume on a perceptual curve, zero when muted.
    pub fn output_gain(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume * self.volume }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SleepPrefs {
    pub fade_out: bool,
    pub custom_minutes: u32,
}

impl Default for SleepPrefs {
    fn default() -> Self {
        Self { fade_out: true, custom_minutes: 90 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LyricsSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsSettings {
    pub enabled: bool,
    /// Provider ids in the order they're asked (web: lyrics/sources.ts).
    pub providers: Vec<String>,
    /// Providers switched off.
    pub disabled: Vec<String>,
    /// Keep looking for word timing after a line-timed answer.
    pub prefer_syllables: bool,
    pub size: LyricsSize,
    pub show_translation: bool,
    pub blur_inactive: bool,
    /// Word-timed lines lift letter by letter as the wipe reaches each one,
    /// instead of a whole word at a time.
    pub letter_by_letter: bool,
}

/// One lyric provider (web `lyrics/sources.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LyricsSource {
    pub id: &'static str,
    pub label: &'static str,
    pub detail: &'static str,
    pub word_synced: bool,
}

/// The providers in default priority.
pub const LYRICS_SOURCES: [LyricsSource; 16] = [
    LyricsSource { id: "lrc-red", label: "lrc.red", detail: "Apple timings by recording, syllable by syllable", word_synced: true },
    LyricsSource { id: "bini", label: "BiniLyrics", detail: "The same Apple timings, matched on the recording itself", word_synced: true },
    LyricsSource { id: "zarz", label: "Zarz Apple Music", detail: "Apple Music's own lyrics, syllable by syllable, found by song", word_synced: true },
    LyricsSource { id: "better-lyrics", label: "BetterLyrics", detail: "Apple Music timings, word by word", word_synced: true },
    LyricsSource { id: "better-lyrics-portato", label: "BetterLyrics Portato", detail: "QQ Music karaoke timings through BetterLyrics", word_synced: true },
    LyricsSource { id: "lyrics-plus", label: "LyricsPlus", detail: "Syllable by syllable, on community mirrors", word_synced: true },
    LyricsSource { id: "unison", label: "Unison", detail: "Contributed by listeners, so it has what nobody licensed", word_synced: true },
    LyricsSource { id: "amll", label: "AMLL TTML DB", detail: "Community TTML, syllable by syllable, with romanisation and translations", word_synced: true },
    LyricsSource { id: "spicy-lyrics", label: "Spicy Lyrics", detail: "Community karaoke syncs, else Apple Music's (needs a developer key)", word_synced: true },
    LyricsSource { id: "netease", label: "NetEase Cloud Music", detail: "Huge community catalogue, strong on anime, J-Pop, K-Pop and indie; word-timed YRC", word_synced: true },
    LyricsSource { id: "petit-lyrics", label: "PetitLyrics", detail: "Official Japanese lyrics, timed character by character", word_synced: true },
    LyricsSource { id: "youtube-captions", label: "YouTube captions", detail: "Timed captions matched to the exact playing video", word_synced: false },
    LyricsSource { id: "youtube-music", label: "YouTube Music", detail: "Timed lyrics from the playing video’s Lyrics tab", word_synced: false },
    LyricsSource { id: "kugou", label: "KuGou", detail: "Whole lines, strong outside the English catalogue", word_synced: false },
    LyricsSource { id: "lrclib", label: "LRCLIB", detail: "Whole lines only, and always up", word_synced: false },
    LyricsSource { id: "genius", label: "Genius", detail: "Plain text fallback, massive web catalogue", word_synced: false },
];

pub fn lyrics_source(id: &str) -> Option<&'static LyricsSource> {
    LYRICS_SOURCES.iter().find(|s| s.id == id)
}

/// A saved order brought up to date (LyricsSource.ordered): unknown ids
/// dropped, and a source added since slotted in right after the one it's
/// declared behind, so it lands where a fresh install puts it.
pub fn ordered_sources(saved: &[String]) -> Vec<String> {
    let offered: Vec<&str> = LYRICS_SOURCES.iter().map(|s| s.id).collect();
    // The first desktop build's default: the web's default order replaces it.
    if saved == ["lrclib", "youtube"] {
        return offered.iter().map(|s| s.to_string()).collect();
    }
    let mut result: Vec<String> = Vec::new();
    for id in saved {
        // The old desktop id for the YouTube Music provider.
        let id = if id == "youtube" { "youtube-music" } else { id.as_str() };
        if offered.contains(&id) && !result.iter().any(|r| r == id) {
            result.push(id.to_string());
        }
    }
    for (i, id) in offered.iter().enumerate() {
        if result.iter().any(|r| r == id) {
            continue;
        }
        let before = offered[..i].iter().rev().find(|b| result.iter().any(|r| r == *b));
        let at = before.and_then(|b| result.iter().position(|r| r == b)).map(|p| p + 1).unwrap_or(0);
        result.insert(at, id.to_string());
    }
    result
}

impl LyricsSettings {
    /// The sources that will be asked, in the order they're asked.
    pub fn enabled_sources(&self) -> Vec<String> {
        ordered_sources(&self.providers).into_iter().filter(|id| !self.disabled.contains(id)).collect()
    }
}

impl Default for LyricsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            providers: LYRICS_SOURCES.iter().map(|s| s.id.to_string()).collect(),
            disabled: Vec::new(),
            prefer_syllables: false,
            size: LyricsSize::Medium,
            show_translation: false,
            blur_inactive: true,
            letter_by_letter: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActivityKind {
    #[default]
    Listening,
    Playing,
    Watching,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PresenceButton {
    pub label: String,
    /// Supports `{song_name}`, `{artist_name}`, `{album_name}`, `{video_id}`.
    pub url: String,
    /// Shown on the Discord card; each button can be turned off on its own.
    #[serde(default = "shown_by_default")]
    pub shown: bool,
}

fn shown_by_default() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordSettings {
    pub enabled: bool,
    pub activity: ActivityKind,
    /// The details line leads with the song (true) or the artist.
    pub lead_with_song: bool,
    pub show_buttons: bool,
    pub buttons: Vec<PresenceButton>,
}

impl Default for DiscordSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            activity: ActivityKind::Listening,
            lead_with_song: true,
            show_buttons: true,
            buttons: vec![
                PresenceButton { label: "Listen on YouTube Music".into(), url: "https://music.youtube.com/watch?v={video_id}".into(), shown: true },
                PresenceButton { label: "Get Anora".into(), url: "https://github.com/skidium/Anora".into(), shown: true },
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrobbleSettings {
    pub lastfm_enabled: bool,
    pub listenbrainz_enabled: bool,
    pub send_now_playing: bool,
    /// Tracks shorter than this are never scrobbled (ScrobbleManager.minSongDuration).
    pub min_track_sec: u32,
    /// Share of the track to hear before scrobbling, capped at `max_delay_sec`.
    pub percent: f32,
    pub max_delay_sec: u32,
    pub primary_artist_only: bool,
}

impl Default for ScrobbleSettings {
    fn default() -> Self {
        Self {
            lastfm_enabled: false,
            listenbrainz_enabled: false,
            send_now_playing: true,
            min_track_sec: 30,
            percent: 0.5,
            max_delay_sec: 240,
            primary_artist_only: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadQuality {
    /// AAC 128 kbps from YouTube.
    Standard,
    /// The best stream available, modules included.
    #[default]
    High,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadSettings {
    /// `None` means `<Music>/Anora`.
    pub folder: Option<String>,
    pub quality: DownloadQuality,
    pub embed_artwork: bool,
    pub embed_lyrics: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContentSettings {
    /// InnerTube `hl`.
    pub language: String,
    /// InnerTube `gl`.
    pub region: String,
    pub hide_explicit: bool,
    /// Send plays to the account's YouTube Music history.
    pub share_listening_history: bool,
}

impl Default for ContentSettings {
    fn default() -> Self {
        Self { language: "en".into(), region: "US".into(), hide_explicit: false, share_listening_history: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibrarySettings {
    /// Folders scanned for local music.
    pub folders: Vec<String>,
    pub scan_on_start: bool,
    /// Spotify playlists play the user's own file of a song, when there is
    /// one, before matching it on YouTube Music.
    pub spotify_local_first: bool,
    /// Any YouTube song played anywhere (Home, search, albums, radio) plays
    /// from the user's own file of it, when there is one.
    pub local_everywhere: bool,
    /// Favourites go to the account's Liked Music on YouTube Music; off, or
    /// signed out, they go to the Favourites playlist on this computer.
    pub favourites_on_youtube: bool,
    /// The order of On This Computer.
    pub local_sort: LocalSort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocalSort {
    /// By artist, then album, then track number.
    #[default]
    Artist,
    Title,
    /// By album, then track number.
    Album,
    /// Most recently changed file first.
    Newest,
    Oldest,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self { folders: Vec::new(), scan_on_start: false, spotify_local_first: true, local_everywhere: false, favourites_on_youtube: true, local_sort: LocalSort::Artist }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub theme: ThemePreference,
    pub full_screen_theme: FullScreenTheme,
    /// Tint album and playlist pages with the artwork's colour.
    pub page_tint: bool,
    pub reduce_motion: bool,
    /// The window's zoom in percent (Ctrl +/−/0); 0 in older files means 100.
    pub zoom_percent: u32,
}

/// Browser zoom steps, in percent.
pub const ZOOM_STEPS: [u32; 11] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200];

impl AppearanceSettings {
    pub fn zoom(&self) -> f32 {
        match self.zoom_percent {
            0 => 1.0,
            p => p.clamp(ZOOM_STEPS[0], ZOOM_STEPS[ZOOM_STEPS.len() - 1]) as f32 / 100.0,
        }
    }

    /// The next zoom step up (`dir` > 0) or down from the current one.
    pub fn zoom_step(&self, dir: i32) -> u32 {
        let now = (self.zoom() * 100.0).round() as u32;
        if dir > 0 {
            ZOOM_STEPS.iter().copied().find(|&s| s > now).unwrap_or(ZOOM_STEPS[ZOOM_STEPS.len() - 1])
        } else {
            ZOOM_STEPS.iter().rev().copied().find(|&s| s < now).unwrap_or(ZOOM_STEPS[0])
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettings {
    pub close_to_tray: bool,
    pub start_minimized: bool,
    pub media_keys: bool,
    /// Updates wait for a click instead of installing themselves (off by
    /// default: Anora updates itself between songs).
    pub manual_updates: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginsSettings {
    pub plugin_paths: Vec<String>,
    pub config_dirs: std::collections::BTreeMap<String, String>,
    /// Extensions (by path) turned off: kept, but not started.
    pub disabled: Vec<String>,
    /// Each extension's name (by path), to show it while it's off.
    pub names: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub playback: PlaybackSettings,
    pub sleep: SleepPrefs,
    pub lyrics: LyricsSettings,
    pub discord: DiscordSettings,
    pub scrobble: ScrobbleSettings,
    pub downloads: DownloadSettings,
    pub content: ContentSettings,
    pub library: LibrarySettings,
    pub appearance: AppearanceSettings,
    pub desktop: DesktopSettings,
    pub plugins: PluginsSettings,
    /// The first-run guide was finished or skipped.
    pub onboarded: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_first_is_on_for_older_settings() {
        let old: Settings = serde_json::from_str(r#"{"library":{"folders":["C:/Music"],"scan_on_start":true}}"#).unwrap();
        assert!(old.library.spotify_local_first);
        assert!(old.library.scan_on_start);
        let off: Settings = serde_json::from_str(r#"{"library":{"spotify_local_first":false}}"#).unwrap();
        assert!(!off.library.spotify_local_first);
    }

    #[test]
    fn zoom_steps() {
        let mut a = AppearanceSettings::default();
        assert_eq!(a.zoom(), 1.0);
        assert_eq!(a.zoom_step(1), 110);
        assert_eq!(a.zoom_step(-1), 90);
        a.zoom_percent = 200;
        assert_eq!(a.zoom_step(1), 200);
        a.zoom_percent = 50;
        assert_eq!(a.zoom_step(-1), 50);
        a.zoom_percent = 67;
        assert_eq!(a.zoom_step(1), 75);
    }

    #[test]
    fn old_files_load_with_defaults() {
        let s: Settings = serde_json::from_str(r#"{"playback":{"volume":0.5}}"#).unwrap();
        assert_eq!(s.playback.volume, 0.5);
        assert!(s.playback.autoplay);
        assert_eq!(s.appearance.theme, ThemePreference::Dark);
        assert_eq!(s.scrobble.min_track_sec, 30);
    }

    #[test]
    fn clamps() {
        let mut p = PlaybackSettings::default();
        p.set_speed(3.0);
        assert_eq!(p.speed, 2.0);
        p.set_speed(1.234);
        assert_eq!(p.speed, 1.25);
        p.set_crossfade(20.0);
        assert_eq!(p.crossfade_sec, 12.0);
        let mut eq = EqualizerSettings::default();
        eq.apply_preset(EqPreset::Rock);
        eq.set_band(0, 40.0);
        assert_eq!(eq.bands_db[0], EQ_GAIN_DB);
        assert_eq!(eq.preset, EqPreset::Custom);
    }

    #[test]
    fn repeat_cycles() {
        assert_eq!(RepeatMode::Off.cycled().cycled().cycled(), RepeatMode::Off);
    }
}

#[cfg(test)]
mod lyric_source_tests {
    use super::*;

    #[test]
    fn saved_orders_catch_up() {
        let all: Vec<String> = LYRICS_SOURCES.iter().map(|s| s.id.to_string()).collect();
        assert_eq!(ordered_sources(&["lrclib".into(), "youtube".into()]), all);
        let mine = ordered_sources(&["lrclib".into(), "lrc-red".into(), "gone".into()]);
        // As the web: a missing source slots in right after the nearest one declared before it.
        assert_eq!(&mine[..4], ["lrclib", "genius", "lrc-red", "bini"]);
        assert_eq!(mine.len(), LYRICS_SOURCES.len());
    }
}
