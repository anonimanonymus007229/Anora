# Writing an Anora extension

An extension is a program. Anora starts it with `--stdio`, writes one JSON
request per line to its stdin and reads one JSON answer per line from its
stdout. Write it in any language. Save it as `name.anp`: the program itself,
optionally behind the 4 bytes `ANP1`.

Requests look like `{"id": 1, "method": "search", "params": {...}}`. Answer
with `{"id": 1, "result": ...}`, or `{"id": 1, "error": {"message": "..."}}`.
Write nothing else to stdout; logs go to stderr.

`crates/ext-internet-archive` is a complete extension to copy from.

## Methods

| Method | Params | Result |
|---|---|---|
| `manifest` | none | `{id, name, version, author, description, badge?, cta_label?, cta_url?, config_label?, config_hint?, default_config_dir?}` |
| `init` | `{data_dir, config_dir}` | the providers list (below) |
| `list_providers` | none | the providers list |
| `set_provider_enabled` | `{provider_id, enabled}` | the providers list |
| `search` | `{provider_id, query, limit}` | a list of tracks |
| `download` | `{provider_id, quality, output_dir, embed_metadata, embed_lyrics, track}` | `{file_path}` |
| `stream` | `{provider_id, track}` | `{url}` (http or https) or `{file_path}` |
| `lyrics` | `{provider_id, title, artist, album, duration_ms}` | `{lrc}`, timed LRC text, or `{}` when it has none |
| `complete_verification` | `{provider_id, grant}` | anything |

A provider is `{id, name, display_name, version, description, enabled,
has_search, has_download, has_stream, has_lyrics, quality_options: [{id,
label, description, kind}]}`. Anora only calls what a provider says it has.

A track is `{id, name, artists, album_name, album_artist, duration_ms,
cover_url, release_date, track_number, isrc, provider_id, explicit, extra}`.
`extra` is yours: Anora gives it back unchanged in `stream` and `download`.

## What Anora does with it

- **Search** fills the extension's own page in the sidebar.
- **Stream**: its songs play when clicked, without being downloaded first.
  Without it, clicking one offers to download it.
- **Download** saves the file into the user's download folder at the quality
  they pick. Anora reads the finished file's tags, so tag it when
  `embed_metadata` is true.
- **Lyrics** are asked for when none of Anora's own lyrics sources have the song.
- **Verification**: answer with the error code `verification_required` and an
  `auth_url` to send the user to a page in their browser; Anora then calls
  `complete_verification` with what they paste back.

Extensions run with the user's own permissions, so publish your source.
Don't make extensions that get files past a service's copy protection.
