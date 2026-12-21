//! Anora for the desktop: a native gpui-kit port of the web app.

// A release build is a windowed app on Windows (no console beside it); a
// debug build keeps the console for its log.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod art;
mod assets;
mod mesh;
mod motion;
mod playback;
mod services;
mod showcase;
mod theme;
mod autoscroll;
mod autostart;
mod edits;
mod media_controls;
mod song_drag;
mod tray;
mod updater;
mod views;

use gpui_kit::*;

/// Logs to stderr and to `anora.log` (rewritten each launch): beside the
/// exe for a development build (`target\…`), else in the app's data folder.
fn init_logging() {
    use std::io::Write;
    struct Tee(Option<std::fs::File>);
    impl Write for Tee {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let _ = std::io::stderr().write_all(buf);
            if let Some(f) = self.0.as_mut() {
                let _ = f.write_all(buf);
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.as_mut().map_or(Ok(()), |f| f.flush())
        }
    }
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let dir = exe_dir.filter(|d| d.components().any(|c| c.as_os_str() == "target")).unwrap_or_else(storage::data_dir);
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::File::create(dir.join("anora.log")).ok();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,wgpu=warn,naga=warn"))
        .target(env_logger::Target::Pipe(Box::new(Tee(file))))
        .init();
}

fn main() {
    if !tray::claim_single_instance() {
        return;
    }
    init_logging();
    gpui_kit::application().with_assets(assets::AppAssets).run(|cx| {
        // DM Sans (the web's typeface, frozen at two optical sizes) and SF Pro
        // Display (its lyric face), bundled as the web bundles them.
        let fonts = assets::FONTS.iter().map(|b| std::borrow::Cow::Borrowed(*b)).collect();
        if let Err(e) = cx.text_system().add_fonts(fonts) {
            log::warn!("bundled fonts: {e:#}");
        }
        gpui_kit::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1280.0), px(820.0)), cx)),
            window_min_size: Some(size(px(960.0), px(600.0))),
            // Frameless, as the web desktop app (`frame: false`): the app draws its
            // own drag strip and controls (`views/title_bar.rs`); macOS keeps its
            // traffic lights over the sidebar.
            titlebar: Some(TitlebarOptions {
                title: Some("Anora".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(16.0), px(16.0))),
            }),
            app_id: Some("app.anora.desktop".into()),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| app::Anora::new(window, cx))).detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}
