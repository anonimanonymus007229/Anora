# Writing an Anora extension

The step-by-step tutorial, with a complete example, is on the website:
`website/extensions.html`. This page is the short reference.

An extension is a program or a script:

| File | Started with |
|---|---|
| `.py` | Python 3: `py -3` on Windows, `python3` elsewhere (then `python`) |
| `.js`, `.mjs`, `.cjs` | Node.js |
| `.anp` | itself; optionally behind the 4 bytes `ANP1` |

Anora starts it with `--stdio`, in its own folder, writes one JSON request
per line to its stdin and reads one JSON answer per line from its stdout.
Requests come one at a time. Requests look like
`{"id": 1, "method": "search", "params": {...}}`. Answer with
`{"id": 1, "result": ...}`, or `{"id": 1, "error": {"message": "..."}}`.
Write nothing else to stdout; logs go to stderr (they end up in `anora.log`).

An example to copy from: `crates/ext-internet-archive`, a Rust source that
searches, plays and downloads.

## Methods

| Method | Params | Result |
|---|---|---|
| `manifest` | none | `{id, name, version, author, description, badge?, cta_label?, cta_url?, config_label?, config_hint?, default_config_dir?, events?}` |
| `init` | `{data_dir, config_dir}` | the providers list |
| `list_providers` | none | the providers list |
| `set_provider_enabled` | `{provider_id, enabled}` | the providers list |
| `search` | `{provider_id, query, limit}` | a list of tracks |
| `stream` | `{provider_id, track}` | `{url}` (http or https) or `{file_path}` |
| `download` | `{provider_id, quality, output_dir, embed_metadata, embed_lyrics, track}` | `{file_path}` |
| `lyrics` | `{provider_id, title, artist, album, duration_ms}` | `{lrc}`, timed LRC text, or `{}` when it has none |
| `playlists` | `{provider_id}` | a list of `{id, name, description, cover_url, track_count}` |
| `playlist_tracks` | `{provider_id, playlist_id}` | a list of tracks |
| `action` | `{provider_id, action_id, track}` (an Anora song) | `{message?, open_url?}` |
| `event` | `{type, track}` (an Anora song) | anything; ignored |
| `complete_verification` | `{provider_id, grant}` | anything |

A provider is `{id, name, display_name, version, description, enabled,
error_message?, has_search, has_download, has_stream, has_lyrics,
has_playlists, actions: [{id, label}], quality_options: [{id, label,
description, kind}]}`. Anora only calls what a provider says it has.

A track is `{id, name, artists, album_name, album_artist, duration_ms,
cover_url, release_date, track_number, isrc, provider_id, explicit, extra}`.
`extra` is yours: Anora gives it back unchanged in `stream` and `download`.

An Anora song (in `action` and `event`) is `{video_id, title, artist, album,
duration_ms, file_path}`.

`events` in the manifest lists the player events the extension wants:
`track_started`, `track_paused`, `track_resumed`, `track_finished`,
`track_liked`. They're sent off the UI thread; a slow answer delays nothing.

## What Anora does with it

- **Search** fills the extension's own page in the sidebar.
- **Stream**: its songs play when clicked, without being downloaded first.
  Without it, clicking one offers to download it. Providers that both search
  and stream are also asked for songs YouTube won't play (age-restricted
  ones): Anora searches each for the same title, artist and length.
- **Download** saves the file into the user's download folder at the quality
  they pick. Anora reads the finished file's tags, so tag it when
  `embed_metadata` is true.
- **Lyrics** are asked for when none of Anora's own lyrics sources have the song.
- **Playlists** add a Playlists tab to the extension's page; any one can be
  saved as an Anora playlist. Its songs play through `stream` later too.
- **Actions** become items in every song's menu, labelled "Provider: Label".
  Anora shows the `message` and opens `open_url` (http or https only).
- **Verification**: answer with the error code `verification_required` and an
  `auth_url` to send the user to a page in their browser; Anora then calls
  `complete_verification` with what they paste back.

Extensions run with the user's own permissions, so publish your source.
Don't make extensions that get files past a service's copy protection.
