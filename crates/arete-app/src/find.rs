use super::*;
use arete_layout::PageLayout;
use arete_render::RectPrimitive;
use arete_types::Color;

const MAX_MATCHES: usize = 2000;

#[derive(Default)]
pub struct Find {
    query: String,
    selected: bool,
    hits: Vec<Vec<Rect>>,
    current: usize,
}

impl Find {
    pub fn refresh(&mut self, page: &PageLayout) {
        self.hits = page.find_text(&self.query, MAX_MATCHES);
        self.current = self.current.min(self.hits.len().saturating_sub(1));
    }

    pub fn paint(&self, scene: &mut Scene, vp: Rect, scroll_x: f32, scroll: f32) {
        for (index, parts) in self.hits.iter().enumerate() {
            for part in parts {
                let rect = part.translate(vp.x - scroll_x, vp.y - scroll);
                if !rect.intersect(&vp).is_empty() {
                    scene.page_rects.push(RectPrimitive {
                        rect,
                        color: if index == self.current {
                            Color::rgba(252, 137, 43, 205)
                        } else {
                            Color::rgba(255, 215, 64, 118)
                        },
                        radius: 2.,
                        clip: Some(vp),
                        stroke: 0.,
                    });
                }
            }
        }
    }

    pub fn view(&self, fonts: &mut FontSystem, caret: bool) -> arete_ui::FindView<'_> {
        let n = self.hits.len();
        let counter = if self.query.is_empty() {
            String::new()
        } else {
            format!(
                "{} / {n}{}",
                (self.current + 1).min(n),
                if n == MAX_MATCHES { "+" } else { "" }
            )
        };
        arete_ui::FindView {
            query: &self.query,
            counter,
            selected: self.selected,
            caret,
            width: measure_text(fonts, &self.query, 15., FontFamily::Inter, 400),
        }
    }
}

impl App {
    fn find_move(&mut self, step: isize) {
        let vp = self.layout().viewport;
        let height = vp.h;
        let tab = &mut self.browser.tabs[self.browser.active];
        let Some(find) = &mut tab.find else { return };
        let n = find.hits.len();
        if n == 0 {
            return;
        }
        find.current = (find.current as isize + step).rem_euclid(n as isize) as usize;
        let first = find.hits[find.current][0];
        tab.reveal_x(first, vp.w);
        if first.y < tab.scroll_y + 60. || first.bottom() > tab.scroll_y + height {
            tab.scroll_y =
                (first.y - height * 0.35).clamp(0., (tab.content_height - height).max(0.));
        }
    }

    pub(super) fn find_click(&mut self, layout: &ChromeLayout, x: f32, y: f32) -> bool {
        let tab = &mut self.browser.tabs[self.browser.active];
        if tab.find.is_none() {
            return false;
        }
        if !layout.find_bar().contains(x, y) {
            tab.find = None;
            self.request_redraw();
            return false;
        }
        match layout.find_buttons().iter().position(|r| r.contains(x, y)) {
            Some(0) => self.find_move(-1),
            Some(1) => self.find_move(1),
            Some(_) => tab.find = None,
            None => {}
        }
        self.request_redraw();
        true
    }

    pub(super) fn find_key(&mut self, key: &Key, ctrl: bool, shift: bool) -> bool {
        if self.newtab_active() {
            return false;
        }
        if ctrl && matches!(key, Key::Character(s) if s.eq_ignore_ascii_case("f")) {
            self.menu_open = false;
            self.unfocus_all_fields();
            let tab = &mut self.browser.tabs[self.browser.active];
            tab.web.focus = None;
            tab.find.get_or_insert_with(Find::default).selected = true;
            self.reset_caret();
            return true;
        }
        let tab = &mut self.browser.tabs[self.browser.active];
        let Some(find) = &mut tab.find else {
            return false;
        };
        let mut insert = String::new();
        match key {
            Key::Named(NamedKey::Escape) => {
                tab.find = None;
                return true;
            }
            Key::Named(NamedKey::Enter | NamedKey::F3) => {
                self.find_move(if shift { -1 } else { 1 });
                return true;
            }
            Key::Character(s) if ctrl && s.eq_ignore_ascii_case("a") => {
                find.selected = true;
                return true;
            }
            Key::Character(s) if ctrl && s.eq_ignore_ascii_case("v") => {
                insert = single_line(&clipboard_text().unwrap_or_default());
            }
            Key::Character(s) if !ctrl => insert.push_str(s),
            Key::Named(NamedKey::Space) => insert.push(' '),
            Key::Named(NamedKey::Backspace) => {
                find.query.pop();
            }
            Key::Named(NamedKey::Delete) if find.selected => {}
            Key::Character(_) if ctrl => {
                tab.find = None;
                return false;
            }
            _ => return false,
        }
        if find.selected {
            find.query.clear();
            find.selected = false;
        }
        if find.query.len() + insert.len() <= 512 {
            find.query.push_str(&insert);
        }
        find.current = 0;
        if let Some(page) = &tab.layout {
            find.refresh(page);
        }
        self.find_move(0);
        self.reset_caret();
        true
    }
}
