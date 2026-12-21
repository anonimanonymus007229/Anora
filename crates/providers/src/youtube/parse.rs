//! InnerTube (WEB_REMIX) responses → the browse model. A port of
//! `web/app/src/data/music/mappers.ts`, written against the real captures in
//! `fixtures/innertube`. Parsing is lenient: an odd renderer costs that
//! renderer, never the page.

use model::*;
use serde_json::Value;

// ---- JSON helpers ----------------------------------------------------------------------

pub(crate) fn at<'a>(v: &'a Value, pointer: &str) -> &'a Value {
    v.pointer(pointer).unwrap_or(&Value::Null)
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// `{runs: [...]}` or `{simpleText}` as plain text.
pub(crate) fn text(v: &Value) -> String {
    if let Some(s) = v.get("simpleText").and_then(Value::as_str) {
        return s.to_string();
    }
    arr(&v["runs"]).iter().filter_map(|r| r["text"].as_str()).collect()
}

fn runs(v: &Value) -> &[Value] {
    arr(&v["runs"])
}

/// The largest thumbnail anywhere under `v`.
pub(crate) fn thumbnail(v: &Value) -> Option<String> {
    for path in [
        "/musicThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails",
        "/croppedSquareThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnails",
        "/thumbnail/thumbnails",
    ] {
        if let Some(last) = v.pointer(path).and_then(Value::as_array).and_then(|a| a.last()) {
            if let Some(url) = last["url"].as_str() {
                return Some(normalise_url(url));
            }
        }
    }
    None
}

fn normalise_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("//") { format!("https:{rest}") } else { url.to_string() }
}

fn page_type(endpoint: &Value) -> &str {
    at(endpoint, "/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .as_str()
        .unwrap_or("")
}

fn browse_id(endpoint: &Value) -> Option<String> {
    at(endpoint, "/browseEndpoint/browseId").as_str().map(String::from)
}

fn browse_link(endpoint: &Value) -> Option<BrowseLink> {
    Some(BrowseLink {
        browse_id: browse_id(endpoint)?,
        params: at(endpoint, "/browseEndpoint/params").as_str().map(String::from),
    })
}

fn is_explicit(item: &Value) -> bool {
    arr(&item["badges"]).iter().chain(arr(&item["subtitleBadges"])).any(|b| {
        at(b, "/musicInlineBadgeRenderer/icon/iconType").as_str() == Some("MUSIC_EXPLICIT_BADGE")
    })
}

const KIND_WORDS: [(&str, ItemKind); 12] = [
    ("Song", ItemKind::Song),
    ("Video", ItemKind::Video),
    ("Album", ItemKind::Album),
    ("Single", ItemKind::Album),
    ("EP", ItemKind::Album),
    ("Playlist", ItemKind::Playlist),
    ("Artist", ItemKind::Artist),
    ("Episode", ItemKind::Episode),
    ("Podcast", ItemKind::Podcast),
    ("Profile", ItemKind::Artist),
    ("Audiobook", ItemKind::Album),
    ("Station", ItemKind::Playlist),
];

fn kind_word(s: &str) -> Option<ItemKind> {
    KIND_WORDS.iter().find(|(w, _)| *w == s).map(|(_, k)| *k)
}

fn looks_like_duration(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    (2..=3).contains(&parts.len()) && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// What a subtitle line says, run by run: artists (linked or not), album, duration, the kind word.
#[derive(Default)]
struct Byline {
    kind: Option<ItemKind>,
    artists: Vec<ArtistRef>,
    album: Option<AlbumRef>,
    duration: Option<u32>,
}

fn byline(runs: &[Value]) -> Byline {
    let mut out = Byline::default();
    // Split on " • " separators into groups; each group is one field.
    let mut groups: Vec<Vec<&Value>> = vec![Vec::new()];
    for r in runs {
        let t = r["text"].as_str().unwrap_or("");
        if t == " • " || t == " · " {
            groups.push(Vec::new());
        } else {
            groups.last_mut().unwrap().push(r);
        }
    }
    for (gi, group) in groups.iter().enumerate() {
        let joined: String = group.iter().filter_map(|r| r["text"].as_str()).collect();
        if gi == 0 && group.len() == 1 && group[0].get("navigationEndpoint").is_none() {
            if let Some(kind) = kind_word(joined.trim()) {
                out.kind = Some(kind);
                continue;
            }
        }
        if looks_like_duration(joined.trim()) {
            out.duration = parse_duration(joined.trim());
            continue;
        }
        let mut linked = false;
        for r in group {
            let ep = &r["navigationEndpoint"];
            match page_type(ep) {
                "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" => {
                    linked = true;
                    out.artists.push(ArtistRef { name: r["text"].as_str().unwrap_or("").into(), id: browse_id(ep) });
                }
                "MUSIC_PAGE_TYPE_ALBUM" => {
                    linked = true;
                    out.album = Some(AlbumRef { name: r["text"].as_str().unwrap_or("").into(), id: browse_id(ep) });
                }
                _ => {}
            }
        }
        // The first unlinked group after the kind is the artist ("Arijit Singh, Pritam").
        if !linked && out.artists.is_empty() && !joined.trim().is_empty() && !joined.chars().all(|c| c.is_ascii_digit()) && !joined.contains("views") && !joined.contains("plays") {
            for name in joined.split([',', '&']).map(str::trim).filter(|s| !s.is_empty()) {
                out.artists.push(ArtistRef { name: name.into(), id: None });
            }
        }
    }
    out
}

fn kind_from_page(pt: &str) -> Option<ItemKind> {
    Some(match pt {
        "MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK" => ItemKind::Album,
        "MUSIC_PAGE_TYPE_PLAYLIST" => ItemKind::Playlist,
        "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" | "MUSIC_PAGE_TYPE_LIBRARY_ARTIST" => ItemKind::Artist,
        "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE" => ItemKind::Podcast,
        "MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE" => ItemKind::Episode,
        _ => return None,
    })
}

fn video_kind(endpoint: &Value) -> ItemKind {
    match at(endpoint, "/watchEndpoint/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType").as_str() {
        Some("MUSIC_VIDEO_TYPE_OMV" | "MUSIC_VIDEO_TYPE_UGC" | "MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC") => ItemKind::Video,
        Some("MUSIC_VIDEO_TYPE_PODCAST_EPISODE") => ItemKind::Episode,
        _ => ItemKind::Song,
    }
}

// ---- Items ----------------------------------------------------------------------------

/// `musicResponsiveListItemRenderer`: a row in a shelf or a search result.
pub fn responsive_item(v: &Value) -> Option<MusicItem> {
    let r = v.get("musicResponsiveListItemRenderer").unwrap_or(v);
    let cols = arr(&r["flexColumns"]);
    let col = |i: usize| at(cols.get(i).unwrap_or(&Value::Null), "/musicResponsiveListItemFlexColumnRenderer/text");
    let title_runs = runs(col(0));
    let title = text(col(0));
    if title.is_empty() {
        return None;
    }
    let mut sub_runs: Vec<Value> = runs(col(1)).to_vec();
    // Some layouts put the album in a third column.
    if let Some(third) = cols.get(2) {
        let t = at(third, "/musicResponsiveListItemFlexColumnRenderer/text");
        if runs(t).iter().any(|r| page_type(&r["navigationEndpoint"]) == "MUSIC_PAGE_TYPE_ALBUM") {
            sub_runs.push(serde_json::json!({"text": " • "}));
            sub_runs.extend(runs(t).iter().cloned());
        }
    }
    let by = byline(&sub_runs);
    let item_ep = &r["navigationEndpoint"];
    let title_ep = title_runs.first().map(|r| &r["navigationEndpoint"]).unwrap_or(&Value::Null);
    let video_id = at(r, "/playlistItemData/videoId")
        .as_str()
        .or_else(|| at(title_ep, "/watchEndpoint/videoId").as_str())
        .or_else(|| at(item_ep, "/watchEndpoint/videoId").as_str())
        .map(String::from);

    let (kind, id) = if let Some(vid) = video_id {
        let kind = by.kind.filter(|k| matches!(k, ItemKind::Song | ItemKind::Video | ItemKind::Episode)).unwrap_or_else(|| video_kind(title_ep));
        (kind, vid)
    } else if let Some(bid) = browse_id(item_ep).or_else(|| browse_id(title_ep)) {
        let pt = if page_type(item_ep).is_empty() { page_type(title_ep) } else { page_type(item_ep) };
        (kind_from_page(pt).or(by.kind).unwrap_or(ItemKind::Unknown), bid)
    } else {
        return None;
    };

    let duration = at(r, "/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text")
        .pipe(text)
        .pipe(|t| parse_duration(&t))
        .or(by.duration);
    let thumb = thumbnail(&r["thumbnail"]);
    let wide = thumb.as_deref().map(|u| u.contains("i.ytimg.com")).unwrap_or(false) && kind == ItemKind::Video;
    Some(MusicItem {
        kind,
        id,
        title,
        subtitle: text(&serde_json::json!({ "runs": sub_runs })),
        artists: if kind == ItemKind::Artist { Vec::new() } else { by.artists },
        album: by.album,
        thumbnail: thumb,
        wide,
        duration_sec: duration,
        explicit: is_explicit(r),
    })
}

/// `musicTwoRowItemRenderer`: a card in a carousel or grid.
pub fn two_row_item(v: &Value) -> Option<MusicItem> {
    let r = v.get("musicTwoRowItemRenderer").unwrap_or(v);
    let title = text(&r["title"]);
    if title.is_empty() {
        return None;
    }
    let ep = &r["navigationEndpoint"];
    let sub = runs(&r["subtitle"]);
    let by = byline(sub);
    let wide = r["aspectRatio"].as_str() == Some("MUSIC_TWO_ROW_ITEM_THUMBNAIL_ASPECT_RATIO_RECTANGLE_16_9");
    let (kind, id) = if let Some(vid) = at(ep, "/watchEndpoint/videoId").as_str() {
        (if wide { ItemKind::Video } else { video_kind(ep) }, vid.to_string())
    } else if let Some(bid) = browse_id(ep) {
        (kind_from_page(page_type(ep)).or(by.kind).unwrap_or(ItemKind::Unknown), bid)
    } else if let Some(pid) = at(ep, "/watchPlaylistEndpoint/playlistId").as_str() {
        (ItemKind::Playlist, format!("VL{pid}"))
    } else {
        return None;
    };
    Some(MusicItem {
        kind,
        id,
        title,
        subtitle: text(&r["subtitle"]),
        artists: if kind == ItemKind::Artist { Vec::new() } else { by.artists },
        album: by.album,
        thumbnail: thumbnail(&r["thumbnailRenderer"]),
        wide,
        duration_sec: by.duration,
        explicit: is_explicit(r),
    })
}

/// Any item renderer.
pub fn item(v: &Value) -> Option<MusicItem> {
    if v.get("musicTwoRowItemRenderer").is_some() {
        two_row_item(v)
    } else if v.get("musicResponsiveListItemRenderer").is_some() {
        responsive_item(v)
    } else if v.get("musicMultiRowListItemRenderer").is_some() {
        let r = &v["musicMultiRowListItemRenderer"];
        let vid = at(r, "/onTap/watchEndpoint/videoId").as_str()?;
        Some(MusicItem {
            kind: ItemKind::Episode,
            id: vid.into(),
            title: text(&r["title"]),
            subtitle: text(&r["subtitle"]),
            artists: Vec::new(),
            album: None,
            thumbnail: thumbnail(&r["thumbnail"]),
            wide: false,
            duration_sec: None,
            explicit: false,
        })
    } else {
        None
    }
}

pub fn track_from_item(item: &MusicItem) -> Option<Track> {
    item.as_track()
}

/// A list row as a track (album, playlist, top songs); album rows carry the track number and plays.
pub fn track_row(v: &Value, album_art: Option<&str>, album: Option<&AlbumRef>) -> Option<Track> {
    let r = v.get("musicResponsiveListItemRenderer")?;
    let it = responsive_item(v)?;
    if !matches!(it.kind, ItemKind::Song | ItemKind::Video | ItemKind::Episode) {
        return None;
    }
    let cols = arr(&r["flexColumns"]);
    let plays = cols.iter().skip(1).map(|c| text(at(c, "/musicResponsiveListItemFlexColumnRenderer/text"))).find(|t| t.ends_with("plays"));
    let unavailable = r["musicItemRendererDisplayPolicy"].as_str() == Some("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
    Some(Track {
        video_id: it.id,
        title: it.title,
        artists: it.artists,
        album: it.album.or_else(|| album.cloned()),
        duration_sec: it.duration_sec,
        explicit: it.explicit,
        thumbnail: it.thumbnail.or_else(|| album_art.map(String::from)),
        index: text(at(r, "/index")).trim().parse().ok(),
        plays,
        unavailable: unavailable.then_some(Unavailable::Greyed),
        local_path: None,
        video: matches!(it.kind, ItemKind::Song | ItemKind::Video).then_some(it.kind == ItemKind::Video),
    })
}

// ---- Shelves --------------------------------------------------------------------------

fn layout_for(items: &[MusicItem], list: bool) -> ShelfLayout {
    if list {
        return ShelfLayout::Tracks;
    }
    if items.iter().all(|i| i.kind == ItemKind::Artist) && !items.is_empty() {
        ShelfLayout::Circle
    } else if items.iter().any(|i| i.wide) {
        ShelfLayout::Video
    } else {
        ShelfLayout::Square
    }
}

pub fn shelf(v: &Value) -> Option<Shelf> {
    if let Some(c) = v.get("musicCarouselShelfRenderer") {
        let h = at(c, "/header/musicCarouselShelfBasicHeaderRenderer");
        let items: Vec<MusicItem> = arr(&c["contents"]).iter().filter_map(item).collect();
        if items.is_empty() {
            return None;
        }
        let list = arr(&c["contents"]).first().map(|x| x.get("musicResponsiveListItemRenderer").is_some()).unwrap_or(false);
        let strapline = text(&h["strapline"]);
        return Some(Shelf {
            title: text(&h["title"]),
            strapline: (!strapline.is_empty()).then_some(strapline),
            layout: layout_for(&items, list),
            see_all: browse_link(at(h, "/moreContentButton/buttonRenderer/navigationEndpoint"))
                .or_else(|| browse_link(at(h, "/title/runs/0/navigationEndpoint"))),
            items,
        });
    }
    if let Some(s) = v.get("musicShelfRenderer") {
        let items: Vec<MusicItem> = arr(&s["contents"]).iter().filter_map(item).collect();
        if items.is_empty() {
            return None;
        }
        return Some(Shelf {
            title: text(&s["title"]),
            strapline: None,
            layout: ShelfLayout::Tracks,
            see_all: browse_link(&s["bottomEndpoint"]),
            items,
        });
    }
    if let Some(g) = v.get("gridRenderer") {
        let items: Vec<MusicItem> = arr(&g["items"]).iter().filter_map(item).collect();
        if items.is_empty() {
            return None;
        }
        return Some(Shelf {
            title: text(at(g, "/header/gridHeaderRenderer/title")),
            strapline: None,
            layout: layout_for(&items, false),
            see_all: None,
            items,
        });
    }
    None
}

fn section_list(v: &Value) -> &[Value] {
    for path in [
        "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents",
        "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents",
        "/contents/sectionListRenderer/contents",
        "/continuationContents/sectionListContinuation/contents",
    ] {
        if let Some(a) = v.pointer(path).and_then(Value::as_array) {
            return a;
        }
    }
    &[]
}

/// The continuation token for more home shelves.
pub fn home_continuation(v: &Value) -> Option<String> {
    for path in [
        "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/continuations/0/nextContinuationData/continuation",
        "/continuationContents/sectionListContinuation/continuations/0/nextContinuationData/continuation",
    ] {
        if let Some(t) = v.pointer(path).and_then(Value::as_str) {
            return Some(t.into());
        }
    }
    None
}

pub fn home(v: &Value) -> HomePage {
    HomePage { shelves: section_list(v).iter().filter_map(shelf).collect() }
}

pub fn browse_page(v: &Value) -> BrowsePage {
    let mut page = BrowsePage {
        title: text(at(v, "/header/musicHeaderRenderer/title")),
        ..Default::default()
    };
    if page.title.is_empty() {
        page.title = text(at(v, "/header/musicImmersiveHeaderRenderer/title"));
    }
    for s in section_list(v) {
        if let Some(g) = s.get("gridRenderer") {
            page.grid.extend(arr(&g["items"]).iter().filter_map(item));
            continue;
        }
        if let Some(ms) = s.get("musicShelfRenderer") {
            page.tracks.extend(arr(&ms["contents"]).iter().filter_map(|r| track_row(r, None, None)));
            continue;
        }
        if let Some(sh) = shelf(s) {
            page.shelves.push(sh);
        }
    }
    // Library pages are a single grid in an itemSectionRenderer.
    for s in section_list(v) {
        for inner in arr(at(s, "/itemSectionRenderer/contents")) {
            if let Some(g) = inner.get("gridRenderer") {
                page.grid.extend(arr(&g["items"]).iter().filter_map(item));
            }
            if let Some(ms) = inner.get("musicShelfRenderer") {
                page.tracks.extend(arr(&ms["contents"]).iter().filter_map(|r| track_row(r, None, None)));
            }
        }
    }
    page
}

pub fn categories(v: &Value) -> Vec<CategoryGroup> {
    section_list(v)
        .iter()
        .filter_map(|s| {
            let g = s.get("gridRenderer")?;
            let categories: Vec<Category> = arr(&g["items"])
                .iter()
                .filter_map(|i| {
                    let b = i.get("musicNavigationButtonRenderer")?;
                    Some(Category {
                        title: text(&b["buttonText"]),
                        color: (at(b, "/solid/leftStripeColor").as_u64().unwrap_or(0xFF888888) & 0xFF_FFFF) as u32,
                        link: browse_link(&b["clickCommand"])?,
                    })
                })
                .collect();
            (!categories.is_empty()).then(|| CategoryGroup { title: text(at(g, "/header/gridHeaderRenderer/title")), categories })
        })
        .collect()
}

// ---- Search ---------------------------------------------------------------------------

pub fn search(v: &Value) -> SearchResults {
    let sections = at(v, "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents");
    let mut out = SearchResults::default();
    let push = |it: MusicItem, out: &mut SearchResults| match it.kind {
        ItemKind::Song => out.songs.push(it),
        ItemKind::Video | ItemKind::Episode => out.videos.push(it),
        ItemKind::Album => out.albums.push(it),
        ItemKind::Artist => out.artists.push(it),
        ItemKind::Playlist | ItemKind::Podcast => out.playlists.push(it),
        _ => {}
    };
    for s in arr(sections) {
        if let Some(card) = s.get("musicCardShelfRenderer") {
            let ep = at(card, "/title/runs/0/navigationEndpoint");
            let by = byline(runs(&card["subtitle"]));
            let (kind, id) = if let Some(vid) = at(ep, "/watchEndpoint/videoId").as_str() {
                (by.kind.unwrap_or(ItemKind::Song), vid.to_string())
            } else if let Some(bid) = browse_id(ep) {
                (kind_from_page(page_type(ep)).or(by.kind).unwrap_or(ItemKind::Unknown), bid)
            } else {
                continue;
            };
            out.top.push(MusicItem {
                kind,
                id,
                title: text(&card["title"]),
                subtitle: text(&card["subtitle"]),
                artists: if kind == ItemKind::Artist { Vec::new() } else { by.artists },
                album: by.album,
                thumbnail: thumbnail(&card["thumbnail"]),
                wide: false,
                duration_sec: by.duration,
                explicit: is_explicit(card),
            });
            for c in arr(&card["contents"]) {
                if let Some(it) = item(c) {
                    push(it, &mut out);
                }
            }
            continue;
        }
        if let Some(ms) = s.get("musicShelfRenderer") {
            let title = text(&ms["title"]);
            for c in arr(&ms["contents"]) {
                if let Some(mut it) = item(c) {
                    // A filtered search omits the kind word; the shelf names it.
                    if it.kind == ItemKind::Unknown || title == "Songs" {
                        it.kind = match title.as_str() {
                            "Songs" if it.kind == ItemKind::Unknown || it.kind == ItemKind::Song => ItemKind::Song,
                            "Videos" => ItemKind::Video,
                            "Albums" => ItemKind::Album,
                            "Artists" => ItemKind::Artist,
                            _ => it.kind,
                        };
                    }
                    push(it, &mut out);
                }
            }
            continue;
        }
        for c in arr(at(s, "/itemSectionRenderer/contents")) {
            if let Some(it) = item(c) {
                push(it, &mut out);
            }
        }
    }
    // Apple's "Top Results": the card, then the first of each kind.
    for list in [&out.songs, &out.albums, &out.artists, &out.playlists] {
        if let Some(first) = list.first() {
            if out.top.len() < 6 && !out.top.iter().any(|t| t.id == first.id) {
                out.top.push(first.clone());
            }
        }
    }
    out
}

/// Plain YouTube's search (www.youtube.com, WEB client): every video,
/// including music YouTube Music doesn't carry (leaks, live sets, covers).
pub fn youtube_videos(v: &Value) -> Vec<MusicItem> {
    let sections = at(v, "/contents/twoColumnSearchResultsRenderer/primaryContents/sectionListRenderer/contents");
    arr(sections)
        .iter()
        .flat_map(|s| arr(at(s, "/itemSectionRenderer/contents")))
        .filter_map(|c| c.get("videoRenderer"))
        .filter_map(|r| {
            let id = r["videoId"].as_str()?.to_string();
            let channel = runs(&r["ownerText"]).first().map(|c| ArtistRef { name: c["text"].as_str().unwrap_or_default().to_string(), id: browse_id(&c["navigationEndpoint"]) });
            Some(MusicItem {
                kind: ItemKind::Video,
                id,
                title: text(&r["title"]),
                subtitle: text(&r["ownerText"]),
                artists: channel.into_iter().collect(),
                album: None,
                thumbnail: thumbnail(&r["thumbnail"]),
                wide: true,
                duration_sec: parse_duration(&text(&r["lengthText"])),
                explicit: false,
            })
        })
        .collect()
}

pub fn suggestions(v: &Value) -> Suggestions {
    let mut out = Suggestions::default();
    for section in arr(&v["contents"]) {
        for c in arr(at(section, "/searchSuggestionsSectionRenderer/contents")) {
            if let Some(s) = c.get("searchSuggestionRenderer") {
                let rs = runs(&s["suggestion"]);
                let typed: String = rs.iter().filter(|r| r["bold"].as_bool() == Some(true)).filter_map(|r| r["text"].as_str()).collect();
                let rest: String = rs.iter().filter(|r| r["bold"].as_bool() != Some(true)).filter_map(|r| r["text"].as_str()).collect();
                let text = at(s, "/navigationEndpoint/searchEndpoint/query").as_str().map(String::from).unwrap_or_else(|| format!("{typed}{rest}"));
                out.queries.push(QuerySuggestion { text, typed, rest });
            } else if let Some(it) = item(c) {
                out.items.push(it);
            }
        }
    }
    out
}

// ---- Album, playlist, artist ----------------------------------------------------------

fn responsive_header(v: &Value) -> Option<&Value> {
    let first = at(v, "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0");
    first
        .get("musicResponsiveHeaderRenderer")
        .or_else(|| first.pointer("/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer"))
        .or_else(|| v.pointer("/header/musicDetailHeaderRenderer"))
}

fn header_info(h: &Value) -> HeaderInfo {
    let mut artists: Vec<ArtistRef> = runs(&h["straplineTextOne"])
        .iter()
        .filter(|r| r["text"].as_str().map(|t| t.trim() != "&" && t.trim() != ",").unwrap_or(false))
        .map(|r| ArtistRef { name: r["text"].as_str().unwrap_or("").trim().into(), id: browse_id(&r["navigationEndpoint"]) })
        .filter(|a| !a.name.is_empty())
        .collect();
    if artists.is_empty() {
        artists = byline(runs(&h["subtitle"])).artists;
    }
    let description = text(at(h, "/description/musicDescriptionShelfRenderer/description"));
    let library = arr(&h["buttons"]).iter().find_map(|b| {
        let t = b.get("toggleButtonRenderer")?;
        let pid = at(t, "/defaultServiceEndpoint/likeEndpoint/target/playlistId").as_str()?;
        Some(LibraryToggle { playlist_id: pid.into(), saved: t["isToggled"].as_bool().unwrap_or(false) })
    });
    HeaderInfo {
        title: text(&h["title"]),
        subtitle: text(&h["subtitle"]),
        meta: text(&h["secondSubtitle"]),
        description: (!description.is_empty()).then_some(description),
        thumbnail: thumbnail(&h["thumbnail"]),
        artists,
        explicit: is_explicit(h),
        library,
    }
}

pub fn album(id: &str, v: &Value) -> AlbumPage {
    let header = responsive_header(v).map(header_info).unwrap_or_default();
    let album_ref = AlbumRef { name: header.title.clone(), id: Some(id.to_string()) };
    let mut tracks = Vec::new();
    let mut more = Vec::new();
    for s in section_list(v) {
        if let Some(ms) = s.get("musicShelfRenderer") {
            tracks.extend(arr(&ms["contents"]).iter().filter_map(|r| track_row(r, header.thumbnail.as_deref(), Some(&album_ref))));
        } else if let Some(sh) = shelf(s) {
            more.push(sh);
        }
    }
    // Album rows name no artist; the album's artist stands in.
    for t in &mut tracks {
        if t.artists.is_empty() {
            t.artists = header.artists.clone();
        }
    }
    let playlist_id = at(v, "/microformat/microformatDataRenderer/urlCanonical")
        .as_str()
        .and_then(|u| u.split("list=").nth(1))
        .map(|s| s.split('&').next().unwrap_or(s).to_string())
        .or_else(|| {
            tracks.first().and(
                arr(at(section_list(v).first().unwrap_or(&Value::Null), "/musicShelfRenderer/contents"))
                    .first()
                    .and_then(|r| at(r, "/musicResponsiveListItemRenderer/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/watchEndpoint/playlistId").as_str())
                    .map(String::from),
            )
        });
    AlbumPage { id: id.into(), header, tracks, playlist_id, more }
}

/// A playlist's rows, and the continuation token for the next hundred.
pub fn playlist(id: &str, v: &Value) -> (PlaylistPage, Option<String>) {
    let header = responsive_header(v).map(header_info).unwrap_or_default();
    let mut tracks = Vec::new();
    let mut continuation = None;
    for s in section_list(v) {
        let shelf = s.get("musicPlaylistShelfRenderer").or_else(|| s.get("musicShelfRenderer"));
        if let Some(ps) = shelf {
            for r in arr(&ps["contents"]) {
                if let Some(t) = track_row(r, None, None) {
                    tracks.push(t);
                } else if let Some(tok) = continuation_token(r) {
                    continuation = Some(tok);
                }
            }
            if continuation.is_none() {
                continuation = at(ps, "/continuations/0/nextContinuationData/continuation").as_str().map(String::from);
            }
        }
    }
    (PlaylistPage { id: id.into(), header, tracks }, continuation)
}

fn continuation_token(v: &Value) -> Option<String> {
    at(v, "/continuationItemRenderer/continuationEndpoint/continuationCommand/token").as_str().map(String::from)
}

/// The next page of a playlist: rows and the token after them.
pub fn playlist_continuation(v: &Value) -> (Vec<Track>, Option<String>) {
    let items = arr(at(v, "/onResponseReceivedActions/0/appendContinuationItemsAction/continuationItems"));
    let items = if items.is_empty() { arr(at(v, "/continuationContents/musicPlaylistShelfContinuation/contents")) } else { items };
    let mut tracks = Vec::new();
    let mut next = None;
    for r in items {
        if let Some(t) = track_row(r, None, None) {
            tracks.push(t);
        } else if let Some(tok) = continuation_token(r) {
            next = Some(tok);
        }
    }
    (tracks, next)
}

pub fn artist(id: &str, v: &Value) -> ArtistPage {
    let h = v.pointer("/header/musicImmersiveHeaderRenderer").or_else(|| v.pointer("/header/musicVisualHeaderRenderer")).unwrap_or(&Value::Null);
    let mut page = ArtistPage {
        id: id.into(),
        name: text(&h["title"]),
        description: None,
        hero_image: thumbnail(&h["thumbnail"]).or_else(|| thumbnail(&h["foregroundThumbnail"])),
        audience: {
            let a = text(&h["monthlyListenerCount"]);
            if a.is_empty() {
                let s = text(at(h, "/subscriptionButton/subscribeButtonRenderer/subscriberCountText"));
                (!s.is_empty()).then(|| format!("{s} subscribers"))
            } else {
                Some(a)
            }
        },
        top_songs: Vec::new(),
        top_songs_see_all: None,
        shelves: Vec::new(),
    };
    let desc = text(&h["description"]);
    page.description = (!desc.is_empty()).then_some(desc);
    for s in section_list(v) {
        if let Some(ms) = s.get("musicShelfRenderer") {
            if page.top_songs.is_empty() {
                page.top_songs = arr(&ms["contents"]).iter().filter_map(|r| track_row(r, None, None)).collect();
                page.top_songs_see_all = browse_link(&ms["bottomEndpoint"]);
                continue;
            }
        }
        if let Some(d) = s.get("musicDescriptionShelfRenderer") {
            if page.description.is_none() {
                let t = text(&d["description"]);
                page.description = (!t.is_empty()).then_some(t);
            }
            continue;
        }
        if let Some(sh) = shelf(s) {
            page.shelves.push(sh);
        }
    }
    page
}

// ---- Watch next: radio and lyrics -----------------------------------------------------

fn watch_tabs(v: &Value) -> &[Value] {
    arr(at(v, "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs"))
}

pub fn panel_track(v: &Value) -> Option<Track> {
    let r = v.get("playlistPanelVideoRenderer").or_else(|| v.pointer("/playlistPanelVideoWrapperRenderer/primaryRenderer/playlistPanelVideoRenderer"))?;
    let vid = r["videoId"].as_str().or_else(|| at(r, "/navigationEndpoint/watchEndpoint/videoId").as_str())?;
    let by = byline(runs(&r["longBylineText"]));
    let video = match at(r, "/navigationEndpoint/watchEndpoint/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType").as_str() {
        Some("MUSIC_VIDEO_TYPE_OMV" | "MUSIC_VIDEO_TYPE_UGC" | "MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC") => Some(true),
        Some("MUSIC_VIDEO_TYPE_ATV") => Some(false),
        _ => None,
    };
    Some(Track {
        video_id: vid.into(),
        title: text(&r["title"]),
        artists: if by.artists.is_empty() { vec![ArtistRef { name: text(&r["shortBylineText"]), id: None }] } else { by.artists },
        album: by.album,
        duration_sec: parse_duration(&text(&r["lengthText"])),
        explicit: is_explicit(r),
        thumbnail: thumbnail(r),
        index: None,
        plays: None,
        unavailable: None,
        local_path: None,
        video,
    })
}

/// The radio's tracks, and whether the seed is a video (music-video stations stay video).
pub fn radio(v: &Value) -> Vec<Track> {
    let contents = watch_tabs(v)
        .first()
        .map(|t| arr(at(t, "/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents")))
        .unwrap_or(&[]);
    contents.iter().filter_map(panel_track).collect()
}

/// The lyrics tab's browse id (MPLYt…), when the song has lyrics.
pub fn lyrics_browse_id(v: &Value) -> Option<String> {
    watch_tabs(v).iter().find_map(|t| {
        let ep = at(t, "/tabRenderer/endpoint");
        (page_type(ep) == "MUSIC_PAGE_TYPE_TRACK_LYRICS").then(|| browse_id(ep)).flatten()
    })
}

/// The related tab's browse id (MPTRt…).
pub fn related_browse_id(v: &Value) -> Option<String> {
    watch_tabs(v).iter().find_map(|t| {
        let ep = at(t, "/tabRenderer/endpoint");
        (page_type(ep) == "MUSIC_PAGE_TYPE_TRACK_RELATED").then(|| browse_id(ep)).flatten()
    })
}

/// Plain lyrics from the lyrics tab, with the source line ("Source: Musixmatch").
pub fn lyrics(v: &Value) -> Option<(String, Option<String>)> {
    for s in section_list(v) {
        if let Some(d) = s.get("musicDescriptionShelfRenderer") {
            let body = text(&d["description"]);
            if !body.is_empty() {
                let footer = text(&d["footer"]);
                return Some((body, (!footer.is_empty()).then_some(footer)));
            }
        }
    }
    None
}

trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl<T> Pipe for T {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> Value {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/innertube").join(name);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn album_page() {
        let page = album("MPREb_x", &fixture("browse-album.json"));
        assert_eq!(page.header.title, "OK Computer");
        assert_eq!(page.header.subtitle, "Album • 1997");
        assert_eq!(page.header.artists[0].name, "Radiohead");
        assert!(page.header.thumbnail.as_deref().unwrap().contains("w544"));
        assert!(page.tracks.len() >= 10, "{} tracks", page.tracks.len());
        let first = &page.tracks[0];
        assert_eq!(first.title, "Airbag");
        assert_eq!(first.index, Some(1));
        assert_eq!(first.duration_sec, Some(288));
        assert_eq!(first.artists[0].name, "Radiohead");
        assert_eq!(first.plays.as_deref(), Some("19M plays"));
        assert_eq!(page.more.len(), 2);
        assert!(page.playlist_id.as_deref().unwrap_or("").starts_with("OLAK5uy"));
    }

    #[test]
    fn search_all() {
        let r = search(&fixture("search-all.json"));
        assert_eq!(r.top[0].title, "Radiohead");
        assert_eq!(r.top[0].kind, ItemKind::Artist);
        assert!(r.songs.iter().any(|s| s.title == "Karma Police"));
        let song = r.songs.iter().find(|s| s.title == "Karma Police").unwrap();
        assert_eq!(song.artists[0].name, "Radiohead");
        assert!(r.albums.iter().any(|a| a.title == "Instrumental Renditions Of Radiohead"));
    }

    #[test]
    fn search_songs_filtered() {
        let r = search(&fixture("search-songs.json"));
        let first = &r.songs[0];
        assert_eq!(first.title, "Let Down");
        assert_eq!(first.id, "ZVgHPSyEIqk");
        assert_eq!(first.duration_sec, Some(300));
        assert_eq!(first.album.as_ref().unwrap().name, "OK Computer OKNOTOK 1997 2017");
    }

    #[test]
    fn home_shelves() {
        let h = home(&fixture("browse-home.json"));
        assert!(h.shelves.len() >= 2);
        assert_eq!(h.shelves[0].title, "Brb, Being Nostalgic!");
        assert_eq!(h.shelves[0].strapline.as_deref(), Some("THROWBACK TO THE OG ERAS OF MUSIC"));
        assert_eq!(h.shelves[0].items[0].kind, ItemKind::Playlist);
        assert!(home_continuation(&fixture("browse-home.json")).is_some());
    }

    #[test]
    fn artist_page() {
        let a = artist("UCr", &fixture("browse-artist.json"));
        assert_eq!(a.name, "Radiohead");
        assert_eq!(a.audience.as_deref(), Some("206M monthly audience"));
        assert!(!a.top_songs.is_empty());
        assert!(a.top_songs_see_all.is_some());
        assert!(a.shelves.iter().any(|s| s.title == "Albums"));
        assert!(a.shelves.iter().any(|s| s.title == "Fans might also like" && s.layout == ShelfLayout::Circle));
    }

    #[test]
    fn radio_and_lyrics_tab() {
        let v = fixture("next-radio.json");
        let r = radio(&v);
        assert!(r.len() > 10);
        assert_eq!(r[1].title, "Everything In Its Right Place");
        assert_eq!(r[1].album.as_ref().unwrap().name, "Kid A");
        assert_eq!(r[1].duration_sec, Some(252));
        assert_eq!(lyrics_browse_id(&v).as_deref(), Some("MPLYt_DyYPOfs7HPD-4"));
    }

    #[test]
    fn playlist_rows() {
        let (p, _) = playlist("VLx", &fixture("browse-playlist.json"));
        assert!(!p.header.title.is_empty());
        assert!(p.tracks.len() >= 10);
    }

    #[test]
    fn suggestions_and_moods() {
        let s = suggestions(&fixture("search-suggestions.json"));
        assert_eq!(s.queries[0].text, "radiohead");
        assert_eq!(s.queries[0].typed, "radioh");
        let c = categories(&fixture("browse-moods-and-genres.json"));
        assert_eq!(c[0].title, "Moods & moments");
        assert_eq!(c[0].categories[0].title, "Chill");
    }

    #[test]
    fn new_releases() {
        let b = browse_page(&fixture("browse-new-releases.json"));
        assert!(b.shelves.iter().any(|s| s.title == "Albums & singles"));
    }
}
