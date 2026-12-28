//! The profile library and privileged pages. Never interpret action URLs
//! received from a fetched document, a redirect, or address-bar input.
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

use arete_network::Url;
use serde::{Deserialize, Serialize};

use crate::pages::{escape_html as esc, shell};
use crate::settings::PinSetting;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub bookmarks: Vec<PinSetting>,
    pub history: Vec<PinSetting>,
    pub downloads: Vec<String>,
    pub exceptions: BTreeSet<String>,
    pub scripts: BTreeSet<String>,
    pub site_data: std::collections::HashMap<String, crate::script::Storage>,
    pub grants: BTreeSet<String>,
    pub dim_wallpaper: bool,
    pub restore_active: bool,
    pub closed: Vec<String>,
    /// Cinematic landing environments are on by default; Espresso artwork
    /// remains available as an optional theme.
    pub scenic: bool,
    /// Last settled environment (0..=2).
    pub scene: usize,
    pub reduce_motion: bool,
    pub memory_saver: bool,
    pub record_history: bool,
    pub provider: u8,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            bookmarks: Vec::new(),
            history: Vec::new(),
            downloads: Vec::new(),
            exceptions: BTreeSet::new(),
            scripts: BTreeSet::new(),
            site_data: std::collections::HashMap::new(),
            grants: BTreeSet::new(),
            dim_wallpaper: false,
            restore_active: false,
            closed: Vec::new(),
            scenic: true,
            scene: 0,
            reduce_motion: false,
            memory_saver: true,
            record_history: true,
            provider: 0,
        }
    }
}

#[derive(Deserialize)]
pub struct Extension {
    name: String,
    origin: String,
    hide: Vec<String>,
}

pub fn origin(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    matches!(u.scheme(), "https" | "http").then(|| u.origin().ascii_serialization())
}

pub fn toggle(set: &mut BTreeSet<String>, key: String) {
    if !set.remove(&key) {
        set.insert(key);
    }
}

impl Extension {
    pub fn load(dir: &Path) -> Vec<Self> {
        let Ok(files) = dir.join("extensions").read_dir() else {
            return vec![];
        };
        let mut extensions = files
            .flatten()
            .take(64)
            .filter_map(|file| {
                if !file.file_type().ok()?.is_file()
                    || file.path().extension()? != "json"
                    || file.metadata().ok()?.len() > 65536
                {
                    return None;
                }
                let ext: Self = serde_json::from_slice(&std::fs::read(file.path()).ok()?).ok()?;
                if ext.name.is_empty()
                    || ext.name.len() > 80
                    || origin(&ext.origin).as_ref() != Some(&ext.origin)
                    || ext.hide.is_empty()
                    || ext.hide.len() > 64
                    || !ext.hide.iter().all(|s| {
                        s.len() <= 128
                            && s.len() > 1
                            && s.starts_with(['.', '#'])
                            && s[1..]
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    })
                {
                    return None;
                }
                Some(ext)
            })
            .collect::<Vec<_>>();
        extensions.sort_by_cached_key(Self::permission);
        extensions
    }

    pub fn permission(&self) -> String {
        serde_json::to_string(&(&self.name, &self.origin, &self.hide)).unwrap()
    }

    pub fn sheet(&self, url: &str, library: &Library) -> Option<arete_css::Stylesheet> {
        if origin(url)? != self.origin || !library.grants.contains(&self.permission()) {
            return None;
        }
        Some(arete_css::parse_stylesheet(&format!(
            "{} {{ display:none !important }}",
            self.hide.join(",")
        )))
    }
}

impl Library {
    pub fn update_storage(&mut self, site: String, data: crate::script::Storage) -> bool {
        if !self.scripts.contains(&site) {
            return false;
        }
        if data.is_empty() {
            return self.site_data.remove(&site).is_some();
        }
        if (self.site_data.len() >= 128 && !self.site_data.contains_key(&site))
            || data.len() > 1024
            || data.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > 65536
            || self.site_data.get(&site) == Some(&data)
        {
            return false;
        }
        self.site_data.insert(site, data);
        true
    }

    pub fn visit(&mut self, url: &str, title: &str) {
        if arete_network::validate_url(url).is_err() || url.len() > 4096 {
            return;
        }
        self.history.retain(|v| v.url != url);
        self.history.insert(
            0,
            PinSetting::new(&title.chars().take(160).collect::<String>(), url),
        );
        self.history.truncate(500);
    }

    pub fn suggest(&self, pins: &[PinSetting], query: &str) -> Vec<String> {
        let query = query.trim().to_lowercase();
        let mut results = Vec::new();
        if query.is_empty() {
            return results;
        }
        for link in self.bookmarks.iter().chain(pins).chain(&self.history) {
            if (link.url.to_lowercase().contains(&query)
                || link.label.to_lowercase().contains(&query))
                && !results.contains(&link.url)
            {
                results.push(link.url.clone());
                if results.len() == 5 {
                    break;
                }
            }
        }
        results
    }

    pub fn page(&self, url: &str, extensions: &[Extension], private: bool) -> Option<String> {
        let mut body = String::new();
        let action = |key: &str, label: &str| {
            format!("<a class=\"link\" href=\"action:{key}\">{}</a>", esc(label))
        };
        let title = match url {
            "arete://history" | "arete://bookmarks" => {
                let history = url.ends_with("history");
                let list = if history {
                    &self.history
                } else {
                    &self.bookmarks
                };
                if list.is_empty() {
                    body.push_str(if history {
                        "<p>No pages visited yet.</p>"
                    } else {
                        "<p>Use the star or Ctrl+D on a website to save it here.</p>"
                    });
                }
                if history && !list.is_empty() {
                    body.push_str(&action("clear-history", "Clear browsing history"));
                }
                for (index, link) in list.iter().enumerate() {
                    if arete_network::validate_url(&link.url).is_err() {
                        continue;
                    }
                    let _ = write!(
                        body,
                        "<div class=\"entry\"><a class=\"entry-link\" href=\"{}\">{}<br><small>{}</small></a><a class=\"remove\" href=\"action:remove-{index}\">Remove</a></div>",
                        esc(&link.url),
                        esc(&link.label),
                        esc(&link.url)
                    );
                }
                if history { "History" } else { "Bookmarks" }
            }
            "arete://downloads" => {
                body.push_str(&action("folder", "Open Downloads folder"));
                if self.downloads.is_empty() {
                    body.push_str("<p>Use Ctrl+S on a page or file to save a copy.</p>");
                } else {
                    body.push_str(&action("clear-downloads", "Clear list · keep files"));
                    for file in &self.downloads {
                        let _ = write!(body, "<p>{}</p>", esc(file));
                    }
                }
                "Downloads"
            }
            "arete://extensions" => {
                body.push_str("<p class=\"lede\">Arete extensions can hide selected elements on one site. They cannot run code or read page data.</p>");
                if !private {
                    body.push_str(&action("extensions-folder", "Open extensions folder"));
                    body.push_str(&action("rescan", "Reload local extensions"));
                    for (i, ext) in extensions.iter().enumerate() {
                        let on = self.grants.contains(&ext.permission());
                        let _ = write!(
                            body,
                            "<h2>{}</h2><p>{} · Hide {}</p>",
                            esc(&ext.name),
                            esc(&ext.origin),
                            esc(&ext.hide.join(", "))
                        );
                        body.push_str(&action(
                            &format!("grant-{i}"),
                            if on {
                                "Revoke permission"
                            } else {
                                "Allow on this origin"
                            },
                        ));
                    }
                    if extensions.is_empty() {
                        body.push_str("<p>No extensions installed. Add an Arete JSON manifest to the folder, then reload.</p>");
                    }
                } else {
                    body.push_str("<p>Extensions are off in private windows.</p>");
                }
                "Extensions"
            }
            _ => return None,
        };
        Some(shell(
            title,
            &format!(
                "<a class='link' href='action:leave-panel'>‹ Return to previous tab</a><h1>{title}</h1>{body}"
            ),
        ))
    }
}
