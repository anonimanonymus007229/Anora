//! Starting with Windows: a value under the current user's `Run` key
//! pointing at this exe. The registry itself is the setting, so the switch
//! always shows what Windows will do.

#[cfg(windows)]
mod imp {
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Sonora";
    // `HKEY_CURRENT_USER` is the sign-extended 0x80000001.
    const HKCU: isize = 0x8000_0001u32 as i32 as isize;
    const REG_SZ: u32 = 1;
    const RRF_RT_REG_SZ: u32 = 0x2;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegSetKeyValueW(key: isize, sub: *const u16, name: *const u16, ty: u32, data: *const u8, len: u32) -> i32;
        fn RegDeleteKeyValueW(key: isize, sub: *const u16, name: *const u16) -> i32;
        fn RegGetValueW(key: isize, sub: *const u16, name: *const u16, flags: u32, ty: *mut u32, data: *mut u8, len: *mut u32) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn command() -> Option<String> {
        Some(format!("\"{}\"", std::env::current_exe().ok()?.display()))
    }

    fn get(sub: &str, name: &str) -> Option<String> {
        let (sub, name) = (wide(sub), wide(name));
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let ok = unsafe { RegGetValueW(HKCU, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) } == 0;
        ok.then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
    }

    fn put(sub: &str, name: &str, value: Option<&str>) -> bool {
        let (sub, name) = (wide(sub), wide(name));
        unsafe {
            match value {
                Some(v) => {
                    let data = wide(v);
                    RegSetKeyValueW(HKCU, sub.as_ptr(), name.as_ptr(), REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) == 0
                }
                None => {
                    let r = RegDeleteKeyValueW(HKCU, sub.as_ptr(), name.as_ptr());
                    r == 0 || r == 2 // already gone
                }
            }
        }
    }

    pub fn enabled() -> bool {
        match (get(RUN, NAME), command()) {
            (Some(stored), Some(cmd)) => stored.eq_ignore_ascii_case(&cmd),
            _ => false,
        }
    }

    pub fn set(on: bool) -> bool {
        if on {
            command().is_some_and(|c| put(RUN, NAME, Some(&c)))
        } else {
            put(RUN, NAME, None)
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn registry_round_trip() {
            // A scratch key, never the real Run key.
            let sub = r"Software\SonoraAutostartTest";
            assert!(super::put(sub, "v", Some(r#""C:\x y\sonora.exe""#)));
            assert_eq!(super::get(sub, "v").as_deref(), Some(r#""C:\x y\sonora.exe""#));
            assert!(super::put(sub, "v", None));
            assert_eq!(super::get(sub, "v"), None);
            assert!(super::put(sub, "v", None), "deleting twice is fine");
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn enabled() -> bool {
        false
    }
    pub fn set(_on: bool) -> bool {
        false
    }
}

pub use imp::{enabled, set};
