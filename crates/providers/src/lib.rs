//! Everything that talks to the outside world for music: YouTube Music
//! (InnerTube), Spotify, Hi-Res modules (the web app's "addons"), lyrics,
//! the local library, downloads and scrobbling.
//!
//! The APIs are blocking: the UI runs them on gpui's background executor,
//! which keeps the main thread free without pulling in an async runtime.

pub mod apple;
pub mod download;
pub mod http;
pub mod local;
pub mod lyrics;
pub mod matcher;
pub mod modules;
pub mod plugins;
pub mod scrobble;
pub mod spotify;
pub mod youtube;
