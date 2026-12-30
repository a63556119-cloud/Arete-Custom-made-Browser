//! User-initiated native operations. Web documents cannot call these APIs.
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arete_network::{FetchResponse, Url};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::HWND, Graphics::Dwm::*, Media::Multimedia::*, Security::Credentials::*,
};

/// Ask DWM to draw the native caption in Arete's Espresso palette. Native
/// minimize/maximize/drag/snap behavior is untouched; unsupported attributes
/// on older Windows versions simply fail and leave the default caption.
#[cfg(windows)]
pub fn theme_title_bar(hwnd: isize) {
    let hwnd = hwnd as HWND;
    let dark: i32 = 1;
    let caption: u32 = 0x0006_0910; // COLORREF (0x00BBGGRR) for #100906
    let text: u32 = 0x00D3_EBFB; // COLORREF for #FBEBD3
    let values: [(u32, *const core::ffi::c_void); 3] = [
        (
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
        ),
        (DWMWA_CAPTION_COLOR as u32, (&caption as *const u32).cast()),
        (DWMWA_TEXT_COLOR as u32, (&text as *const u32).cast()),
    ];
    for (attribute, value) in values {
        unsafe {
            DwmSetWindowAttribute(hwnd, attribute, value, std::mem::size_of::<u32>() as u32);
        }
    }
}

pub fn downloads() -> io::Result<PathBuf> {
    std::env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join("Downloads"))
        .ok_or_else(|| io::Error::other("No Downloads folder"))
}

fn filename(response: &FetchResponse) -> String {
    let parsed = Url::parse(&response.final_url).ok();
    let fallback = parsed
        .as_ref()
        .and_then(|u| u.path_segments()?.next_back())
        .unwrap_or("");
    let name = response
        .header("content-disposition")
        .and_then(|h| {
            h.split(';')
                .find_map(|v| v.trim().strip_prefix("filename="))
        })
        .unwrap_or(fallback)
        .trim_matches('"');
    let name = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .chars()
        .take(112)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let name = name.trim_matches(['.', ' ']);
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    if name.is_empty()
        || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem.starts_with("COM")
        || stem.starts_with("LPT")
    {
        if response.content_type().is_some()
            && crate::pages::is_html_content_type(response.content_type())
        {
            "page.html".into()
        } else {
            "download.bin".into()
        }
    } else {
        name.into()
    }
}

pub fn save(dir: &Path, response: &FetchResponse) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let file = filename(response);
    let (stem, ext) = file
        .rfind('.')
        .map_or((file.as_str(), ""), |i| file.split_at(i));
    for index in 0..1000 {
        let path = dir.join(if index == 0 {
            file.clone()
        } else {
            format!("{stem} ({index}){ext}")
        });
        let mut out = match std::fs::File::create_new(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        // Mark files as Internet downloads before writing untrusted bytes.
        let mut zone = path.as_os_str().to_owned();
        zone.push(":Zone.Identifier");
        let result = std::fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n")
            .and_then(|_| out.write_all(&response.body));
        if let Err(e) = result {
            drop(out);
            let _ = std::fs::remove_file(path);
            return Err(e);
        }
        return Ok(path);
    }
    Err(io::Error::other("Too many files with that name"))
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(any(windows, test))]
fn credential_origin(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https" && url.has_host() && url.origin().ascii_serialization() == value
    })
}

#[cfg(windows)]
pub fn password(origin: &str, save: Option<&str>) -> io::Result<String> {
    if !credential_origin(origin) {
        return Err(io::Error::other("Passwords require HTTPS"));
    }
    let mut key = wide(&format!("Arete:FounderEdition:{origin}"));
    if let Some(password) = save {
        if password.is_empty() || password.len() > 2048 {
            return Err(io::Error::other("Enter a password first"));
        }
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: key.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            CredentialBlobSize: password.len() as u32,
            CredentialBlob: password.as_ptr().cast_mut(),
            ..Default::default()
        };
        // All input pointers remain valid until CredWriteW returns.
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(String::new())
    } else {
        let mut cred = std::ptr::null_mut();
        // Windows owns the returned allocation until CredFree. Never
        // enumerate credentials or access keys outside our own namespace.
        unsafe {
            if CredReadW(key.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 {
                return Err(io::Error::last_os_error());
            }
            let blob = (*cred).CredentialBlob;
            let len = (*cred).CredentialBlobSize as usize;
            let result = if blob.is_null() || len > 2048 {
                Err(io::Error::other("Invalid password entry"))
            } else {
                String::from_utf8(std::slice::from_raw_parts(blob, len).to_vec())
                    .map_err(io::Error::other)
            };
            CredFree(cred.cast());
            result
        }
    }
}

#[cfg(windows)]
fn mci(command: &str) -> io::Result<()> {
    // Commands and aliases are fixed. MCI receives only a generated local
    // file name, never a URL, a server-supplied file name, or a playlist.
    let cmd = wide(command);
    let code =
        unsafe { mciSendStringW(cmd.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut()) };
    if code != 0 {
        Err(io::Error::other(format!("Windows media error {code}")))
    } else {
        Ok(())
    }
}

pub struct Player {
    path: PathBuf,
    next_check: Instant,
    pub paused: bool,
}

impl Player {
    pub fn play(response: Arc<FetchResponse>) -> io::Result<Self> {
        let mime = response
            .content_type()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or_default();
        let data = &response.body;
        let (ext, device) = match mime {
            "audio/wav" | "audio/x-wav" | "audio/wave"
                if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") =>
            {
                ("wav", "waveaudio")
            }
            "audio/mpeg" if data.starts_with(b"ID3") || data.starts_with(&[255]) => {
                ("mp3", "mpegvideo")
            }
            "video/mp4" if data.get(4..8) == Some(b"ftyp") => ("mp4", "mpegvideo"),
            "video/x-msvideo" if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"AVI ") => {
                ("avi", "avivideo")
            }
            _ => return Err(io::Error::other("Unsupported media format")),
        };
        let path = std::env::temp_dir().join(format!(
            "arete-{}-{}.{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default(),
            ext
        ));
        let mut out = std::fs::File::create_new(&path)?;
        let player = Self {
            path,
            next_check: Instant::now() + Duration::from_millis(500),
            paused: false,
        };
        out.write_all(data)?;
        drop(out);
        mci(&format!(
            "open \"{}\" type {device} alias areteclip",
            player.path.display()
        ))?;
        mci("play areteclip")?;
        Ok(player)
    }

    pub fn check_playback(&mut self, now: Instant) -> Option<Instant> {
        #[cfg(windows)]
        if now >= self.next_check {
            let mut status = MCI_STATUS_PARMS {
                dwItem: MCI_STATUS_MODE as u32,
                ..Default::default()
            };
            // MCI_STATUS with WAIT fills the supplied buffer synchronously.
            // The numeric mode is independent of the Windows display language.
            let error = unsafe {
                mciSendCommandW(
                    mciGetDeviceIDW(wide("areteclip").as_ptr()),
                    MCI_STATUS,
                    (MCI_STATUS_ITEM | MCI_WAIT) as usize,
                    std::ptr::addr_of_mut!(status) as usize,
                )
            };
            if error != 0 || status.dwReturn == MCI_MODE_STOP as usize {
                return None;
            }
            self.next_check = now + Duration::from_millis(500);
        }
        #[cfg(not(windows))]
        let _ = now;
        Some(self.next_check)
    }

    pub fn toggle(&mut self) -> io::Result<()> {
        mci(if self.paused {
            "resume areteclip"
        } else {
            "pause areteclip"
        })?;
        self.paused = !self.paused;
        Ok(())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = mci("close areteclip");
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses Windows Credential Manager with a temporary test-only target"]
    fn round_trip_temporary_https_credential() {
        let site = format!(
            "https://qa-{}-{}.invalid",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        );
        let key = wide(&format!("Arete:FounderEdition:{site}"));
        assert_eq!(
            password(&site, None).unwrap_err().raw_os_error(),
            Some(1168)
        );
        let sample = "test-only ☕";
        assert!(password("http://insecure.invalid", Some(sample)).is_err());
        password(&site, Some(sample)).unwrap();
        let result = password(&site, None);
        // Only remove the unique key created above.
        assert_ne!(
            unsafe { CredDeleteW(key.as_ptr(), CRED_TYPE_GENERIC, 0) },
            0
        );
        assert_eq!(result.unwrap(), sample);
        assert_eq!(
            password(&site, None).unwrap_err().raw_os_error(),
            Some(1168)
        );
    }
}

#[cfg(not(windows))]
pub fn theme_title_bar(_: isize) {}
#[cfg(not(windows))]
pub fn password(_: &str, _: Option<&str>) -> io::Result<String> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Requires Windows",
    ))
}
#[cfg(not(windows))]
fn mci(_: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Requires Windows",
    ))
}

#[cfg(test)]
mod privacy_tests {
    use super::*;

    #[test]
    fn credential_targets_are_only_canonical_https_origins() {
        assert!(credential_origin("https://example.org:8443"));
        for value in [
            "http://example.org",
            "https://example.org/page",
            "https://user@example.org",
            "https://example.org?query",
            "https://",
        ] {
            assert!(!credential_origin(value));
        }
    }

    #[test]
    fn downloads_stay_in_folder_and_never_replace_files() {
        let dir = std::env::temp_dir().join(format!("arete-save-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let old = dir.join("notes.txt");
        std::fs::write(&old, b"original").unwrap();
        let mut reply = FetchResponse {
            requested_url: "https://example.invalid/".into(),
            final_url: "https://example.invalid/".into(),
            status: 200,
            headers: vec![(
                "content-disposition".into(),
                "attachment; filename=\"folder/notes.txt\"".into(),
            )],
            body: b"new".to_vec(),
        };
        let path = save(&dir, &reply).unwrap();
        assert_eq!(path, dir.join("notes (1).txt"));
        assert_eq!(std::fs::read(&old).unwrap(), b"original");
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        reply.headers.clear();
        reply.final_url = "https://example.invalid/CON.txt".into();
        assert_eq!(filename(&reply), "download.bin");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
