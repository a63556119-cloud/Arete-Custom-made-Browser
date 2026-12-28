use std::path::{Path, PathBuf};

use crate::library::Library;
use serde::{Deserialize, Serialize};

pub const DEFAULT_WIDTH: u32 = 1440;
pub const DEFAULT_HEIGHT: u32 = 900;
pub const MAX_PINS: usize = 8;

/// A user-pinnable site shown on the new tab and in the collapsed rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinSetting {
    pub label: String,
    pub url: String,
    #[serde(default)]
    pub icon: String,
}

impl PinSetting {
    pub fn new(label: &str, url: &str) -> Self {
        let url = normalize_pin_url(url).unwrap_or_else(|_| url.trim().to_string());
        let label = label.trim();
        let label = if label.is_empty() {
            label_from_url(&url)
        } else {
            label.to_string()
        };
        Self {
            label,
            icon: pin_icon_for_url(&url).to_string(),
            url,
        }
    }
}

pub fn default_pins() -> Vec<PinSetting> {
    vec![
        PinSetting {
            label: "YouTube".to_string(),
            url: "https://www.youtube.com/".to_string(),
            icon: "youtube".to_string(),
        },
        PinSetting {
            label: "Reddit".to_string(),
            url: "https://www.reddit.com/".to_string(),
            icon: "reddit".to_string(),
        },
        PinSetting {
            label: "Wikipedia".to_string(),
            url: "https://www.wikipedia.org/".to_string(),
            icon: "wikipedia".to_string(),
        },
        PinSetting {
            label: "LinkedIn".to_string(),
            url: "https://www.linkedin.com/".to_string(),
            icon: "linkedin".to_string(),
        },
        PinSetting::new("Spotify", "https://open.spotify.com/"),
        PinSetting::new("GitHub", "https://github.com/"),
    ]
}

fn default_tabs() -> Vec<String> {
    vec!["arete://newtab".to_string()]
}
fn default_active() -> usize {
    0
}
fn default_width() -> u32 {
    DEFAULT_WIDTH
}
fn default_height() -> u32 {
    DEFAULT_HEIGHT
}
fn default_rail_collapsed() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_tabs")]
    pub tabs: Vec<String>,
    #[serde(default = "default_active")]
    pub active: usize,
    #[serde(default = "default_width")]
    pub window_width: u32,
    #[serde(default = "default_height")]
    pub window_height: u32,
    #[serde(default = "default_pins")]
    pub pins: Vec<PinSetting>,
    #[serde(default)]
    pub clock_24h: bool,
    // The old rail's width preference should not force a floating panel open.
    #[serde(default = "default_rail_collapsed", rename = "auto_hide_tabs")]
    pub rail_collapsed: bool,
    #[serde(default)]
    pub pinned_tabs: usize,
    #[serde(default)]
    pub library: Library,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tabs: default_tabs(),
            active: 0,
            window_width: DEFAULT_WIDTH,
            window_height: DEFAULT_HEIGHT,
            pins: default_pins(),
            clock_24h: false,
            rail_collapsed: true,
            pinned_tabs: 0,
            library: Library::default(),
        }
    }
}

/// Profile directory: `%LOCALAPPDATA%\Arete\FounderEdition\profile`, with a
/// workspace-local fallback when LOCALAPPDATA is unavailable.
pub fn profile_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return PathBuf::from(local)
            .join("Arete")
            .join("FounderEdition")
            .join("profile");
    }
    PathBuf::from(".arete-profile")
}

impl Settings {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("settings.json");
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Settings>(&text) {
                Ok(mut s) => {
                    if s.tabs.is_empty() {
                        s.tabs = default_tabs();
                    }
                    s.active = s.active.min(s.tabs.len().saturating_sub(1));
                    s.sanitize_pins();
                    s
                }
                Err(e) => {
                    log::warn!("profile: ignoring malformed settings.json: {e}");
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    fn sanitize_pins(&mut self) {
        let mut clean = Vec::new();
        for mut pin in std::mem::take(&mut self.pins) {
            if clean.len() >= MAX_PINS {
                break;
            }
            let Ok(url) = normalize_pin_url(&pin.url) else {
                continue;
            };
            pin.url = url;
            if pin.label.trim().is_empty() {
                pin.label = label_from_url(&pin.url);
            } else {
                pin.label = pin.label.trim().to_string();
            }
            if !matches!(
                pin.icon.as_str(),
                "youtube" | "reddit" | "wikipedia" | "linkedin" | "globe"
            ) {
                pin.icon = pin_icon_for_url(&pin.url).to_string();
            }
            clean.push(pin);
        }
        self.pins = clean;
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("settings.json");
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let temp = dir.join(format!("settings-{}.tmp", std::process::id()));
        std::fs::write(&temp, json)?;
        std::fs::rename(temp, path)
    }
}

/// Validate and normalize a pinned-site address. Only http(s) URLs are kept;
/// a bare host name gets an https scheme.
pub fn normalize_pin_url(input: &str) -> Result<String, String> {
    let t = input.trim();
    if t.is_empty() {
        return Err("Enter a website address".to_string());
    }
    let candidate = if t.contains("://") {
        t.to_string()
    } else if !t.chars().any(char::is_whitespace) && t.contains('.') {
        format!("https://{t}")
    } else {
        return Err("Use an http:// or https:// address".to_string());
    };
    if candidate.chars().any(char::is_whitespace) {
        return Err("Address cannot contain spaces".to_string());
    }
    let lower = candidate.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("Pins must use http:// or https://".to_string());
    }
    let host = candidate
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or("")
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    if host.is_empty() {
        return Err("Address needs a host name".to_string());
    }
    arete_network::validate_url(&candidate)
        .map_err(|_| "Enter a valid website address".to_string())?;
    Ok(candidate)
}

/// Derive a short readable label from an address for new pins.
pub fn label_from_url(url: &str) -> String {
    let host = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(url);
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    let host = host.strip_prefix("www.").unwrap_or(host);
    let name = host
        .split('.')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(host);
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Site".to_string(),
    }
}

/// Pick the bundled monochrome symbol for a site address.
pub fn pin_icon_for_url(url: &str) -> &'static str {
    let lower = url.trim().to_ascii_lowercase();
    let host = lower
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&lower)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    let host = host.strip_prefix("www.").unwrap_or(host);
    let matches = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    if matches("youtube.com") || host == "youtu.be" {
        "youtube"
    } else if matches("reddit.com") || host == "redd.it" {
        "reddit"
    } else if matches("wikipedia.org") {
        "wikipedia"
    } else if matches("linkedin.com") {
        "linkedin"
    } else {
        "globe"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("arete-settings-{tag}-{}", std::process::id()))
    }

    #[test]
    fn saved_storage_requires_an_origin_grant_and_respects_quotas() {
        let dir = temp_dir("storage");
        let mut s = Settings::default();
        let site = "https://example.org".to_owned();
        let store = crate::script::Storage::from([("key".into(), "stored".into())]);
        assert!(!s.library.update_storage(site.clone(), store.clone()));
        s.library.scripts.insert(site.clone());
        assert!(s.library.update_storage(site.clone(), store.clone()));
        assert!(
            !s.library
                .update_storage(site.clone(), [("k".into(), "x".repeat(65536))].into())
        );
        s.save(&dir).unwrap();
        let loaded = Settings::load(&dir);
        assert_eq!(loaded.library.site_data[&site], store);
        assert!(!loaded.library.site_data.contains_key("http://example.org"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn roundtrip_settings() {
        let dir = temp_dir("roundtrip");
        let s = Settings {
            library: Library {
                provider: 2,
                reduce_motion: true,
                record_history: false,
                memory_saver: false,
                ..Library::default()
            },
            tabs: vec!["arete://welcome".into(), "https://example.com/".into()],
            active: 1,
            window_width: 1280,
            window_height: 720,
            pins: vec![PinSetting::new("Example", "example.com")],
            clock_24h: true,
            rail_collapsed: false,
            ..Settings::default()
        };
        s.save(&dir).unwrap();
        let loaded = Settings::load(&dir);
        assert_eq!(loaded, s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_expanded_sidebar_starts_hidden_and_can_be_repinned() {
        let mut prefs: Settings = serde_json::from_str(
            r#"{"rail_collapsed":false,"clock_24h":true,"tabs":["https://example.org/"]}"#,
        )
        .unwrap();
        assert!(prefs.rail_collapsed && prefs.clock_24h);
        assert_eq!(prefs.tabs[0], "https://example.org/");
        prefs.rail_collapsed = false;
        let saved = serde_json::to_string(&prefs).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&saved).unwrap(), prefs);
    }

    #[test]
    fn missing_settings_fall_back_to_defaults() {
        let dir = temp_dir("none");
        let s = Settings::load(&dir);
        assert_eq!(s.tabs, vec!["arete://newtab".to_string()]);
        assert_eq!(s.active, 0);
        assert_eq!(s.pins, default_pins());
        assert!(!s.clock_24h);
        assert!(s.rail_collapsed);
    }

    #[test]
    fn legacy_settings_gain_espresso_defaults() {
        let dir = temp_dir("legacy");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"tabs":["arete://newtab"],"active":0,"window_width":1424,"window_height":861}"#,
        )
        .unwrap();
        let s = Settings::load(&dir);
        assert_eq!(s.window_width, 1424);
        assert_eq!(s.pins, default_pins());
        assert_eq!(s.pins[0].label, "YouTube");
        assert!(s.rail_collapsed);
        assert!(!s.clock_24h);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_pins_and_empty_pin_list_survive_reload() {
        let dir = temp_dir("pins");
        let mut s = Settings {
            pins: Vec::new(),
            ..Settings::default()
        };
        s.save(&dir).unwrap();
        assert!(Settings::load(&dir).pins.is_empty());

        s.pins = vec![
            PinSetting::new("Rust", "https://www.rust-lang.org/"),
            PinSetting::new("", "news.ycombinator.com"),
        ];
        s.save(&dir).unwrap();
        let loaded = Settings::load(&dir);
        assert_eq!(loaded.pins.len(), 2);
        assert_eq!(loaded.pins[0].label, "Rust");
        assert_eq!(loaded.pins[0].icon, "globe");
        assert_eq!(loaded.pins[1].url, "https://news.ycombinator.com");
        assert_eq!(loaded.pins[1].label, "News");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pin_url_validation_accepts_only_http_s() {
        assert_eq!(
            normalize_pin_url(" example.com/path ").unwrap(),
            "https://example.com/path"
        );
        assert_eq!(
            normalize_pin_url("http://localhost:8080").unwrap(),
            "http://localhost:8080"
        );
        assert!(normalize_pin_url("").is_err());
        assert!(normalize_pin_url("javascript:alert(1)").is_err());
        assert!(normalize_pin_url("ftp://example.com").is_err());
        assert!(normalize_pin_url("arete://welcome").is_err());
        assert!(normalize_pin_url("not a url").is_err());
        assert!(normalize_pin_url("https://").is_err());
    }

    #[test]
    fn pin_icons_and_labels_follow_host() {
        assert_eq!(
            pin_icon_for_url("https://m.youtube.com/watch?v=1"),
            "youtube"
        );
        assert_eq!(pin_icon_for_url("https://old.reddit.com/"), "reddit");
        assert_eq!(
            pin_icon_for_url("https://en.wikipedia.org/wiki/Rust"),
            "wikipedia"
        );
        assert_eq!(
            pin_icon_for_url("https://www.linkedin.com/feed/"),
            "linkedin"
        );
        assert_eq!(pin_icon_for_url("https://example.com/"), "globe");
        assert_eq!(label_from_url("https://www.example.com/x"), "Example");
        assert_eq!(PinSetting::new("  ", "youtube.com").label, "Youtube");
    }
}
