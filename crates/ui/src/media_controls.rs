//! Playback from outside the window: Windows' media controls (the keyboard's
//! media keys, the media card by the volume flyout and on the lock screen)
//! and the ⏮ ⏯ ⏭ buttons under the taskbar preview.
//!
//! Presses from either land in a queue that the playback tick drains
//! (`take_commands`); the tick also hands over what's playing (`update`).

use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
}

static PENDING: Mutex<Vec<MediaCommand>> = Mutex::new(Vec::new());

fn push(command: MediaCommand) {
    if let Ok(mut q) = PENDING.lock() {
        q.push(command);
    }
}

/// The presses since the last call, oldest first.
pub fn take_commands() -> Vec<MediaCommand> {
    PENDING.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// What the controls show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaInfo {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    /// An image URL or a file path.
    pub cover: Option<String>,
    pub playing: bool,
    pub has_track: bool,
}

pub struct MediaControls {
    last: Option<MediaInfo>,
    #[cfg(windows)]
    inner: Option<win::Controls>,
}

impl MediaControls {
    pub fn install(window: crate::tray::WindowRef) -> Self {
        #[cfg(windows)]
        {
            let inner = win::Controls::install(window.hwnd());
            Self { last: None, inner }
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            Self { last: None }
        }
    }

    /// Shows `info`; does nothing when it hasn't changed.
    pub fn update(&mut self, info: MediaInfo) {
        if self.last.as_ref() == Some(&info) {
            return;
        }
        #[cfg(windows)]
        if let Some(inner) = &self.inner {
            inner.update(self.last.as_ref(), &info);
        }
        self.last = Some(info);
    }
}

#[cfg(windows)]
mod win {
    use super::{MediaCommand, MediaInfo, push};
    use std::cell::RefCell;
    use std::sync::mpsc;
    use windows::Foundation::{TypedEventHandler, Uri};
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    };
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::RandomAccessStreamReference;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows::Win32::UI::Shell::{
        DefSubclassProc, ITaskbarList3, SetWindowSubclass, TaskbarList, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_DISABLED, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO, RegisterWindowMessageW, SM_CXSMICON, WM_COMMAND};
    use windows::core::{HSTRING, w};

    const ID_PREVIOUS: u32 = 1;
    const ID_PLAY_PAUSE: u32 = 2;
    const ID_NEXT: u32 = 3;

    #[derive(Clone, Copy, PartialEq)]
    enum Glyph {
        Previous,
        Play,
        Pause,
        Next,
    }

    /// The taskbar buttons' state, on the window's thread.
    struct Thumbs {
        taskbar: Option<ITaskbarList3>,
        added: bool,
        playing: bool,
        has_track: bool,
        icons: Vec<(Glyph, HICON)>,
        created_msg: u32,
    }

    thread_local! {
        static THUMBS: RefCell<Option<Thumbs>> = const { RefCell::new(None) };
    }

    pub struct Controls {
        hwnd: HWND,
        smtc: Option<mpsc::Sender<MediaInfo>>,
    }

    impl Controls {
        pub fn install(hwnd: isize) -> Option<Self> {
            if hwnd == 0 {
                return None;
            }
            let hwnd = HWND(hwnd as *mut _);
            unsafe {
                // Already initialised by the windowing layer; this only makes sure.
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let created_msg = RegisterWindowMessageW(w!("TaskbarButtonCreated"));
                THUMBS.with(|t| {
                    *t.borrow_mut() = Some(Thumbs { taskbar: None, added: false, playing: false, has_track: false, icons: Vec::new(), created_msg });
                });
                let _ = SetWindowSubclass(hwnd, Some(subclass), 0x50_4E_52, 0);
                // The taskbar button may exist already (its message came before us).
                add_buttons(hwnd);
            }
            let smtc = match smtc_for(hwnd) {
                Ok(s) => Some(spawn_smtc(s)),
                Err(e) => {
                    log::warn!("media keys unavailable: {e}");
                    None
                }
            };
            Some(Self { hwnd, smtc })
        }

        pub fn update(&self, last: Option<&MediaInfo>, info: &MediaInfo) {
            if let Some(tx) = &self.smtc {
                let _ = tx.send(info.clone());
            }
            if last.is_none_or(|l| l.playing != info.playing || l.has_track != info.has_track) {
                THUMBS.with(|t| {
                    if let Ok(mut t) = t.try_borrow_mut() {
                        if let Some(t) = t.as_mut() {
                            t.playing = info.playing;
                            t.has_track = info.has_track;
                        }
                    }
                });
                unsafe { refresh_buttons(self.hwnd) };
            }
        }
    }

    fn smtc_for(hwnd: HWND) -> windows::core::Result<SystemMediaTransportControls> {
        let interop = windows::core::factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };
        smtc.SetIsEnabled(true)?;
        smtc.SetIsPlayEnabled(true)?;
        smtc.SetIsPauseEnabled(true)?;
        smtc.SetIsNextEnabled(true)?;
        smtc.SetIsPreviousEnabled(true)?;
        smtc.ButtonPressed(&TypedEventHandler::<SystemMediaTransportControls, SystemMediaTransportControlsButtonPressedEventArgs>::new(|_, args| {
            if let Some(args) = args.as_ref() {
                let command = match args.Button()? {
                    SystemMediaTransportControlsButton::Play => Some(MediaCommand::Play),
                    SystemMediaTransportControlsButton::Pause => Some(MediaCommand::Pause),
                    SystemMediaTransportControlsButton::Next => Some(MediaCommand::Next),
                    SystemMediaTransportControlsButton::Previous => Some(MediaCommand::Previous),
                    _ => None,
                };
                if let Some(c) = command {
                    push(c);
                }
            }
            Ok(())
        }))?;
        Ok(smtc)
    }

    /// The media card is filled in on its own thread: a cover from a file
    /// waits on the file system.
    fn spawn_smtc(smtc: SystemMediaTransportControls) -> mpsc::Sender<MediaInfo> {
        let (tx, rx) = mpsc::channel::<MediaInfo>();
        std::thread::Builder::new()
            .name("media-controls".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let mut shown: Option<MediaInfo> = None;
                while let Ok(mut info) = rx.recv() {
                    // Only the newest matters.
                    while let Ok(newer) = rx.try_recv() {
                        info = newer;
                    }
                    if let Err(e) = show(&smtc, shown.as_ref(), &info) {
                        log::info!("media card not updated: {e}");
                    }
                    shown = Some(info);
                }
            })
            .ok();
        tx
    }

    fn show(smtc: &SystemMediaTransportControls, shown: Option<&MediaInfo>, info: &MediaInfo) -> windows::core::Result<()> {
        smtc.SetPlaybackStatus(if !info.has_track {
            MediaPlaybackStatus::Closed
        } else if info.playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        })?;
        let same_song = shown.is_some_and(|s| s.title == info.title && s.artist == info.artist && s.album == info.album && s.cover == info.cover);
        if same_song {
            return Ok(());
        }
        let d = smtc.DisplayUpdater()?;
        d.ClearAll()?;
        if info.has_track {
            d.SetType(MediaPlaybackType::Music)?;
            let m = d.MusicProperties()?;
            m.SetTitle(&HSTRING::from(info.title.as_str()))?;
            m.SetArtist(&HSTRING::from(info.artist.as_str()))?;
            if let Some(album) = &info.album {
                m.SetAlbumTitle(&HSTRING::from(album.as_str()))?;
            }
            if let Some(cover) = info.cover.as_deref().and_then(|c| cover_ref(c).ok()) {
                d.SetThumbnail(&cover)?;
            }
        }
        d.Update()
    }

    fn cover_ref(cover: &str) -> windows::core::Result<RandomAccessStreamReference> {
        if cover.starts_with("http://") || cover.starts_with("https://") {
            RandomAccessStreamReference::CreateFromUri(&Uri::CreateUri(&HSTRING::from(cover))?)
        } else {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(cover))?.get()?;
            RandomAccessStreamReference::CreateFromFile(&file)
        }
    }

    unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
        // Never panics: an unwind can't cross this callback. The state is
        // only borrowed briefly, as Windows calls back in here from the
        // taskbar calls below.
        let created = THUMBS.with(|t| t.try_borrow().ok().and_then(|t| t.as_ref().map(|t| t.created_msg))).unwrap_or(0);
        if created != 0 && msg == created {
            // Explorer (re)made the taskbar button: the buttons go on again.
            THUMBS.with(|t| {
                if let Ok(mut t) = t.try_borrow_mut() {
                    if let Some(t) = t.as_mut() {
                        t.added = false;
                    }
                }
            });
            unsafe { add_buttons(hwnd) };
        } else if msg == WM_COMMAND && ((wp.0 >> 16) & 0xffff) as u32 == THBN_CLICKED {
            match (wp.0 & 0xffff) as u32 {
                ID_PREVIOUS => push(MediaCommand::Previous),
                ID_PLAY_PAUSE => push(MediaCommand::PlayPause),
                ID_NEXT => push(MediaCommand::Next),
                _ => {}
            }
            return LRESULT(0);
        }
        unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
    }

    /// The taskbar and the buttons to send, with the state released again.
    fn prepared(hwnd: HWND, adding: bool) -> Option<(ITaskbarList3, [THUMBBUTTON; 3])> {
        THUMBS.with(|t| {
            let mut t = t.try_borrow_mut().ok()?;
            let t = t.as_mut()?;
            if t.added == adding {
                return None;
            }
            if t.taskbar.is_none() {
                t.taskbar = unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.ok().filter(|tb| unsafe { tb.HrInit() }.is_ok());
            }
            let buttons = buttons(hwnd, t);
            Some((t.taskbar.clone()?, buttons))
        })
    }

    unsafe fn add_buttons(hwnd: HWND) {
        let Some((taskbar, buttons)) = prepared(hwnd, true) else { return };
        if unsafe { taskbar.ThumbBarAddButtons(hwnd, &buttons) }.is_ok() {
            log::info!("taskbar preview buttons added");
            THUMBS.with(|t| {
                if let Ok(mut t) = t.try_borrow_mut() {
                    if let Some(t) = t.as_mut() {
                        t.added = true;
                    }
                }
            });
        }
    }

    unsafe fn refresh_buttons(hwnd: HWND) {
        let Some((taskbar, buttons)) = prepared(hwnd, false) else { return };
        let _ = unsafe { taskbar.ThumbBarUpdateButtons(hwnd, &buttons) };
    }

    fn buttons(hwnd: HWND, t: &mut Thumbs) -> [THUMBBUTTON; 3] {
        let middle = if t.playing { (Glyph::Pause, "Pause") } else { (Glyph::Play, "Play") };
        let flags = if t.has_track { THBF_ENABLED } else { THBF_DISABLED };
        let mut make = |id: u32, glyph: Glyph, tip: &str| {
            let mut b = THUMBBUTTON { dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS, iId: id, hIcon: icon(hwnd, t, glyph), dwFlags: flags, ..Default::default() };
            for (dst, src) in b.szTip.iter_mut().zip(tip.encode_utf16().take(259)) {
                *dst = src;
            }
            b
        };
        [make(ID_PREVIOUS, Glyph::Previous, "Previous"), make(ID_PLAY_PAUSE, middle.0, middle.1), make(ID_NEXT, Glyph::Next, "Next")]
    }

    fn icon(hwnd: HWND, t: &mut Thumbs, glyph: Glyph) -> HICON {
        if let Some((_, h)) = t.icons.iter().find(|(g, _)| *g == glyph) {
            return *h;
        }
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd).max(96)) }.max(16);
        let h = unsafe { make_icon(glyph, size) }.unwrap_or_default();
        t.icons.push((glyph, h));
        h
    }

    /// Coverage of the glyph at a point of the unit square.
    fn inside(glyph: Glyph, x: f32, y: f32) -> bool {
        let tri = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
            let s = |p: (f32, f32), q: (f32, f32)| (x - q.0) * (p.1 - q.1) - (p.0 - q.0) * (y - q.1);
            let (d1, d2, d3) = (s(a, b), s(b, c), s(c, a));
            !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
        };
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| x >= x0 && x <= x1 && y >= y0 && y <= y1;
        match glyph {
            Glyph::Play => tri((0.30, 0.18), (0.30, 0.82), (0.80, 0.50)),
            Glyph::Pause => rect(0.26, 0.20, 0.42, 0.80) || rect(0.58, 0.20, 0.74, 0.80),
            Glyph::Next => tri((0.20, 0.20), (0.20, 0.80), (0.64, 0.50)) || rect(0.66, 0.20, 0.80, 0.80),
            Glyph::Previous => tri((0.80, 0.20), (0.80, 0.80), (0.36, 0.50)) || rect(0.20, 0.20, 0.34, 0.80),
        }
    }

    /// A white glyph on transparent, smoothed by 4×4 supersampling.
    unsafe fn make_icon(glyph: Glyph, size: i32) -> windows::core::Result<HICON> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)? };
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize) };
        for py in 0..size {
            for px in 0..size {
                let mut hits = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let x = (px as f32 + (sx as f32 + 0.5) / 4.0) / size as f32;
                        let y = (py as f32 + (sy as f32 + 0.5) / 4.0) / size as f32;
                        hits += inside(glyph, x, y) as u32;
                    }
                }
                let a = hits * 255 / 16;
                pixels[(py * size + px) as usize] = (a << 24) | 0x00FF_FFFF;
            }
        }
        let mask = unsafe { CreateBitmap(size, size, 1, 1, None) };
        let icon = unsafe { CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() }) };
        unsafe {
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mask.into());
        }
        icon
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn glyphs_have_their_shapes() {
            assert!(inside(Glyph::Play, 0.45, 0.5) && !inside(Glyph::Play, 0.9, 0.5));
            assert!(inside(Glyph::Pause, 0.3, 0.5) && !inside(Glyph::Pause, 0.5, 0.5));
            assert!(inside(Glyph::Next, 0.72, 0.5) && inside(Glyph::Next, 0.3, 0.5));
            assert!(inside(Glyph::Previous, 0.25, 0.5) && inside(Glyph::Previous, 0.7, 0.5));
        }
    }
}
