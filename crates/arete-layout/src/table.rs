//! Bounded HTML table track layout. Compute placements before emitting paint or hit regions.
use super::*;

const LIMIT: usize = 256;

impl LayoutContext<'_> {
    pub(super) fn table(&mut self, node: NodeId, x: f32, y: f32, width: f32) -> Option<f32> {
        let visible = |id| {
            self.styles
                .get(id)
                .is_some_and(|s| s.display != Display::None && s.position != Position::Absolute)
        };
        let mut rows = Vec::new();
        let mut captions = Vec::new();
        for &child in self.doc.children(node) {
            if !visible(child) {
                continue;
            }
            match self.doc.element_name(child) {
                Some("tr") => rows.push(child),
                Some("caption") => captions.push(child),
                Some("thead" | "tbody" | "tfoot") => rows.extend(
                    self.doc
                        .children(child)
                        .iter()
                        .copied()
                        .filter(|&id| visible(id) && self.doc.element_name(id) == Some("tr")),
                ),
                _ => {}
            }
        }
        if rows.is_empty() {
            return None;
        }
        let mut occupied = [0usize; LIMIT];
        let mut columns = 0;
        let mut cells = Vec::new();
        let mut sizes = [0f32; LIMIT];
        for (row, &id) in rows.iter().enumerate() {
            let mut col = 0;
            let mut line = Vec::new();
            for &cell in self.doc.children(id) {
                if !visible(cell) || !matches!(self.doc.element_name(cell), Some("td" | "th")) {
                    continue;
                }
                let span = |attr| {
                    self.doc
                        .attr(cell, attr)
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, LIMIT)
                };
                let w = span("colspan");
                let end = (row + span("rowspan")).min(rows.len());
                while col + w <= LIMIT && occupied[col..col + w].iter().any(|&until| until > row) {
                    col += 1;
                }
                if col + w > LIMIT {
                    return None;
                }
                occupied[col..col + w].fill(end);
                if w == 1
                    && let Some(v) = self.styles.get(cell)?.width
                {
                    sizes[col] = sizes[col].max(v.resolve(width).clamp(0., width));
                }
                line.push((cell, col, col + w, end));
                col += w;
                columns = columns.max(col);
            }
            cells.push(line);
        }
        if columns == 0 {
            return None;
        }
        let sizes = &mut sizes[..columns];
        let free = sizes.iter().filter(|&&n| n == 0.).count();
        let used = sizes.iter().sum::<f32>();
        let unit = width / columns as f32;
        let share = if free == 0 {
            0.
        } else {
            ((width - used) / free as f32).max(unit * 0.25)
        };
        for n in sizes.iter_mut() {
            if *n == 0. {
                *n = share;
            }
        }
        let factor = width / sizes.iter().sum::<f32>().max(0.01);
        let mut edges = vec![x];
        for &n in sizes.iter() {
            edges.push(edges.last()? + n * factor);
        }
        let mut top = y;
        for id in captions {
            top += self.layout_block(id, x, top, width);
        }
        let mut required = vec![top; rows.len() + 1];
        let mut stretch = vec![Vec::new(); rows.len() + 1];
        for (r, line) in cells.into_iter().enumerate() {
            let row = rows[r];
            let style = self.style_of(row);
            let index = self.out.boxes.len();
            self.out.boxes.push(PaintBox {
                owner: row,
                rect: Rect::new(x, top, width, 0.),
                background: style.background_color,
                padding: Edges::ZERO,
                border_widths: style.border.visible_widths(),
                border_color: style.border.color,
                radius: style.border_radius,
            });
            required[r + 1] =
                required[r + 1].max(top + style.height.and_then(Dim::px).unwrap_or(0.));
            for (id, start, stop, end) in line {
                let w = (edges[stop] - edges[start]).max(0.);
                let first = self.out.boxes.len();
                let h = self.layout_block_sized(id, edges[start], top, w, Some(w));
                required[end] = required[end].max(top + h);
                required[r + 1] = required[r + 1].max(top + h / (end - r) as f32);
                if self.out.boxes.get(first).is_some_and(|b| b.owner == id) {
                    stretch[end].push(first);
                }
            }
            top = required[r + 1];
            for &i in stretch[r + 1].iter().chain(std::iter::once(&index)) {
                let rect = &mut self.out.boxes[i].rect;
                rect.h = top - rect.y;
            }
        }
        Some(top - y)
    }
}
