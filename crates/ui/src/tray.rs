//! The notification-area (tray) icon and its menu, and hiding the window to
//! it: with "Minimize to tray on close" on, closing the window hides it and
//! Sonora keeps playing; Exit Sonora in the menu quits.

/// The window's native handle, for hiding and showing it.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowRef(isize);

impl WindowRef {
    pub fn of(window: &gpui_kit::Window) -> Self {
        #[cfg(windows)]
        {
            use raw_window_handle::RawWindowHandle;
            if let Ok(h) = raw_window_handle::HasWindowHandle::window_handle(window) {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    return Self(w.hwnd.get());
                }
            }
        }
        let _ = window;
        Self(0)
    }

    pub fn hwnd(self) -> isize {
        self.0
    }

    pub fn hide(self) {
        #[cfg(windows)]
        if self.0 != 0 {
            unsafe { win::ShowWindow(self.0, win::SW_HIDE) };
        }
    }

    /// Shows the window again, restored and in front.
    pub fn show(self) {
        #[cfg(windows)]
        if self.0 != 0 {
            unsafe {
                win::ShowWindow(self.0, if win::IsIconic(self.0) != 0 { win::SW_RESTORE } else { win::SW_SHOW });
                win::SetForegroundWindow(self.0);
            }
        }
    }

}

/// One Sonora at a time: a second launch shows the running one's window (it
/// may be hidden in the tray) and returns false so the newcomer exits.
/// SONORA_MULTI_INSTANCE=1 skips this (test copies beside a running Sonora).
pub fn claim_single_instance() -> bool {
    #[cfg(windows)]
    {
        if std::env::var_os("SONORA_MULTI_INSTANCE").is_some() {
            return true;
        }
        let name: Vec<u16> = "Local\\app.sonora.desktop.single-instance".encode_utf16().chain([0]).collect();
        let mutex = unsafe { win::CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if mutex != 0 && unsafe { win::GetLastError() } == win::ERROR_ALREADY_EXISTS {
            let title: Vec<u16> = "Sonora".encode_utf16().chain([0]).collect();
            let hwnd = unsafe { win::FindWindowW(std::ptr::null(), title.as_ptr()) };
            WindowRef(hwnd).show();
            return false;
        }
        // The handle stays open for the process's life.
    }
    true
}

#[cfg(windows)]
mod win {
    pub const SW_HIDE: i32 = 0;
    pub const SW_SHOW: i32 = 5;
    pub const SW_RESTORE: i32 = 9;
    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        pub fn SetForegroundWindow(hwnd: isize) -> i32;
        pub fn IsIconic(hwnd: isize) -> i32;
        pub fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    }
    pub const ERROR_ALREADY_EXISTS: u32 = 183;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateMutexW(attrs: *const core::ffi::c_void, owner: i32, name: *const u16) -> isize;
        pub fn GetLastError() -> u32;
    }
}

/// What the menu asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    PlayPause,
    Next,
    Previous,
    PrivateSession,
    Discord,
    CloseToTray,
    Settings,
    Exit,
}

/// What the menu shows; it's updated when this changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayState {
    pub now_playing: Option<String>,
    pub playing: bool,
    pub has_track: bool,
    pub private_session: bool,
    pub discord: bool,
    pub close_to_tray: bool,
}

#[cfg(windows)]
pub use imp::Tray;

#[cfg(windows)]
mod imp {
    use super::{TrayAction, TrayState};
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub struct Tray {
        icon: TrayIcon,
        now: MenuItem,
        play: MenuItem,
        next: MenuItem,
        previous: MenuItem,
        private: CheckMenuItem,
        discord: CheckMenuItem,
        close: CheckMenuItem,
        shown: TrayState,
    }

    fn icon() -> Option<Icon> {
        let img = image::load_from_memory(include_bytes!("../assets/sonora-256.png")).ok()?.resize(32, 32, image::imageops::FilterType::Lanczos3).to_rgba8();
        let (w, h) = img.dimensions();
        Icon::from_rgba(img.into_raw(), w, h).ok()
    }

    impl Tray {
        pub fn new(state: &TrayState) -> anyhow::Result<Self> {
            let now = MenuItem::with_id("now", "Nothing playing", false, None);
            let play = MenuItem::with_id("play", "Play", state.has_track, None);
            let next = MenuItem::with_id("next", "Next", state.has_track, None);
            let previous = MenuItem::with_id("previous", "Previous", state.has_track, None);
            let private = CheckMenuItem::with_id("private", "Private Session", true, state.private_session, None);
            let discord = CheckMenuItem::with_id("discord", "Discord Status", true, state.discord, None);
            let close = CheckMenuItem::with_id("close-to-tray", "Minimize to Tray on Close", true, state.close_to_tray, None);
            let menu = Menu::new();
            menu.append_items(&[
                &now,
                &PredefinedMenuItem::separator(),
                &play,
                &next,
                &previous,
                &PredefinedMenuItem::separator(),
                &private,
                &discord,
                &close,
                &MenuItem::with_id("settings", "Settings…", true, None),
                &PredefinedMenuItem::separator(),
                &MenuItem::with_id("show", "Show Sonora", true, None),
                &MenuItem::with_id("exit", "Exit Sonora", true, None),
            ])?;
            let mut builder = TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false).with_tooltip("Sonora");
            if let Some(i) = icon() {
                builder = builder.with_icon(i);
            }
            let icon = builder.build()?;
            let mut tray = Self { icon, now, play, next, previous, private, discord, close, shown: TrayState::default() };
            tray.sync(state);
            Ok(tray)
        }

        /// Brings the menu and tooltip up to date.
        pub fn sync(&mut self, state: &TrayState) {
            if self.shown == *state {
                return;
            }
            let line = state.now_playing.clone().unwrap_or_else(|| "Nothing playing".into());
            self.now.set_text(&line);
            self.play.set_text(if state.playing { "Pause" } else { "Play" });
            for item in [&self.play, &self.next, &self.previous] {
                item.set_enabled(state.has_track);
            }
            self.private.set_checked(state.private_session);
            self.discord.set_checked(state.discord);
            self.close.set_checked(state.close_to_tray);
            let tip = match &state.now_playing {
                Some(n) => format!("Sonora\n{n}"),
                None => "Sonora".into(),
            };
            let _ = self.icon.set_tooltip(Some(tip.chars().take(120).collect::<String>()));
            self.shown = state.clone();
        }

        /// Clicks since the last call: a left click on the icon shows Sonora.
        pub fn actions(&self) -> Vec<TrayAction> {
            let mut out = Vec::new();
            while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                match ev {
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => out.push(TrayAction::Show),
                    _ => {}
                }
            }
            while let Ok(ev) = MenuEvent::receiver().try_recv() {
                out.push(match ev.id.0.as_str() {
                    "play" => TrayAction::PlayPause,
                    "next" => TrayAction::Next,
                    "previous" => TrayAction::Previous,
                    "private" => TrayAction::PrivateSession,
                    "discord" => TrayAction::Discord,
                    "close-to-tray" => TrayAction::CloseToTray,
                    "settings" => TrayAction::Settings,
                    "show" => TrayAction::Show,
                    "exit" => TrayAction::Exit,
                    _ => continue,
                });
            }
            out
        }
    }
}

/// Elsewhere there's no tray yet: closing quits as before.
#[cfg(not(windows))]
pub struct Tray;

#[cfg(not(windows))]
impl Tray {
    pub fn new(_: &TrayState) -> anyhow::Result<Self> {
        anyhow::bail!("no tray on this platform")
    }
    pub fn sync(&mut self, _: &TrayState) {}
    pub fn actions(&self) -> Vec<TrayAction> {
        Vec::new()
    }
}
