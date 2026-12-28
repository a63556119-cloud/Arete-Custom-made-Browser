use super::*;
use arete_ui::MenuItem;
use web::ImageSource;

impl App {
    pub(super) fn notify(&mut self, text: &str) {
        self.notice = Some((text.to_owned(), Instant::now() + Duration::from_secs(3)));
        self.request_redraw();
    }

    pub(super) fn load_rules(&mut self, force: bool) {
        if self.updating_rules {
            return;
        }
        let path = self.profile_dir.join("shields.txt");
        let session = self.network.clone();
        let private = self.private;
        let proxy = self.proxy.clone();
        self.updating_rules = true;
        thread::spawn(move || {
            let mut n = 0;
            let refresh = force
                || !private
                    && path
                        .metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_none_or(|dt| dt.as_secs() > 7 * 86400);
            if refresh
                && let Ok(response) = arete_network::fetch(
                    "https://raw.githubusercontent.com/hagezi/dns-blocklists/main/wildcard/light-onlydomains.txt",
                    &FetchOptions::default(),
                )
                && response.is_success()
                && response.body.len() > 100_000
                && response.body.starts_with(b"# Title: HaGeZi")
            {
                n = session.set_rules(&response.text());
                if !private && n > 0 {
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&path, response.body);
                }
            }
            if n == 0
                && !force
                && let Ok(text) = std::fs::read_to_string(path)
            {
                n = session.set_rules(&text);
            }
            log::info!("Shields: {n} list domains");
            let _ = proxy.send_event(UserEvent::Rules(n));
        });
    }

    pub(super) fn resource_page(&self, nav: u64) -> Option<(Url, bool)> {
        let tab = self.browser.tabs.iter().find(|t| t.doc_nav == nav)?;
        let page = Url::parse(&tab.url).ok()?;
        let shields = !self
            .library
            .exceptions
            .contains(&page.origin().ascii_serialization());
        Some((page, shields))
    }

    pub(super) fn document_ready(&mut self, nav: u64) {
        let viewport = self.layout().viewport;
        let screen = (
            viewport.w.max(1.),
            viewport.h.max(1.),
            self.scale().clamp(0.5, 4.),
        );
        let Some((page, shields)) = self.resource_page(nav) else {
            return;
        };
        let site = page.origin().ascii_serialization();
        let scripting = self.library.scripts.contains(&site)
            && self
                .browser
                .tabs
                .iter()
                .any(|tab| tab.doc_nav == nav && script::eligible(tab));
        if self.browser.follow_refresh(nav, scripting) {
            return;
        }
        let Some(tab) = self
            .browser
            .tabs
            .iter_mut()
            .find(|t| t.doc_nav == nav && t.web.response.is_some())
        else {
            return;
        };
        if self.library.record_history {
            self.library.visit(&tab.url, &tab.title);
        }
        if !self.extensions.is_empty() && tab.web.html {
            tab.web.extensions = self
                .extensions
                .iter()
                .filter_map(|ext| ext.sheet(&tab.url, &self.library))
                .collect();
            tab.rebuild_sheets();
        }
        if scripting {
            tab.web.script = script::Handle::start(
                tab,
                screen,
                self.network.clone(),
                self.library
                    .site_data
                    .get(&site)
                    .cloned()
                    .unwrap_or_default(),
                shields,
                self.proxy.clone(),
            );
        }
        for (id, source) in tab.web.images_to_load(&tab.doc, &tab.url, screen) {
            self.queue.push_back(FetchJob::Asset(nav, id, source));
        }
    }

    pub(super) fn start_asset(
        &mut self,
        nav: u64,
        id: AssetId,
        source: ImageSource,
        key: JobKey,
        cancel: Arc<AtomicBool>,
    ) {
        let Some((page, shields)) = self.resource_page(nav) else {
            return;
        };
        let network = self.network.clone();
        let proxy = self.proxy.clone();
        let options = FetchOptions::default().with_cancel(cancel.clone());
        let job = thread::Builder::new()
            .name("arete-resource".into())
            .stack_size(6 * 1024 * 1024)
            .spawn(move || {
                let fetch = |url: &str| {
                    network
                        .request(
                            url,
                            &options,
                            Request::Resource {
                                page: &page,
                                shields,
                            },
                            None,
                        )
                        .ok()
                        .filter(|r| r.is_success())
                };
                if let ImageSource::Media(src) = source {
                    let media = fetch(&src).map(Arc::new);
                    let _ = proxy.send_event(UserEvent::Media(nav, id, media));
                    return;
                }
                let decode = |bytes: &[u8]| {
                    if options.is_cancelled() {
                        None
                    } else {
                        web::decode_image(bytes, id == AssetId::Node(NodeId(0)))
                    }
                };
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match source {
                        ImageSource::Document(response) => decode(&response.body),
                        ImageSource::Svg(svg) => decode(svg.as_bytes()),
                        ImageSource::Url(src) if src.starts_with("data:image/") => {
                            let (bytes, _) = data_url::DataUrl::process(&src)
                                .ok()?
                                .decode_to_vec()
                                .ok()?;
                            decode(&bytes)
                        }
                        ImageSource::Url(src) => decode(&fetch(&src)?.body),
                        ImageSource::Media(_) => None,
                    }))
                    .unwrap_or(None);
                let _ = proxy.send_event(UserEvent::Asset(nav, id, result));
            });
        if job.is_ok() {
            self.inflight.insert(key, cancel);
        }
    }

    pub(super) fn install_image(&mut self, nav: u64, node: AssetId, image: DecodedImage) {
        if self.textures.values().sum::<usize>() + image.rgba.len() > 96 * 1024 * 1024 {
            return;
        }
        let active = self.browser.active_tab().doc_nav == nav;
        let Some(tab) = self.browser.tabs.iter_mut().find(|t| t.doc_nav == nav) else {
            return;
        };
        let Some(ws) = self.window.as_mut() else {
            return;
        };
        let Some(node) = tab.web.current_asset(node) else {
            return;
        };
        let id = self.next_texture;
        self.next_texture += 1;
        if ws
            .renderer
            .set_image(id, image.width, image.height, &image.rgba)
            .is_err()
        {
            return;
        }
        self.textures.insert(id, image.rgba.len());
        tab.web.images.insert(
            node,
            web::Texture {
                id,
                width: image.width,
                height: image.height,
            },
        );
        let favicon = node == AssetId::Node(tab.doc.root());
        if let AssetId::Node(id) = node
            && tab.web.needs_intrinsic_size(id)
        {
            tab.invalidate_layout();
        }
        if active || favicon {
            self.request_redraw();
        }
    }

    pub(super) fn prune_images(&mut self) {
        let Some(ws) = self.window.as_mut() else {
            return;
        };
        let live = self
            .browser
            .tabs
            .iter()
            .flat_map(|t| t.web.images.values().map(|img| img.id))
            .collect::<std::collections::HashSet<_>>();
        self.textures.retain(|id, _| {
            if live.contains(id) {
                true
            } else {
                ws.renderer.remove_image(*id);
                false
            }
        });
    }

    pub(super) fn open_internal(&mut self, url: &str) {
        self.menu_open = false;
        self.unfocus_all_fields();
        self.browser.open_panel(url);
        self.after_action();
    }

    pub(super) fn refresh_internal(&mut self) {
        let tab = &mut self.browser.tabs[self.browser.active];
        if self.internal == Some(tab.doc_nav) || !tab.url.starts_with("arete://") {
            return;
        }
        self.internal = Some(tab.doc_nav);
        let html = if tab.url == "arete://settings" {
            Some(self.settings_html())
        } else {
            self.library.page(&tab.url, &self.extensions, self.private)
        };
        if let Some(html) = html {
            let tab = &mut self.browser.tabs[self.browser.active];
            tab.render_html(&html, &tab.url.clone(), tab.doc_nav);
        }
    }

    fn internal_action(&mut self, key: &str) {
        if key == "leave-panel" && self.browser.active_tab().url.starts_with("arete://") {
            self.browser.leave_panel();
            return;
        }
        if self.browser.active_tab().url == "arete://settings" && self.preference_action(key) {
            self.internal = None;
            return;
        }
        let tab = self.browser.active_tab();
        if key == "save" && !tab.web.html {
            self.save_download();
            return;
        }
        let url = tab.url.as_str();
        if !url.starts_with("arete://") {
            return;
        }
        match (url, key) {
            ("arete://settings", "customize") => self.open_customize(None),
            ("arete://settings", "wallpaper") => {
                self.library.dim_wallpaper = !self.library.dim_wallpaper;
            }
            ("arete://settings", "scenic") => {
                self.library.scenic = !self.library.scenic;
            }
            ("arete://settings", "startup") => {
                self.library.restore_active = !self.library.restore_active;
            }
            ("arete://settings", "clear-data") => {
                self.network.clear();
                self.library.site_data.clear();
                for tab in &mut self.browser.tabs {
                    tab.web.script = None;
                }
                self.notify("Site data cleared");
            }
            ("arete://settings", "update-rules") => {
                self.load_rules(true);
                self.notify("Updating Shields…");
            }
            ("arete://settings", "reset-permissions") => {
                self.library.exceptions.clear();
                self.library.scripts.clear();
                for tab in &mut self.browser.tabs {
                    tab.web.script = None;
                }
            }
            ("arete://history", "clear-history") => self.library.history.clear(),
            ("arete://downloads", "clear-downloads") => self.library.downloads.clear(),
            ("arete://extensions", "rescan") if !self.private => {
                self.extensions = Extension::load(&self.profile_dir)
            }
            ("arete://downloads" | "arete://settings", "folder")
            | ("arete://extensions", "extensions-folder") => {
                let path = if key == "folder" {
                    platform::downloads()
                } else {
                    Ok(self.profile_dir.join("extensions"))
                };
                if let Err(e) = path.and_then(|dir| {
                    std::fs::create_dir_all(&dir)?;
                    std::process::Command::new("explorer.exe")
                        .arg(dir)
                        .spawn()
                        .map(|_| ())
                }) {
                    self.notify(&e.to_string());
                }
            }
            ("arete://extensions", _) if !self.private => {
                if let Some(ext) = key
                    .strip_prefix("grant-")
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| self.extensions.get(i))
                {
                    library::toggle(&mut self.library.grants, ext.permission());
                }
            }
            ("arete://bookmarks" | "arete://history", _) => {
                let list = if url.ends_with("history") {
                    &mut self.library.history
                } else {
                    &mut self.library.bookmarks
                };
                if let Some(index) = key
                    .strip_prefix("remove-")
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&i| i < list.len())
                {
                    list.remove(index);
                }
            }
            _ => return,
        }
        self.internal = None;
    }

    pub(super) fn save_download(&mut self) {
        let Some(response) = self.browser.active_tab().web.response.clone() else {
            self.notify("Open a web page or file to save");
            return;
        };
        if self.saving {
            return;
        }
        self.saving = true;
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let result = platform::downloads()
                .and_then(|dir| platform::save(&dir, &response))
                .map_err(|e| e.to_string());
            let _ = proxy.send_event(UserEvent::Download(result));
        });
    }

    pub(super) fn configure_menu(&self, layout: &mut ChromeLayout) {
        use MenuItem::*;
        let tab = self.browser.active_tab();
        let mut items = if self.context.is_some() {
            vec![PinTab, Duplicate, Reload, CloseTab, Reopen]
        } else {
            MenuItem::ALL.to_vec()
        };
        items.retain(|item| match item {
            Compatibility => !self.private && origin(&tab.url).is_some(),
            Save => tab.web.response.is_some(),
            SimpleView => tab.web.html,
            Shields => origin(&tab.url).is_some(),
            Script => {
                tab.web.html
                    && (tab.url.starts_with("https://")
                        || Url::parse(&tab.url).is_ok_and(|p| {
                            matches!(p.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
                        }))
            }
            Reopen => !self.browser.closed.is_empty(),
            _ => true,
        });
        if !self.private
            && tab.url.starts_with("https://")
            && tab.web.focus.is_some_and(|id| {
                tab.doc
                    .attr(id, "type")
                    .is_some_and(|t| t.eq_ignore_ascii_case("password"))
            })
        {
            items.extend([SavePassword, FillPassword]);
        }
        if self.context.is_some() {
            layout.menu_items(self.context, &items)
        } else {
            layout.grouped_menu(&items, self.menu_offset, self.zoom, self.private)
        }
    }

    pub(super) fn extra_action(&mut self, item: MenuItem) {
        use MenuItem::*;
        let idx = self.browser.active;
        let url = self.browser.active_tab().url.clone();
        match item {
            Compatibility if !self.private && origin(&url).is_some() => {
                let target = self.browser.active_tab().original_web_target();
                let launched = std::env::current_exe().and_then(|mut path| {
                    path.pop();
                    path.push("Arete-Web.exe");
                    std::process::Command::new(path).arg(target).spawn()
                });
                match launched {
                    Ok(_) => self.notify("Starting Arete Web…"),
                    Err(e) => self.notify(&format!("Cannot open Arete Web: {e}")),
                }
            }
            Private => {
                if let Err(e) = std::env::current_exe()
                    .and_then(|exe| std::process::Command::new(exe).arg("--private").spawn())
                {
                    self.notify(&e.to_string());
                }
            }
            History => self.open_internal("arete://history"),
            Bookmarks => self.open_internal("arete://bookmarks"),
            Downloads => self.open_internal("arete://downloads"),
            Settings | Profile | Passwords | Privacy => {
                self.settings_section = match item {
                    Passwords => 1,
                    Privacy => 2,
                    Settings => 4,
                    _ => 0,
                };
                self.reset_pending = false;
                self.open_internal("arete://settings");
            }
            Extensions => self.open_internal("arete://extensions"),
            Save => self.save_download(),
            SimpleView => {
                let tab = &mut self.browser.tabs[idx];
                if tab.web.html {
                    tab.web.simple = !tab.web.simple;
                    tab.invalidate_layout();
                    let on = tab.web.simple;
                    self.notify(if on {
                        "Simple view on · F9 to restore"
                    } else {
                        "Page styles restored"
                    });
                }
            }
            Reopen => {
                self.browser.reopen_closed();
                self.after_action();
            }
            PinTab => {
                self.browser.toggle_pinned(idx);
                self.reveal_active();
                self.after_action();
            }
            Duplicate => {
                self.browser.new_tab(&url);
                self.after_action();
            }
            Shields | Script => {
                if let Some(site) = origin(&url) {
                    if item == Script {
                        library::toggle(&mut self.library.scripts, site.clone());
                        for tab in &mut self.browser.tabs {
                            if origin(&tab.url).as_ref() == Some(&site) {
                                tab.web.script = None;
                            }
                        }
                    } else {
                        library::toggle(&mut self.library.exceptions, site.clone());
                    }
                    if item == Script && self.library.scripts.contains(&site) {
                        self.browser.retry_with_scripts();
                        self.notify("JavaScript allowed for this site");
                    } else {
                        self.browser.reload();
                    }
                    self.after_action();
                }
            }
            SavePassword | FillPassword if !self.private => {
                let tab = &mut self.browser.tabs[idx];
                if let Some(id) = tab.web.focus
                    && tab
                        .doc
                        .attr(id, "type")
                        .is_some_and(|s| s.eq_ignore_ascii_case("password"))
                    && let Some(site) = origin(&url)
                {
                    let password = tab.input_value(id);
                    match platform::password(
                        &site,
                        (item == SavePassword).then_some(password.as_str()),
                    ) {
                        Ok(_) if item == SavePassword => {
                            self.notify("Stored in Windows Credential Manager")
                        }
                        Ok(value) => {
                            tab.set_value(id, &value);
                            self.request_redraw();
                        }
                        Err(e) => self.notify(&e.to_string()),
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn reveal_active(&mut self) {
        let layout = self.layout();
        let clip = layout.sidebar_content_clip();
        if let Some(t) = layout.tabs.get(self.browser.active) {
            self.sidebar_scroll +=
                (t.row.bottom() - clip.bottom() + 4.).max(0.) + (t.row.y - clip.y - 4.).min(0.);
            self.clamp_sidebar_scroll();
        }
    }

    pub(super) fn suggestions(&self) -> Vec<String> {
        let addr = &self.browser.address;
        if addr.focused && !addr.select_all {
            self.library.suggest(&self.pins, &addr.text)
        } else {
            Vec::new()
        }
    }

    pub(super) fn popup_click(&mut self, x: f32, y: f32, layout: &ChromeLayout) -> bool {
        for (i, s) in self.suggestions().into_iter().enumerate() {
            if layout.suggestion(i).contains(x, y) {
                self.browser.go(s);
                self.after_action();
                return true;
            }
        }
        if self.player.is_some() && !self.menu_open && !self.customize_open {
            if layout.playback(true).contains(x, y) {
                self.player = None;
                self.request_redraw();
                return true;
            }
            if layout.playback(false).contains(x, y) {
                if let Some((_, p)) = &mut self.player
                    && let Err(e) = p.toggle()
                {
                    self.notify(&e.to_string());
                }
                self.request_redraw();
                return true;
            }
        }
        false
    }

    pub(super) fn secondary_click(&mut self, button: MouseButton) {
        self.browser.tabs[self.browser.active].find = None;
        let (x, y) = self.cursor;
        let l = self.layout();
        match l.hit_test(x, y) {
            HitTarget::RailPin(i) if button == MouseButton::Middle => {
                if let Some(pin) = self.pins.get(i) {
                    self.browser.new_background_tab(&pin.url);
                }
            }
            HitTarget::Tab(i) if button == MouseButton::Middle => self.browser.close_tab(i),
            HitTarget::Tab(i) => {
                self.browser.select_tab(i);
                self.menu_open = true;
                self.context = Some((x, y));
            }
            HitTarget::Viewport if button == MouseButton::Middle => {
                if let Some(link) = self
                    .browser
                    .link_at(x, y, &l.viewport)
                    .filter(|s| pages::is_http_url(s))
                {
                    self.browser.new_tab(&link);
                }
            }
            HitTarget::Viewport if button == MouseButton::Right => {
                self.unfocus_all_fields();
                self.menu_open = true;
                self.context = None;
            }
            _ => return,
        }
        self.after_action();
    }

    pub(super) fn move_drag(&mut self, l: &ChromeLayout) -> bool {
        let (x, y) = self.cursor;
        if let Some((start, scroll)) = self.drag_scroll {
            let h = l.viewport.h;
            let tab = &mut self.browser.tabs[self.browser.active];
            let travel = (h - 8. - ((h - 8.) * h / tab.content_height).max(28.)).max(1.);
            let max = (tab.content_height - h).max(0.);
            tab.scroll_y = (scroll + (y - start) * max / travel).clamp(0., max);
            self.request_redraw();
            return true;
        }
        if let Some(from) = self.drag_tab
            && let HitTarget::Tab(to) = l.hit_test(x, y)
            && from != to
            && from < self.browser.tabs.len()
            && self.browser.tabs[from].pinned == self.browser.tabs[to].pinned
        {
            self.browser.move_tab(from, to);
            self.drag_tab = Some(to);
            self.after_action();
            return true;
        }
        false
    }

    pub(super) fn page_click(&mut self, x: f32, y: f32, vp: Rect) {
        let tab = self.browser.active_tab();
        if x >= vp.right() - 12. && tab.content_height > vp.h {
            let track = vp.h - 8.;
            let thumb = (track * vp.h / tab.content_height).max(28.);
            let max = tab.content_height - vp.h;
            let top = vp.y + 4. + (track - thumb) * tab.scroll_y / max;
            if y >= top && y < top + thumb {
                self.drag_scroll = Some((y, tab.scroll_y));
            } else {
                self.scroll_page(if y < top { -1. } else { 1. });
            }
            return;
        }
        if let Some(href) = self.browser.link_at(x, y, &vp) {
            if let Some(key) = href.strip_prefix("action:") {
                self.internal_action(key);
            } else if self.modifier_state.control_key() {
                self.browser.new_tab(&href);
            } else {
                self.browser.follow_link(&href);
            }
        } else if let Some(id) = tab.control_at(x, y, vp) {
            self.activate_control(id);
        }
    }

    fn activate_control(&mut self, id: NodeId) {
        let tab = &mut self.browser.tabs[self.browser.active];
        if tab.doc.attr(id, "disabled").is_some() {
            return;
        }
        let ty = tab
            .doc
            .attr(id, "type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let submit = matches!(tab.doc.element_name(id), Some("button"))
            && !matches!(ty.as_str(), "reset" | "button")
            || tab.doc.element_name(id) == Some("input")
                && matches!(ty.as_str(), "submit" | "image");
        if submit
            && tab
                .doc
                .ancestors(id)
                .iter()
                .any(|&n| tab.doc.element_name(n) == Some("form"))
        {
            self.request_submit(id, true);
            return;
        }
        tab.event(id, "click");
        match tab.doc.element_name(id) {
            Some("audio" | "video") => {
                let src = tab.doc.attr(id, "src").or_else(|| {
                    tab.doc
                        .children(id)
                        .iter()
                        .find_map(|&n| tab.doc.attr(n, "src"))
                });
                if let Some(src) = src {
                    let url = browser::resolve_href(&tab.url, src);
                    if url == tab.url {
                        let _ = self.proxy.send_event(UserEvent::Media(
                            tab.doc_nav,
                            AssetId::Node(id),
                            tab.web.response.clone(),
                        ));
                    } else if !self
                        .inflight
                        .contains_key(&JobKey::Asset(tab.doc_nav, AssetId::Node(id)))
                    {
                        self.queue.push_front(FetchJob::Asset(
                            tab.doc_nav,
                            AssetId::Node(id),
                            ImageSource::Media(url),
                        ));
                    }
                } else {
                    self.notify("No direct media file available");
                }
            }
            Some("input") if matches!(ty.as_str(), "checkbox" | "radio") => {
                if ty == "radio" {
                    let name = tab.doc.attr(id, "name").map(str::to_owned);
                    for other in tab.doc.descendants(tab.doc.root()) {
                        if tab.doc.attr(other, "type") == Some("radio")
                            && tab.doc.attr(other, "name") == name.as_deref()
                        {
                            tab.doc.remove_attr(other, "checked");
                        }
                    }
                }
                if tab.doc.attr(id, "checked").is_some() {
                    tab.doc.remove_attr(id, "checked");
                } else {
                    tab.doc.set_attr(id, "checked", "");
                }
                tab.web.dirty = true;
                tab.invalidate_layout();
                tab.event(id, "change");
            }
            Some("select") => {
                let choices = tab
                    .doc
                    .descendants(id)
                    .into_iter()
                    .filter(|&n| tab.doc.element_name(n) == Some("option"))
                    .collect::<Vec<_>>();
                if !choices.is_empty() {
                    let current = choices
                        .iter()
                        .position(|&n| tab.doc.attr(n, "selected").is_some())
                        .unwrap_or(0);
                    tab.doc.remove_attr(choices[current], "selected");
                    tab.doc
                        .set_attr(choices[(current + 1) % choices.len()], "selected", "");
                    tab.web.dirty = true;
                    tab.invalidate_layout();
                    tab.event(id, "change");
                }
            }
            Some("input" | "textarea")
                if !matches!(
                    ty.as_str(),
                    "submit" | "button" | "file" | "reset" | "image"
                ) =>
            {
                tab.web.focus = Some(id);
                tab.web.selected = true;
            }
            Some("input" | "button") if !matches!(ty.as_str(), "button" | "file" | "reset") => {
                if tab.web.script.is_none() {
                    self.notify("This button requires site JavaScript");
                }
            }
            _ if tab.web.script.is_none() => {
                self.notify("This control is unavailable on this page")
            }
            _ => {}
        }
    }

    fn request_submit(&mut self, id: NodeId, click: bool) {
        let tab = self.browser.active_tab();
        if let Some(js) = &tab.web.script
            && let Some(form) = tab
                .doc
                .ancestors(id)
                .into_iter()
                .find(|&n| tab.doc.element_name(n) == Some("form"))
        {
            if !js.submit(form, id, click) {
                self.notify("The page script could not handle this form. Reload and try again.");
            }
            return;
        }
        self.send_form(id);
    }

    pub(super) fn send_form(&mut self, id: NodeId) {
        match self.browser.active_tab().form_data(id) {
            Ok((url, body)) => {
                self.browser.submit(url, body);
                self.after_action();
            }
            Err(reason) => self.notify(reason),
        }
    }

    fn web_key(&mut self, key: &Key, ctrl: bool, shift: bool) -> bool {
        let vp = self.layout().viewport;
        let tab = &mut self.browser.tabs[self.browser.active];
        if key == &Key::Named(NamedKey::Tab) && !ctrl {
            tab.focus_next(shift, vp.w, vp.h);
            return true;
        }
        let Some(id) = tab.web.focus else {
            return false;
        };
        let tag = tab.doc.element_name(id);
        let ty = tab
            .doc
            .attr(id, "type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if key == &Key::Named(NamedKey::Escape) {
            tab.web.focus = None;
            return true;
        }
        if tag == Some("button")
            || tag == Some("select")
            || matches!(ty.as_str(), "submit" | "button" | "checkbox" | "radio")
        {
            if matches!(key, Key::Named(NamedKey::Space | NamedKey::Enter)) {
                self.activate_control(id);
                return true;
            }
            return false;
        }
        if key == &Key::Named(NamedKey::Enter) && tag != Some("textarea") {
            self.request_submit(id, false);
            return true;
        }
        if tab.doc.attr(id, "readonly").is_some() {
            return false;
        }
        let mut value = tab.input_value(id);
        if tab.web.selected {
            value.clear();
        }
        match key {
            Key::Character(s) if ctrl && s.eq_ignore_ascii_case("a") => {
                tab.web.selected = true;
                return true;
            }
            Key::Character(s) if ctrl && s.eq_ignore_ascii_case("v") => {
                value.push_str(&single_line(&clipboard_text().unwrap_or_default()))
            }
            Key::Character(s) if !ctrl => value.push_str(s),
            Key::Named(NamedKey::Space) => value.push(' '),
            Key::Named(NamedKey::Enter) => value.push('\n'),
            Key::Named(NamedKey::Backspace) => {
                value.pop();
            }
            _ => return false,
        }
        if value.len() <= 65536 {
            tab.set_value(id, &value);
        }
        true
    }

    pub(super) fn edit_key(&mut self, key: &Key, ctrl: bool, alt: bool, shift: bool) -> bool {
        if self.customize_open {
            if matches!(key, Key::Named(NamedKey::Space))
                && let Some(field) = self.customize_focus
            {
                self.customize_insert(field, " ");
                return true;
            }
            return false;
        }
        if self.menu_open {
            self.context = None;
            self.menu_open = false;
            if matches!(key, Key::Named(NamedKey::Escape)) {
                return true;
            }
        }
        if !alt && self.find_key(key, ctrl, shift) {
            return true;
        }
        if !ctrl && !alt && key == &Key::Named(NamedKey::Tab) && self.newtab_active() {
            if self.search_focused {
                self.focus_address();
            } else {
                self.focus_search();
            }
            return true;
        }
        if !self.any_text_focus() && !alt && !self.newtab_active() {
            return self.web_key(key, ctrl, shift);
        }
        if !self.browser.address.focused && !self.search_focused || alt {
            return false;
        }
        if self.browser.address.focused
            && !ctrl
            && matches!(key, Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp))
        {
            let n = self.suggestions().len();
            let down = key == &Key::Named(NamedKey::ArrowDown);
            if n > 0 {
                self.suggestion = Some(match self.suggestion {
                    Some(i) if down => (i + 1) % n,
                    Some(i) => (i + n - 1) % n,
                    None if down => 0,
                    None => n - 1,
                });
            }
            return true;
        }
        if key != &Key::Named(NamedKey::Enter) {
            self.suggestion = None;
        }
        let addr = &mut self.browser.address;
        let (text, pos, selected) = if addr.focused {
            (&mut addr.text, &mut addr.caret, &mut addr.select_all)
        } else {
            (
                &mut self.search_text,
                &mut self.search_caret,
                &mut self.search_select_all,
            )
        };
        match key {
            Key::Named(NamedKey::ArrowLeft) => {
                *pos = if *selected {
                    0
                } else {
                    text[..*pos]
                        .char_indices()
                        .next_back()
                        .map_or(0, |(i, _)| i)
                }
            }
            Key::Named(NamedKey::ArrowRight) => {
                *pos = if *selected {
                    text.len()
                } else {
                    *pos + text[*pos..].chars().next().map_or(0, char::len_utf8)
                }
            }
            Key::Named(NamedKey::Home) => *pos = 0,
            Key::Named(NamedKey::End) => *pos = text.len(),
            Key::Named(NamedKey::Delete) => {
                if *selected {
                    text.clear();
                    *pos = 0;
                } else if *pos < text.len() {
                    text.remove(*pos);
                }
            }
            Key::Named(NamedKey::Space) => {
                if *selected {
                    text.clear();
                    *pos = 0;
                }
                text.insert(*pos, ' ');
                *pos += 1;
            }
            Key::Character(s)
                if ctrl && (s.eq_ignore_ascii_case("c") || s.eq_ignore_ascii_case("x")) =>
            {
                if arboard::Clipboard::new()
                    .and_then(|mut c| c.set_text(text.as_str()))
                    .is_ok()
                    && s.eq_ignore_ascii_case("x")
                {
                    text.clear();
                    *pos = 0;
                }
                return true;
            }
            _ => return false,
        }
        *selected = false;
        self.reset_caret();
        true
    }
}
