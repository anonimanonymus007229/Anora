# Sonora: how the BitChord web app maps to Rust

The web player (`web/app`, React 19 + Zustand + YouTube.js, ~41k lines) and its
Electron shell (`web/desktop`) were ported to Sonora, a native app on `gpui-kit`
0.13 (`longbridge/gpui-kit`). This file maps every web module to its Rust home
and records what is ported, what is native-only, and what is still open.

## Workspace

```
desktop-native/
  crates/model        shared data types (web: data/music/types.ts, playback/queue types)
  crates/state        queue, player state machine, settings, sleep timer, UI state, scrobble rules
  crates/storage      SQLite (library, history, downloads, cache) + JSON settings + OS keychain
  crates/audio        cpal/symphonia engine: decks, gapless, crossfade, automix, EQ, speed, skip silence
  crates/providers    youtube/ spotify/ modules/ lyrics/ local/ scrobble/ download/
  crates/auth         browser-extension bridge, Google device-code, Spotify PKCE, guest mode
  crates/discord_rpc  Discord Rich Presence over the local IPC pipe/socket
  crates/ui           the gpui-kit app (binary `sonora`)
  extension/          browser extension that hands the browser's sessions to the app
```

## Map

| Web source | Rust destination | Notes |
|---|---|---|
| `styles/tokens.css` | `ui/src/theme.rs` | Every colour token, light + dark, type scale, radii, layout sizes |
| `styles/global.css`, Tailwind classes | `ui/src/theme.rs`, per-view styling | |
| `state/ui.ts` | `state/src/ui.rs` | Side panel, full screen, theme preference, modals |
| `state/player.ts` | `state/src/player.rs` + `audio` | Store → `Player` model; decks → `audio::Engine` |
| `playback/queue/timeline.ts`, `builder.ts` | `state/src/queue.rs` | Line-for-line port, same tests |
| `playback/sleepTimer.ts` | `state/src/sleep.rs` | Same presets, equal-power fade |
| `playback/equalPowerFade.ts` | `audio/src/fade.rs` | |
| `playback/youtube/*` (YouTube.js, Shaka, BotGuard) | `providers/src/youtube/*` | Direct InnerTube client; VISIONOS direct URLs, no SABR/MSE |
| `data/music/api.ts`, `mappers.ts`, `queries.ts` | `providers/src/youtube/{client,parse}.rs` | Renderers → `model` types |
| `data/match/trackMatcher.ts` | `providers/src/matcher.rs` | |
| `data/spotify/*`, extension `lib/spotify.ts` | `providers/src/spotify.rs` (`Library`, `WebLibrary`) + `auth/src/spotify_web.rs` (`gql`) | Browser session: the web player's pathfinder GraphQL (libraryV3, fetchPlaylist, fetchLibraryTracks, profileAttributes) with Client-Token, like the extension; `api.spotify.com` only with official PKCE OAuth (it rate-limits the web-player token) |
| `addons/*` | `providers/src/modules.rs` | Hi-Res module sources |
| `lyrics/*` | `providers/src/lyrics/*` | Model, TTML/enhanced LRC/karaoke parsing, the web's 11 sources (lrc.red, BiniLyrics, BetterLyrics, BetterLyrics Portato, LyricsPlus, Unison, YouTube captions, YouTube Music, KuGou, LRCLIB, Genius) plus native-only NetEase (YRC), AMLL TTML DB, PetitLyrics (WSY) and Spicy Lyrics (developer key), the priority race with ISRC identification, `LyricClock` |
| `playback/download.ts`, desktop `downloads.ts` | `providers/src/download.rs` | Tags embedded with `lofty` |
| `playback/automix/*` (Essentia + ONNX) | `audio/src/automix.rs` | Native onset/tempo analysis, beat-aligned blends |
| `playback/discordPresence.ts`, extension `lib/discord.ts` | `discord_rpc` | **User-token gateway removed**; local IPC with app id `1543679166967193620` |
| `extension/useYtAuth.ts`, extension `ytAuth.ts` | `auth/src/google.rs` | Cookie SAPISIDHASH → OAuth device flow, tokens in keychain |
| `extension/useSpotifyAuth.ts` | `auth/src/spotify.rs` | |
| `lib/artworkColor.ts`, `lib/meshPalette.ts` | `ui/src/art.rs` | Same averaging and trio maths, on decoded images |
| `lib/artwork.ts` | `providers/src/youtube/artwork.rs` | Same CDN size snapping |
| localStorage / IndexedDB / `storage.local` | `storage` | Settings JSON, SQLite, keychain |
| `shell/AppShell.tsx` | `ui/src/views/mod.rs` | Sidebar + page + player pill + side panel |
| `shell/Sidebar.tsx` | `ui/src/views/sidebar.rs` | |
| `shell/PlayerBar.tsx`, `Lcd.tsx`, `VolumeControl.tsx` | `ui/src/views/player.rs` | |
| `shell/UpNext.tsx`, `SidePanel.tsx` | `ui/src/views/player.rs` | |
| `shell/LyricsPanel.tsx` + am-lyrics 1.8.2 | `ui/src/views/lyrics.rs` | Word wipe with 30px feather, syllables, rise, opacity steps, glide scroll, gap dots, background vocals, provider picker |
| `shell/FullScreenPlayer.tsx`, `MeshBackdrop.tsx` | `ui/src/views/full_screen.rs`, `ui/src/mesh.rs` | Pill morph, cover flight, Apple layout, column-in; the mesh shader runs on the CPU |
| `pages/ArtistPage.tsx` | `ui/src/views/artist.rs` | Full-bleed hero, Apple logo or name, tinted page, 56px Play, Latest Release beside Top Songs, About; Apple's motion header (HLS video) shows as its still |
| `data/apple/artistArt.ts`, `artistPage.ts`, `webToken.ts` | `providers/src/apple.rs` | iTunes search, then the music.apple.com header; the catalog record when the page has none |
| `components/music/ShelfView.tsx`, `components/shelf.ts` | `ui/src/views/shelf.rs` | Columns per window width, hover arrows paging by a screen; the wheel scrolls the page, not the shelf |
| (no web equivalent: React only re-renders what changed) | `ui/src/views/hosts.rs` | Page and sidebar are cached views; pill, side panel and full screen redraw on their own frames, so animations never rebuild the page |
| `shell/SidePanel.tsx`, `UpNext.tsx` | `ui/src/views/player.rs` | |
| `shell/NerdStats.tsx`, `AudioPipelineDialog.tsx`, `QualityBadge.tsx` | `ui/src/views/player.rs`, `views/dialogs.rs` | |
| `components/music/TrackMenu.tsx`, `components/Menu.tsx` | `ui/src/views/widgets.rs` | |
| `pages/*` | `ui/src/views/pages.rs`, `views/settings.rs` | Routes and settings pages |
| stores (`store/*`), page loaders | `ui/src/app.rs`, `playback.rs`, `services.rs` | App state, playback wiring, accounts/modules/downloads/scrobbling |

## Native-only features

These aren't in the web app; they come from the Android app (`app/`, `shared/`) and are built natively here:
Last.fm and ListenBrainz scrobbling (`ScrobbleManager.kt` rules: 30 s minimum, 50 % or 240 s),
equalizer, skip silence, local library scanning, playback speed with pitch kept by the engine.

## Not carried over

- The browser extension and its install banner, extension page and update checks: the app is its own bridge.
- Discord user-token gateway (`extension/lib/discord.ts`): replaced by local IPC, by design.
- The web extension's request proxying: the desktop extension (`extension/`) instead hands the
  browser's YouTube cookies and Spotify `sp_dc` to the app once paired, and the app signs its own
  requests (SAPISIDHASH; the web player's TOTP-signed token, as `extension/lib/spotify.ts`).
  Device-code OAuth, Spotify PKCE and a pasted cookie remain under Settings › Account › Advanced Sign-in.
  Pairing: the extension asks the running app (`/pair/request`) and the user allows it in the app;
  the six-digit code (with Copy Code) is the manual way. Keychain writes switch long values over
  atomically, and stale or failed account checks are ignored or retried.
  The browser needn't stay open: the app keeps an exact copy of the browser's Google cookies and
  never rotates or rewrites them (rotating one session from two places reads to Google as a stolen
  cookie and ends it everywhere), so the copy keeps working while the browser is closed.
  Playback never needed the browser (streams resolve without cookies). When the browser reports a
  sign-out, the app asks YouTube / Spotify (read-only) whether its copy still works and signs out
  only if not; an incomplete Google login (third-party cookies only) is never stored.
- `shell/WindowControls.tsx` + `AppShell` drag region → `ui/src/views/title_bar.rs`: frameless window,
  32px drag strip and 44px minimise / maximise / close in the page's colours; native hit areas on
  Windows (snap layouts, Aero Snap), macOS keeps its traffic lights.
- Last.fm scrobbling (not in the web app): `providers/src/scrobble.rs`, with the user's own API key
  and secret in the keychain when the build has none. Scrobbles go under the main artist only
  (`playback::main_artist`).
- `vendor/gpui-pre`: gpui-pre 0.3.16 with vertical sub-pixel glyphs and `paint_quad_unsnapped`
  (see `vendor/README.md`), so the lyrics glide and the gap dots breathe as smoothly as in Chrome.
  `Window::with_unsnapped_offset` and `views/glide.rs` move the lyric lines and words by fractions
  of a pixel (layout snaps every position to whole pixels), and every scrolling list eases a
  mouse wheel's notch over ~180 ms. `SONORA_FPS=1` logs the full-screen player's frame rate; `SONORA_DEV_PLAYER=1` opens it at start (`=pill` only starts playback); `SONORA_SCROBBLE_DRY=1` logs scrobbles
  instead of sending them. Logs also go to `sonora.log` (beside the exe for a dev build).
- Listen Together: needs BitChord's relay server; the settings page says it is not available in this build.

## Not done yet

- Close to tray, start minimised, OS media keys / SMTC.
- Side-by-side pixel comparison with the web app at every route.
- gpui has no element blur, CSS masks or text shadows: am-lyrics' line blur and glow, the
  artwork glow and the full-screen bottom mask are drawn with opacity and shadows instead.
- Lyrics: romanization/translation buttons, Spotify Canvas, music-video theater mode.
- `crates/ui/fonts/` bundles SF Pro Display copied from the web build; check its licence before distributing.

## Building

gpui-kit 0.13 pins `gpui-pre` 0.3.16, which uses `std::mem::DropGuard` and `str::trim_prefix`.
Rust 1.99 still gates both, so `.cargo/config.toml` turns them on for this workspace
(`RUSTC_BOOTSTRAP=1` plus two `-Zcrate-attr=feature(..)` flags). Delete that file on a Rust
release where both are stable.

```
cargo run -p sonora
cargo test --workspace
```
