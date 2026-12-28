//! Internal settings document. Actions are dispatched only from arete://settings.
use super::{App, Library, motion};
use std::fmt::Write;

const SECTIONS: &[(&str, &str)] = &[
    ("●", "Your profile"),
    ("◆", "Passwords and autofill"),
    ("◈", "Privacy and security"),
    ("◴", "Performance"),
    ("◐", "Appearance"),
    ("⌕", "Search engine"),
    ("□", "Default browser"),
    ("↻", "On startup"),
    ("Aa", "Languages"),
    ("↓", "Downloads"),
    ("◎", "Accessibility"),
    ("⚙", "System"),
    ("↶", "Reset settings"),
    ("◇", "Extensions"),
    ("i", "About Arete"),
];
const PROVIDERS: [&str; 4] = ["DuckDuckGo HTML", "Bing", "Google", "Wikipedia"];
const STYLE: &str = r#"<style>
body{margin:0;background-color:#1b1c1f;color:#eef0f4;font-family:Segoe UI,sans-serif;font-size:15px}
main{display:flex;align-items:flex-start;gap:40px;max-width:1070px;margin:24px auto;padding:0 20px}
aside{display:block;width:248px;flex-shrink:0}
section{display:block;flex:1;min-width:0}
h1{font-size:23px;margin:0 0 20px 12px}
h2{font-size:21px;margin:0 0 20px 0}
p{color:#bbc3d1;line-height:1.5;margin:12px 0 20px 0}
a{display:block;text-decoration:none;color:#edefef;font-size:14px;padding:10px 14px;margin:2px 0;border-radius:12px}
.current{background-color:#324662;color:#d3e6ff}
.divider{height:1px;background-color:#383b41;margin:10px 4px}
.card{display:block;background-color:#26282c;padding:18px;margin:0 0 16px 0;border-radius:16px}
.action{background-color:#32353b;color:#bbdaff;padding:14px 16px;margin:5px 0}
.back{display:none}
@media(max-width:720px){main{display:block;padding:0 12px;margin:16px auto}aside{display:none}section{display:block}.back{display:block;color:#a9cfff;margin-bottom:12px}.index{display:block}.index aside{display:block}.index section{display:none}}
</style>"#;

fn state(enabled: bool) -> &'static str {
    if enabled { "On" } else { "Off" }
}
fn document(
    lib: &Library,
    section: usize,
    profile: &str,
    clock: bool,
    rules: usize,
    pending: bool,
) -> String {
    let title = SECTIONS.get(section).map_or("Settings", |pair| pair.1);
    let class = if section == SECTIONS.len() {
        "index"
    } else {
        "detail"
    };
    let mut html = format!(
        "<!doctype html><html><head><title>Settings</title>{STYLE}</head><body><div style='padding:8px 20px;background:#252831'><a style='color:#bbdaff' href='action:leave-panel'>‹  Return to previous tab</a></div><main class='{class}'><aside><h1>Settings</h1>"
    );
    for (id, (icon, name)) in SECTIONS.iter().enumerate() {
        if id == 8 || id == 13 {
            html.push_str("<div class='divider'></div>");
        }
        let selected = if id == section { "current" } else { "nav" };
        let _ = write!(
            html,
            "<a href='action:section-{id}' class='{selected}'>{icon}　 {name}</a>"
        );
    }
    let _ = write!(
        html,
        "</aside><section><a class='back' href='action:section-{}'>‹ All settings</a><h2>{title}</h2><div class='card'>",
        SECTIONS.len()
    );
    let mut row = |key: &str, name: &str| {
        if key.is_empty() {
            let _ = write!(html, "<p>{name}</p>");
        } else {
            let _ = write!(html, "<a class='action' href='action:{key}'>{name}</a>");
        }
    };
    match section {
        0 => {
            row("", profile);
            row(
                "bookmarks",
                &format!("Bookmarks  ·  {}", lib.bookmarks.len()),
            );
            row(
                "history",
                &format!("History  ·  {} pages", lib.history.len()),
            );
            row("customize", "Edit pinned sites");
        }
        1 => {
            row(
                "",
                "On an HTTPS sign-in form, focus a password field and open the menu to save or fill a password. These commands are unavailable in private windows.",
            );
            row("credentials", "Open Windows Credential Manager");
        }
        2 => {
            row(
                "record",
                &format!("Record browsing history  ·  {}", state(lib.record_history)),
            );
            row("history", "Review or delete history");
            row("clear-data", "Clear cookies, cache and site storage");
            row(
                "",
                &format!(
                    "{} JavaScript permissions  ·  {} Shields exceptions",
                    lib.scripts.len(),
                    lib.exceptions.len()
                ),
            );
            row("reset-permissions", "Reset site permissions");
            row(
                "",
                &format!("Shields uses built-in rules and {rules} additional blocked domains."),
            );
            row("update-rules", "Update Shields blocklist");
        }
        3 => {
            row(
                "",
                "Suspend inactive background tabs to reduce memory use. Suspended pages reload when selected.",
            );
            row(
                "memory",
                &format!("Memory saver  ·  {}", state(lib.memory_saver)),
            );
        }
        4 => {
            row("", "New tab");
            row(
                "scenic",
                if lib.scenic {
                    "Wallpaper  ·  Scenic"
                } else {
                    "Wallpaper  ·  Espresso"
                },
            );
            row(
                "wallpaper",
                &format!("Dim wallpaper  ·  {}", state(lib.dim_wallpaper)),
            );
            row("clock", &format!("24-hour clock  ·  {}", state(clock)));
            row("customize", "Customize shortcuts and wallpaper");
            row("section-10", "Motion and accessibility");
        }
        5 => {
            row(
                "",
                "Choose a provider for searches from the address bar and new tabs.",
            );
            for (i, name) in PROVIDERS.iter().enumerate() {
                let selected = if lib.provider as usize == i {
                    "●"
                } else {
                    "○"
                };
                row(&format!("provider-{i}"), &format!("{selected}   {name}"));
            }
            row(
                "",
                "Use !b, !g or !w before a query to override this choice once.",
            );
        }
        6 => {
            row(
                "",
                "Windows manages default apps. Portable builds do not register Arete as a system browser.",
            );
            row("defaults", "Open Windows default apps");
        }
        7 => {
            row(
                "",
                "Choose what appears when you start Arete with your saved session.",
            );
            row(
                "startup",
                if lib.restore_active {
                    "Start on last active tab  ·  On"
                } else {
                    "Start on last active tab  ·  Off"
                },
            );
        }
        8 => {
            row("", "Arete interface  ·  English");
            row("languages", "Windows language settings");
        }
        9 => {
            row("", "Files are saved in your Downloads folder.");
            row("downloads", "Download history");
            row("folder", "Open Downloads folder");
        }
        10 => {
            row(
                "",
                "Windows reduced motion takes precedence. Use Ctrl + and Ctrl − to adjust page size, or Ctrl 0 to reset.",
            );
            row(
                "motion",
                &format!("Reduce motion  ·  {}", state(lib.reduce_motion)),
            );
            row("zoom-reset", "Reset zoom to 100%");
        }
        11 => {
            row("", "Windows display scaling is applied automatically.");
            row("display", "Open display settings");
            row("section-3", "Manage background tabs");
        }
        12 => {
            row(
                "",
                "Reset appearance, search, startup, performance, history recording and motion preferences. Keep your bookmarks, permissions, passwords and saved data.",
            );
            if pending {
                row("confirm", "Confirm reset");
                row("cancel", "Cancel");
            } else {
                row("reset", "Reset preferences…");
            }
        }
        13 => {
            row(
                "",
                "Manage local content filters and their site permissions.",
            );
            row("extensions", "Manage Arete extensions");
        }
        14 => {
            row(
                "",
                &format!("Arete  ·  {}  ·  Native engine", env!("CARGO_PKG_VERSION")),
            );
            row("welcome", "About this build");
        }
        _ => row("", "Choose a category."),
    }
    html.push_str("</div></section></main></body></html>");
    html
}

impl App {
    pub(super) fn settings_html(&self) -> String {
        let profile = if self.private {
            "Private window. Preferences last for this session."
        } else if self.secondary {
            "Secondary window. Changes stay in this window."
        } else {
            "Local profile on this device."
        };
        document(
            &self.library,
            self.settings_section,
            profile,
            self.clock_24h,
            self.rule_count,
            self.reset_pending,
        )
    }
    pub(super) fn preference_action(&mut self, key: &str) -> bool {
        let confirmed = self.reset_pending;
        self.reset_pending = false;
        if let Some(id) = key
            .strip_prefix("section-")
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|id| *id <= SECTIONS.len())
        {
            self.settings_section = id;
            self.browser.tabs[self.browser.active].scroll_y = 0.;
            return true;
        }
        if let Some(id) = key
            .strip_prefix("provider-")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|id| (*id as usize) < PROVIDERS.len())
        {
            self.library.provider = id;
            self.browser.provider = id;
            return true;
        }
        match key {
            "memory" => self.library.memory_saver = !self.library.memory_saver,
            "record" => self.library.record_history = !self.library.record_history,
            "clock" => self.toggle_clock_format(),
            "motion" => self.library.reduce_motion = !self.library.reduce_motion,
            "zoom-reset" => self.set_zoom(1.),
            "reset" => self.reset_pending = true,
            "cancel" => {}
            "confirm" if confirmed && self.settings_section == 12 => {
                let lib = &mut self.library;
                lib.scenic = true;
                lib.dim_wallpaper = false;
                lib.provider = 0;
                lib.record_history = true;
                lib.memory_saver = true;
                lib.reduce_motion = false;
                lib.restore_active = false;
                self.browser.provider = 0;
                self.clock_24h = super::settings::Settings::default().clock_24h;
                self.set_zoom(1.);
                self.notify("Preferences reset");
            }
            "history" | "bookmarks" | "extensions" | "downloads" | "welcome" => {
                self.open_internal(&format!("arete://{key}"))
            }
            "credentials" | "defaults" | "display" | "languages" => {
                let (exe, args): (&str, &[&str]) = match key {
                    "credentials" => ("control.exe", &["/name", "Microsoft.CredentialManager"]),
                    "defaults" => ("explorer.exe", &["ms-settings:defaultapps"]),
                    "display" => ("explorer.exe", &["ms-settings:display"]),
                    _ => ("explorer.exe", &["ms-settings:regionlanguage"]),
                };
                if let Err(err) = std::process::Command::new(exe).args(args).spawn() {
                    self.notify(&err.to_string());
                }
            }
            _ => return false,
        }
        if matches!(key, "motion" | "confirm") {
            self.reduced_motion = self.library.reduce_motion || motion::reduced_motion();
            self.travel.set_reduced(self.reduced_motion);
        }
        true
    }
}

#[test]
fn preferences_reflow_and_keep_click_targets() {
    use arete_layout::{Viewport, layout_document};
    let lib = Library::default();
    let mut fonts = cosmic_text::FontSystem::new();
    for width in [360., 720., 721., 1024., 1440.] {
        for section in 0..=SECTIONS.len() {
            let doc =
                arete_html::parse(&document(&lib, section, "Local profile", false, 100, false));
            let sheets = arete_css::collect_style_sheets(&doc);
            let styles = arete_css::compute_for_viewport(&doc, &sheets, width, 768.);
            let page = layout_document(
                &doc,
                &styles,
                Viewport {
                    width,
                    height: 768.,
                },
                &mut fonts,
            );
            for link in &page.links {
                assert!(
                    link.rect.x >= -0.01 && link.rect.right() <= width + 0.01,
                    "{width} {section} {link:?}"
                );
            }
            let has = |key: &str| {
                page.links
                    .iter()
                    .any(|l| l.href == key && l.rect.w > 0. && l.rect.h > 0.)
            };
            if width > 720. || section == SECTIONS.len() {
                for i in 0..SECTIONS.len() {
                    assert!(has(&format!("action:section-{i}")), "{width} {section} {i}");
                }
            } else {
                assert!(has("action:section-15"), "{width} {section}");
            }
            if section == 4 {
                assert!(has("action:clock"));
            }
        }
    }
}
