//! The Lucide icons Anora draws (the web build uses the same set), plus
//! the defaults gpui-component's own controls need.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(pub Icons, [
    Play, Pause, SkipForward, SkipBack, Shuffle, Repeat, Repeat1, Volume, Volume1, Volume2, VolumeX,
    Search, House, LayoutGrid, Radio, ListMusic, MicVocal, Music, Music2, Library, Disc3, User, Users,
    UserRound, Settings, Heart, HeartOff, Download, Clock, ChevronLeft, ChevronRight, ChevronDown,
    ChevronUp, Ellipsis, Maximize2, Minimize2, X, Plus, ListPlus, ListStart, ListEnd, Info, Sparkles,
    Folder, FolderOpen, Moon, Sun, LogIn, LogOut, Check, Timer, SlidersHorizontal, Gauge, AudioLines,
    Trash, Square, SquarePlay, HardDrive, ListVideo, Copy, ExternalLink, Headphones, Plug, Gamepad2,
    RefreshCw, CircleAlert, Star, Rewind, FastForward, Monitor, Album, Captions, ArrowLeft, ArrowRight,
    Loader, LoaderCircle, Equal, Link, Share2, Bug, Pencil, ArrowRightLeft, RotateCcw
]);

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = path.strip_prefix("web/").and_then(|p| p.strip_suffix(".svg")) {
            return Ok(WEB_ICONS.iter().find(|(n, _)| *n == name).map(|(_, b)| Cow::Borrowed(*b)));
        }
        if let Some(found) = Icons.load(path)? {
            return Ok(Some(found));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = Icons.list(path)?;
        all.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(all)
    }
}

/// The served path of one of the web app's own icons, e.g. `web_icon("t-play")`.
pub fn web_icon(name: &str) -> SharedString {
    format!("web/{name}.svg").into()
}

fn has_web(name: &str) -> bool {
    WEB_ICONS.iter().any(|(n, _)| *n == name)
}

/// The served path of an icon. The web app's own glyphs win: its named icons
/// (`t-play`, `nav-home`, `menu-share`, …) and the Lucide glyphs it renders
/// (`lucide-<name>`); any other Lucide name falls back to the stock set.
pub fn icon(name: &str) -> SharedString {
    if has_web(name) {
        return web_icon(name);
    }
    let lucide = format!("lucide-{name}");
    if has_web(&lucide) {
        return web_icon(&lucide);
    }
    format!("icons/{name}.svg").into()
}

/// Anora's logo (256 px), for the sidebar.
pub fn logo() -> std::sync::Arc<gpui_kit::Image> {
    static LOGO: std::sync::LazyLock<std::sync::Arc<gpui_kit::Image>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, include_bytes!("../assets/anora-256.png").to_vec())));
    LOGO.clone()
}
