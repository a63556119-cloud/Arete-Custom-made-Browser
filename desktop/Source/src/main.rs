#![cfg_attr(windows, windows_subsystem = "windows")]
use std::{
    env,
    fs::{self, File},
    io::{BufWriter, Cursor, Read, Write},
    path::{Path, PathBuf},
};
use zip::{
    ZipArchive, ZipWriter,
    read::{ArchiveOffset, Config},
    write::SimpleFileOptions,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const UI: &str = "chrome/browser/content/browser/browser.xhtml";
const ABOUT: &str = "modules/AboutNewTab.sys.mjs";
const JS: &str = include_str!("../../Frontend/arete.js");
const CSS: &str = include_str!("../../Frontend/arete.css");
const PREFS: &str = include_str!("../../Frontend/prefs.js");
const BUILD: &str = "desktop-11";
fn get<'a>(ini: &'a str, key: &str) -> Result<&'a str> {
    let v = ini
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .map(str::trim)
        .ok_or("Incomplete runtime version metadata")?;
    if v.is_empty()
        || !v
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        || !v.starts_with(|c: char| c.is_ascii_digit())
    {
        return Err("Invalid runtime version".into());
    }
    Ok(v)
}
// Only the per-build application archive is transformed. Never edit the installed
// runtime, update services, legal notices, or the text of security warnings.
fn artwork(name: &str) -> Option<&'static [u8]> {
    let file = name.strip_prefix("chrome/browser/content/branding/")?;
    const MARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#171625"/><path d="M12 51 32 10 52 51M19 37H45" fill="none" stroke="#f3effa" stroke-width="4"/></svg>"##;
    const WORD: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="204" height="64" viewBox="0 0 204 64"><text x="4" y="51" font-family="Georgia,serif" font-style="italic" font-size="60" fill="currentColor">Arete</text></svg>"#;
    match file {
        "about-wordmark.svg" | "firefox-wordmark.svg" => Some(WORD),
        "about-logo.svg" => Some(MARK),
        "about-logo.png"
        | "about-logo@2x.png"
        | "about-logo-private.png"
        | "about-logo-private@2x.png"
        | "icon16.png"
        | "icon32.png"
        | "icon48.png"
        | "icon64.png"
        | "icon128.png"
        | "about.png" => {
            // The project icon contains a single PNG image in an ICO directory.
            let ico = include_bytes!("../../Home/arete.ico");
            let start = u32::from_le_bytes(ico[18..22].try_into().ok()?) as usize;
            let png = ico.get(start..)?;
            png.starts_with(b"\x89PNG\r\n\x1a\n").then_some(png)
        }
        _ => None,
    }
}

fn package(src: &Path, dst: &Path) -> Result<()> {
    let config = Config {
        archive_offset: ArchiveOffset::Known(0),
    };
    // Mozilla's optimized JAR puts its directory before the local records.
    // Restore a trailing directory in memory without moving those records.
    let mut bytes = fs::read(src)?;
    if bytes.get(4..8) == Some(b"PK\x01\x02") {
        let end = bytes.len().checked_sub(22).ok_or("Truncated archive")?;
        let mut footer = bytes.split_off(end);
        if !footer.starts_with(b"PK\x05\x06") || footer[20..] != [0, 0] {
            return Err("Unexpected archive footer".into());
        }
        let size = u32::from_le_bytes(footer[12..16].try_into()?) as usize;
        let start = u32::from_le_bytes(footer[16..20].try_into()?) as usize;
        if start != 4 || size > end.saturating_sub(start) {
            return Err("Invalid optimized directory".into());
        }
        footer[16..20].copy_from_slice(&u32::try_from(end)?.to_le_bytes());
        bytes.extend_from_within(start..start + size);
        bytes.extend_from_slice(&footer);
    }
    let mut z = ZipArchive::with_config(config, Cursor::new(bytes))?;
    let mut page = String::new();
    z.by_name(UI)?.read_to_string(&mut page)?;
    z.by_name(ABOUT)?;
    if !page.contains("</head>")
        || !(page.contains("id=\"page-action-buttons\"")
            || page.contains("id=\"pageActionButtons\""))
    {
        return Err("Unrecognized browser frontend".into());
    }
    let new = page.replacen(
        "</head>",
        r#"<link rel="stylesheet" href="chrome://browser/content/arete.css"/>
  <script src="chrome://browser/content/arete.js"></script>
</head>"#,
        1,
    );
    let mut writer = ZipWriter::new(BufWriter::new(File::create_new(dst)?));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let name = f.name().to_owned();
        if name == UI {
            continue;
        }
        if let Some(bytes) = artwork(&name) {
            writer.start_file(name, options)?;
            writer.write_all(bytes)?;
        } else if name.ends_with("/locale/browser/appstrings.properties") {
            // Only the product name changes. Keep warning details and placeholders intact.
            let mut text = String::new();
            f.read_to_string(&mut text)?;
            writer.start_file(name, options)?;
            for line in text.lines() {
                if let Some((key, message)) = line.split_once('=')
                    && !key.trim_start().starts_with(['#', '!'])
                    && !message.contains("://")
                {
                    writeln!(writer, "{key}={}", message.replace("Firefox", "Arete"))?;
                } else {
                    writeln!(writer, "{line}")?;
                }
            }
        } else if name.ends_with("/branding/brand.properties") {
            let mut text = String::new();
            f.read_to_string(&mut text)?;
            writer.start_file(name, options)?;
            for line in text.lines() {
                match line.split_once('=') {
                    Some((key, _))
                        if matches!(
                            key.trim(),
                            "brandShorterName"
                                | "brandShortName"
                                | "brandFullName"
                                | "brandProductName"
                        ) =>
                    {
                        writeln!(writer, "{key}=Arete")?
                    }
                    _ => writeln!(writer, "{line}")?,
                }
            }
        } else if name.ends_with("/branding/brand.ftl") {
            let mut brand = String::new();
            f.read_to_string(&mut brand)?;
            writer.start_file(name, options)?;
            for l in brand.lines() {
                let key = l.split_once('=').map(|p| p.0.trim()).unwrap_or("");
                if matches!(
                    key,
                    "-brand-short-name"
                        | "-brand-shorter-name"
                        | "-brand-shortcut-name"
                        | "-brand-full-name"
                        | "-brand-product-name"
                ) {
                    writeln!(writer, "{key} = Arete")?;
                } else {
                    writeln!(writer, "{l}")?;
                }
            }
        } else {
            writer.raw_copy_file(f)?
        }
    }
    for (path, data) in [
        (UI, new.as_str()),
        ("chrome/browser/content/browser/arete.js", JS),
        ("chrome/browser/content/browser/arete.css", CSS),
    ] {
        writer.start_file(path, options)?;
        writer.write_all(data.as_bytes())?;
    }
    writer.finish()?.flush()?;
    Ok(())
}
// Generated configuration and privileged resources must come from this build.
// This detects mismatched files, not a compromised runtime or Windows account.
fn check_local_entry(path: &Path) -> Result<()> {
    let info = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    #[cfg(windows)]
    let redirected = {
        use std::os::windows::fs::MetadataExt;
        info.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    };
    #[cfg(not(windows))]
    let redirected = info.is_symlink();
    if redirected {
        return Err("Arete requires ordinary local files and folders. Check the installation and profile locations.".into());
    }
    Ok(())
}

fn check_home(home: &Path) -> Result<()> {
    check_local_entry(home)?;
    for (name, expected) in [
        (
            "index.html",
            include_bytes!("../../Home/index.html").as_slice(),
        ),
        ("home.js", include_bytes!("../../Home/home.js").as_slice()),
        ("home.css", include_bytes!("../../Home/home.css").as_slice()),
        (
            "navigation.js",
            include_bytes!("../../Home/navigation.js").as_slice(),
        ),
        ("scene.js", include_bytes!("../../Home/scene.js").as_slice()),
        (
            "motion.js",
            include_bytes!("../../Home/motion.js").as_slice(),
        ),
    ] {
        let path = home.join(name);
        check_local_entry(&path)?;
        let info = fs::metadata(&path)?;
        if !info.is_file() || info.len() != expected.len() as u64 || fs::read(&path)? != expected {
            return Err("Home files do not match this launcher. Extract the executable and Home folder together from the same ZIP.".into());
        }
    }
    Ok(())
}

fn write_preferences(profile: &Path, contents: &str) -> Result<()> {
    let dest = profile.join("user.js");
    check_local_entry(&dest)?;
    let temp = profile.join(format!("user.js.{}.tmp", std::process::id()));
    let mut f = File::create_new(&temp)?;
    let result = (|| -> std::io::Result<()> {
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&temp, dest)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    Ok(result?)
}

fn check_frontend(app: &Path, expected_ini: &str) -> Result<()> {
    let ini = app.join("application.ini");
    let bundle = app.join("omni.ja");
    check_local_entry(&ini)?;
    check_local_entry(&bundle)?;
    let problem = "Cached interface mismatch. Close Arete and move only the desktop-11 version folder out of AreteDesktop. Keep Profile, then relaunch.";
    if fs::metadata(&ini)?.len() != expected_ini.len() as u64
        || fs::read(&ini)? != expected_ini.as_bytes()
    {
        return Err(problem.into());
    }
    let mut archive = ZipArchive::new(File::open(bundle)?).map_err(|_| problem)?;
    for (name, expected) in [
        ("chrome/browser/content/browser/arete.js", JS),
        ("chrome/browser/content/browser/arete.css", CSS),
    ] {
        let entry = archive.by_name(name).map_err(|_| problem)?;
        if entry.size() != expected.len() as u64 {
            return Err(problem.into());
        }
        let mut contents = Vec::new();
        entry
            .take(expected.len() as u64 + 1)
            .read_to_end(&mut contents)?;
        if contents != expected.as_bytes() {
            return Err(problem.into());
        }
    }
    Ok(())
}

fn prepare(runtime: &Path, root: &Path, data: &Path) -> Result<(PathBuf, PathBuf, String)> {
    let homefile = root.join("Home/index.html");
    if [
        "arete.ico",
        "art/afterglow-falls.png",
        "art/first-light.png",
        "art/tidal-moon.png",
        "fonts/Bodoni-OFL.txt",
        "fonts/BodoniModa_400Regular.ttf",
        "fonts/BodoniModa_400Regular_Italic.ttf",
        "fonts/Inter-OFL.txt",
        "fonts/Inter_400Regular.ttf",
        "home.css",
        "home.js",
        "icons/add.png",
        "icons/linkedin.png",
        "icons/reddit.png",
        "icons/search.png",
        "icons/sliders.png",
        "icons/wikipedia.png",
        "icons/youtube.png",
        "index.html",
        "layers/far.png",
        "layers/mid.png",
        "layers/near.png",
        "motion.js",
        "navigation.js",
        "scene.js",
    ]
    .iter()
    .any(|file| {
        fs::metadata(root.join("Home").join(file)).map_or(true, |m| !m.is_file() || m.len() == 0)
    }) {
        return Err("Home assets missing, empty or inaccessible. Extract the entire ZIP and keep Home next to Arete-Web.exe.".into());
    }
    check_home(&root.join("Home"))?;
    let home = url::Url::from_file_path(homefile)
        .map_err(|_| "Invalid home directory")?
        .to_string();
    if !home.starts_with("file:///") || home.contains(['|', '"', '\\', '\r', '\n']) {
        return Err("Extract to a local drive.".into());
    }
    let meta = fs::read_to_string(runtime.join("application.ini")).map_err(
        |_| "Missing engine application metadata. Repair the installed desktop runtime.",
    )?;
    let version = get(&meta, "Version=")?;
    let id = get(&meta, "BuildID=")?;
    let platform = fs::read_to_string(runtime.join("platform.ini"))
        .map_err(|_| "Missing engine platform metadata. Repair the installed desktop runtime.")?;
    let milestone = get(&platform, "Milestone=")?;
    if id != get(&platform, "BuildID=")? || version.split('.').next() != milestone.split('.').next()
    {
        return Err("Engine update incomplete. Finish the runtime update first.".into());
    }
    let app = data.join(format!("{BUILD}-{id}-{milestone}"));
    let ini = format!(
        "[App]\nVendor=Arete\nName=Arete\nRemotingName=arete\nVersion={version}\nBuildID={id}\nID={{ec8030f7-c20a-464f-9b0e-13a3a9e97384}}\n[Gecko]\nMinVersion={milestone}\nMaxVersion={milestone}\n"
    );
    let profile = data.join("Profile");
    for path in [data, &app, &profile] {
        check_local_entry(path)?;
    }
    fs::create_dir_all(&profile)
        .map_err(|_| "Cannot create the profile. Check LocalAppData access and path length.")?;
    if !app.join("application.ini").is_file() {
        let staging = data.join(format!("building-{id}-{}", std::process::id()));
        fs::create_dir(&staging)?;
        let result = (|| -> Result<()> {
            package(&runtime.join("browser/omni.ja"), &staging.join("omni.ja"))
                .map_err(|_|format!("Cannot prepare Arete for engine {version}. Check disk space and repair or update the desktop runtime. See README.md for compatible builds."))?;
            // Gecko uses the family ID to register its browser web-extension actors.
            // Remoting, cache and profile locations remain independent of Firefox.
            fs::write(staging.join("application.ini"), &ini)?;
            let icons = staging.join("chrome/icons/default");
            fs::create_dir_all(&icons)?;
            fs::copy(root.join("Home/arete.ico"), icons.join("main-window.ico"))?;
            fs::rename(&staging, &app)?;
            Ok(())
        })();
        if result.is_err() {
            // Only this invocation created staging. Never remove an active profile.
            let _ = fs::remove_dir_all(&staging);
        }
        result?;
    }
    if !app.join("omni.ja").is_file() {
        return Err("Incomplete cached frontend. Move the desktop version folder out of AreteDesktop and restart. Keep Profile in place.".into());
    }
    check_frontend(&app, &ini)?;
    write_preferences(
        &profile,
        &format!(
            "{PREFS}\nuser_pref(\"arete.scenic.url\", \"{home}\");\nuser_pref(\"browser.startup.homepage\", \"{home}\");\n"
        ),
    ).map_err(|_|"Cannot write Arete preferences. Check profile permissions and free space.")?;
    Ok((app.join("application.ini"), profile, home))
}
#[cfg(any(windows, test))]
fn web_target(raw: &str) -> Option<String> {
    if raw.len() > 8192
        || raw.contains('\\')
        || raw.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || rest.starts_with('/')
    {
        return None;
    }
    let parsed = url::Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    Some(parsed.into())
}

#[test]
fn handoff_accepts_only_web_urls() {
    for bad in [
        "file:///C:/private",
        "javascript:1",
        "-profile",
        "https://user:pass@example.org/",
        "arete://settings",
        "data:text/html,test",
        "https:example.org",
        "https:///example.org",
        "https://example.org/\u{202e}test",
    ] {
        assert!(web_target(bad).is_none());
    }
    assert_eq!(
        web_target("https://example.org/search?q=Rust&start=1").unwrap(),
        "https://example.org/search?q=Rust&start=1"
    );
}

#[cfg(any(test, windows))]
fn lock_profile(data: &Path) -> Result<File> {
    fs::create_dir_all(data).map_err(
        |_| "Cannot create the Arete profile. Check LocalAppData permissions and free space.",
    )?;
    check_local_entry(data)?;
    check_local_entry(&data.join("launcher.lock"))?;
    let guard = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("launcher.lock"))
        .map_err(|_| "Cannot open the Arete launcher lock. Check profile folder permissions.")?;
    guard.try_lock().map_err(|_| "Arete Web is already running or its profile is locked. Switch to the open window, or close it before relaunching.")?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let parent = data.join("Profile/parent.lock");
        if parent.exists()
            && File::options()
                .read(true)
                .share_mode(0)
                .open(parent)
                .is_err()
        {
            return Err("The Gecko runtime still has Arete Web open. Close the existing Arete window and try again.".into());
        }
    }
    Ok(guard)
}

#[cfg(any(test, windows))]
fn self_test(runtime: &Path, root: &Path) -> Result<()> {
    let temp = env::temp_dir().join(format!("Arete check é {}", std::process::id()));
    fs::create_dir(&temp).map_err(
        |_| "Unable to create an isolated self-test folder. Check temp folder permissions.",
    )?;
    let result = (|| -> Result<()> {
        let _guard = lock_profile(&temp)?;
        let (ini, profile, home) = prepare(runtime, root, &temp)?;
        let mut z = ZipArchive::new(File::open(ini.with_file_name("omni.ja"))?)?;
        let mut script = String::new();
        z.by_name("chrome/browser/content/browser/arete.js")?
            .read_to_string(&mut script)?;
        if script != JS || !fs::read_to_string(profile.join("user.js"))?.contains(&home) {
            return Err("Self-test failed while checking frontend or homepage.".into());
        }
        Ok(())
    })();
    fs::remove_dir_all(temp).map_err(|_| "Unable to clean up isolated self-test data.")?;
    result
}
#[cfg(any(test, windows))]
fn fallback(flag: &str) -> Option<&'static str> {
    match flag {
        "--default-google" => Some("https://www.google.com/"),
        "--default-google-in" => Some("https://www.google.co.in/"),
        "--default-reddit" => Some("https://www.reddit.com/"),
        _ => None,
    }
}

#[cfg(windows)]
fn open_default(site: &str) -> Result<()> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let uri: Vec<_> = site.encode_utf16().chain([0]).collect();
    // The only caller passes a fixed HTTPS homepage selected by fallback().
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            uri.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(
            "Windows could not open the site. Check Settings > Apps > Default apps for HTTPS."
                .into(),
        );
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn find_runtime(roots: impl Iterator<Item = PathBuf>) -> Result<PathBuf> {
    roots.filter(|p|p.is_absolute())
        .flat_map(|p|[p.join("Mozilla Firefox"),p.join("Programs/Mozilla Firefox")])
        .find(|p|p.join("firefox.exe").is_file() && p.join("browser/omni.ja").is_file())
        .ok_or_else(||"Gecko runtime not found. See README.md for the required x64 desktop runtime. Install or repair it in its standard location and reopen Arete.".into())
}

#[cfg(windows)]
fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let arg = args.next();
    if args.next().is_some() {
        return Err("Expected at most one web address or launcher option.".into());
    }
    let option = arg
        .as_deref()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if let Some(site) = fallback(option) {
        return open_default(site);
    }
    let root = env::current_exe()
        .map_err(|_| "Cannot locate the executable. Extract Arete Web to a local folder.")?
        .parent()
        .ok_or("Missing application folder.")?
        .to_owned();
    let data = PathBuf::from(
        env::var_os("LOCALAPPDATA")
            .ok_or("LocalAppData is unavailable. Sign in to a Windows user profile.")?,
    )
    .join("AreteDesktop");
    let runtime = find_runtime(
        ["ProgramW6432", "ProgramFiles", "LOCALAPPDATA"]
            .iter()
            .filter_map(env::var_os)
            .map(PathBuf::from),
    )?;
    if option == "--self-test" {
        return self_test(&runtime, &root);
    }
    let requested = if arg.is_some() {
        Some(web_target(option).ok_or("Enter a valid HTTP or HTTPS address without credentials.")?)
    } else {
        None
    };
    let _guard = lock_profile(&data)?;
    let (app, profile, home) = prepare(&runtime, &root, &data)?;
    let status = std::process::Command::new(runtime.join("firefox.exe"))
        .arg("-app")
        .arg(app)
        .arg("-no-remote")
        .arg("-profile")
        .arg(profile)
        .arg(requested.unwrap_or(home))
        .current_dir(&runtime)
        .status()
        .map_err(|_| "Windows could not launch the Gecko runtime. Check installation permissions and extract to a shorter local folder if the path is too long.")?;
    if !status.success() {
        return Err("The engine stopped unexpectedly. Close other Arete windows and check runtime compatibility with --self-test.".into());
    }
    Ok(())
}
#[cfg(not(windows))]
fn run() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() != 3 {
        return Err("Usage: arete-desktop RUNTIME_DIR ARETE_ROOT DATA_DIR".into());
    }
    prepare(&args[0], &args[1], &args[2])?;
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
            let s: Vec<u16> = format!("{e}\0").encode_utf16().collect();
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    s.as_ptr(),
                    windows_sys::w!("Arete Web"),
                    MB_ICONERROR,
                );
            }
        }
        #[cfg(not(windows))]
        eprintln!("Arete frontend preparation failed: {e}");
        std::process::exit(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new(label: &str) -> Self {
            let dir = env::temp_dir().join(format!("arete-{label}-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn runtime(path: &Path) -> Result<()> {
        fs::create_dir(path.join("browser"))?;
        fs::write(
            path.join("application.ini"),
            "[App]\r\nVersion=153.0\r\nBuildID=1234\r\n",
        )?;
        fs::write(path.join("platform.ini"), "Milestone=153.0\nBuildID=1234\n")?;
        let mut archive = ZipWriter::new(File::create_new(path.join("browser/omni.ja"))?);
        for (name, text) in [
            (
                UI,
                "<html><head></head><body id=\"page-action-buttons\"></body></html>",
            ),
            (ABOUT, "test module"),
            (
                "chrome/en-US/locale/browser/appstrings.properties",
                "netOffline=Firefox is offline. %S",
            ),
            ("other", "unchanged"),
            (
                "locale/branding/brand.properties",
                "brandFullName=Example\nvendorShortName=Mozilla",
            ),
            (
                "locale/branding/brand.ftl",
                "-brand-short-name = Example\ntrademarkInfo = Legal text",
            ),
            ("chrome/browser/content/branding/icon16.png", "old"),
        ] {
            archive.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            archive.write_all(text.as_bytes())?;
        }
        archive.finish()?;
        Ok(())
    }
    #[test]
    fn assembled_identity_preserves_notices_and_unrelated_files() -> Result<()> {
        let t = Temp::new("identity");
        runtime(&t.0)?;
        let output = t.0.join("app.ja");
        package(&t.0.join("browser/omni.ja"), &output)?;
        let mut zip = ZipArchive::new(File::open(output)?)?;
        for (key, expected) in [
            (
                "locale/branding/brand.properties",
                "brandFullName=Arete\nvendorShortName=Mozilla\n",
            ),
            (
                "locale/branding/brand.ftl",
                "-brand-short-name = Arete\ntrademarkInfo = Legal text\n",
            ),
            ("other", "unchanged"),
        ] {
            let mut text = String::new();
            zip.by_name(key)?.read_to_string(&mut text)?;
            assert_eq!(text, expected);
        }
        let mut magic = [0u8; 4];
        zip.by_name("chrome/browser/content/branding/icon16.png")?
            .read_exact(&mut magic)?;
        assert_eq!(&magic, b"\x89PNG");
        Ok(())
    }

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn changed_cached_configuration_is_rejected_before_preferences() -> Result<()> {
        let t = Temp::new("cached");
        runtime(&t.0)?;
        let data = t.0.join("data");
        let (ini, profile, _) = prepare(&t.0, &root(), &data)?;
        let path = profile.join("user.js");
        fs::write(&path, "original")?;
        let bytes = fs::read(&ini)?;
        fs::write(&ini, "stale")?;
        assert!(prepare(&t.0, &root(), &data).is_err());
        fs::write(&ini, bytes)?;
        fs::write(ini.with_file_name("omni.ja"), b"truncated")?;
        assert!(prepare(&t.0, &root(), &data).is_err());
        assert_eq!(fs::read(path)?, b"original");
        Ok(())
    }

    #[test]
    fn profile_replacement_does_not_modify_shared_file() -> Result<()> {
        let t = Temp::new("replace");
        let other = t.0.join("other");
        fs::write(&other, "untouched")?;
        fs::hard_link(&other, t.0.join("user.js"))?;
        write_preferences(&t.0, "updated")?;
        assert_eq!(fs::read(other)?, b"untouched");
        assert_eq!(fs::read(t.0.join("user.js"))?, b"updated");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn redirected_profile_is_refused() -> Result<()> {
        let t = Temp::new("redirect");
        runtime(&t.0)?;
        let data = t.0.join("data");
        fs::create_dir(&data)?;
        std::os::unix::fs::symlink(&t.0, data.join("Profile"))?;
        assert!(prepare(&t.0, &root(), &data).is_err());
        assert!(!t.0.join("user.js").exists());
        Ok(())
    }

    #[test]
    fn mismatched_home_scripts_are_refused() -> Result<()> {
        let t = Temp::new("scripts");
        for name in [
            "index.html",
            "home.js",
            "home.css",
            "navigation.js",
            "scene.js",
            "motion.js",
        ] {
            fs::copy(root().join("Home").join(name), t.0.join(name))?;
        }
        check_home(&t.0)?;
        let path = t.0.join("navigation.js");
        let mut bytes = fs::read(&path)?;
        bytes[0] ^= 1;
        fs::write(path, bytes)?;
        assert!(check_home(&t.0).is_err());
        Ok(())
    }

    #[test]
    fn metadata_rejects_path_components() {
        for value in ["../abc", "0/abc", "7:foo", "2\\path", ""] {
            assert!(get(&format!("BuildID={value}"), "BuildID=").is_err());
        }
    }
    #[test]
    fn frontend_is_separate_reusable_and_preserves_other_records() -> Result<()> {
        let t = Temp::new("prepare");
        runtime(&t.0)?;
        let orig = t.0.join("browser/omni.ja");
        let before = fs::read(&orig)?;
        let data = t.0.join("data");
        let prepared = prepare(&t.0, &root(), &data)?;
        assert_eq!(prepared, prepare(&t.0, &root(), &data)?);
        assert_eq!(before, fs::read(orig)?);
        let (ini, profile, home) = prepared;
        assert!(fs::read_to_string(profile.join("user.js"))?.contains(&home));
        let mut archive = ZipArchive::new(File::open(ini.with_file_name("omni.ja"))?)?;
        for (entry, needle) in [
            (
                "chrome/en-US/locale/browser/appstrings.properties",
                "netOffline=Arete is offline. %S",
            ),
            (UI, "arete.js"),
            (UI, "arete.css"),
            ("other", "unchanged"),
            ("chrome/browser/content/browser/arete.js", JS),
        ] {
            let mut text = String::new();
            archive.by_name(entry)?.read_to_string(&mut text)?;
            assert!(text.contains(needle));
        }
        Ok(())
    }
    #[test]
    fn mixed_runtime_versions_never_write_profile() -> Result<()> {
        let t = Temp::new("versions");
        runtime(&t.0)?;
        fs::write(t.0.join("platform.ini"), "Milestone=153.0\nBuildID=9999")?;
        let data = t.0.join("data");
        assert!(prepare(&t.0, &root(), &data).is_err());
        assert!(!data.exists());
        Ok(())
    }
    #[test]
    fn truncated_archive_can_be_retried() -> Result<()> {
        let t = Temp::new("retry");
        runtime(&t.0)?;
        let file = t.0.join("browser/omni.ja");
        let bytes = fs::read(&file)?;
        fs::write(&file, b"1234PK\x01\x02")?;
        let data = t.0.join("data");
        assert!(prepare(&t.0, &root(), &data).is_err());
        assert_eq!(fs::read_dir(&data)?.count(), 1);
        fs::write(file, bytes)?;
        prepare(&t.0, &root(), &data)?;
        Ok(())
    }
    #[test]
    fn instance_lock_survives_until_owner_exits() -> Result<()> {
        let dir = Temp::new("lock");
        let first = lock_profile(&dir.0)?;
        assert!(lock_profile(&dir.0).is_err());
        drop(first);
        let _again = lock_profile(&dir.0)?;
        Ok(())
    }
    #[test]
    fn paths_spaces_unicode_and_missing_art() -> Result<()> {
        let dir = Temp::new("Åryan हिन्दी space");
        runtime(&dir.0)?;
        let install = dir.0.join("My browser 東京 #1");
        for sub in ["", "fonts", "art", "layers", "icons"] {
            let dest = install.join("Home").join(sub);
            fs::create_dir_all(&dest)?;
            for ent in fs::read_dir(root().join("Home").join(sub))? {
                let ent = ent?;
                if ent.path().is_file() {
                    fs::copy(ent.path(), dest.join(ent.file_name()))?;
                }
            }
        }
        let (_, profile, url) = prepare(&dir.0, &install, &dir.0.join("user données"))?;
        assert!(!url.contains(' '));
        assert!(url.contains("%23"));
        assert_eq!(
            url::Url::parse(&url)?.to_file_path().unwrap(),
            install.join("Home/index.html")
        );
        assert!(fs::read_to_string(profile.join("user.js"))?.contains(&url));
        self_test(&dir.0, &install)?;
        fs::remove_file(install.join("Home/art/first-light.png"))?;
        assert!(prepare(&dir.0, &install, &dir.0.join("new")).is_err());
        Ok(())
    }
    #[test]
    fn conflicting_major_versions_rejected() -> Result<()> {
        let t = Temp::new("mismatch");
        runtime(&t.0)?;
        fs::write(t.0.join("platform.ini"), "Milestone=154.0\nBuildID=1234\n")?;
        assert!(prepare(&t.0, &root(), &t.0.join("data")).is_err());
        Ok(())
    }
    #[test]
    fn external_actions_have_only_fixed_destinations() {
        assert_eq!(
            fallback("--default-reddit"),
            Some("https://www.reddit.com/")
        );
        assert_eq!(
            fallback("--default-google"),
            Some("https://www.google.com/")
        );
        assert_eq!(
            fallback("--default-google-in"),
            Some("https://www.google.co.in/")
        );
        for flag in [
            "--default-google?q=1",
            "https://google.com",
            "--default-file",
            "--default-reddit/add",
        ] {
            assert_eq!(fallback(flag), None);
        }
    }

    #[test]
    fn runtime_discovery_handles_missing_and_per_user_install() -> Result<()> {
        let t = Temp::new("Program Files Å");
        let dir = t.0.join("Programs/Mozilla Firefox");
        fs::create_dir_all(dir.join("browser"))?;
        let search = || find_runtime(std::iter::once(t.0.clone()));
        assert!(
            search()
                .unwrap_err()
                .to_string()
                .contains("Gecko runtime not found")
        );
        fs::write(dir.join("firefox.exe"), b"placeholder")?;
        assert!(search().is_err());
        fs::write(dir.join("browser/omni.ja"), b"placeholder")?;
        assert_eq!(search()?, dir);
        Ok(())
    }
}
