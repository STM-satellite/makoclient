use super::{
    BUILTIN, Hit, Item, ModMenu, ROW_H, Rect, SECTIONS, TEXT, Ui, Weight, centered_text,
    chevron_right, contains_query, fit, outline, query_offset, rgb, search_query, section_rows,
    split_line,
};
use mako_inventory::text_edit::TextEdit;
use mako_render::Color;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Target {
    Section(usize),
    Row(usize, usize),
    Mod(usize, Option<Item>),
}

#[derive(Clone, Copy)]
struct Entry {
    target: Target,
    name: &'static str,
    description: &'static str,
    parent: &'static str,
}

pub(super) struct Search {
    pub(super) edit: TextEdit,
    pub(super) text: String,
    query: String,
    entries: Vec<Entry>,
}

impl Search {
    pub(super) fn new() -> Self {
        Self {
            edit: TextEdit::new(super::MAX_SEARCH_CHARS),
            text: String::new(),
            query: String::new(),
            entries: Vec::new(),
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.query.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.edit.clear();
        self.refresh();
    }

    pub(super) fn refresh(&mut self) {
        self.text = self.edit.text();
        self.query = search_query(&self.text);
        self.entries.clear();
        if self.query.is_empty() {
            return;
        }
        for (index, (section, name, description, _)) in SECTIONS.into_iter().enumerate() {
            self.add(Target::Section(index), name, description, "Settings");
            for (slot, row) in section_rows(section).iter().enumerate() {
                let (label, hint) = row.text();
                let help = row.help();
                let description = if contains_query(hint, &self.query) {
                    hint
                } else {
                    help
                };
                self.add(Target::Row(index, slot), label, description, name);
            }
        }
        for (index, info) in BUILTIN.iter().enumerate() {
            self.add(
                Target::Mod(index, None),
                info.name,
                info.description,
                "Mods",
            );
            for item in ModMenu::mod_items(info) {
                let (label, description) = match item {
                    Item::Setting(slot) => {
                        let def = &info.settings[slot];
                        (def.label, def.help)
                    }
                    Item::Scale => ("Scale", "Size of the HUD widget"),
                    Item::NickText => ("Name text", "Name to show when Nick hider is on"),
                    Item::ShaderPack => ("Shader pack", "The shader pack to run"),
                    Item::ShaderOptions => ("Pack options", "The settings of the shader pack"),
                    Item::Section(_) | Item::ShaderStatus => continue,
                };
                self.add(
                    Target::Mod(index, Some(item)),
                    label,
                    description,
                    info.name,
                );
            }
        }
    }

    fn add(
        &mut self,
        target: Target,
        name: &'static str,
        description: &'static str,
        parent: &'static str,
    ) {
        if contains_query(name, &self.query) || contains_query(description, &self.query) {
            self.entries.push(Entry {
                target,
                name,
                description,
                parent,
            });
        }
    }
}

fn match_text(
    ui: &mut Ui,
    (mut x, y): (f32, f32),
    mut text: &str,
    query: &str,
    size: f32,
    weight: Weight,
    (base, accent): (Color, Color),
) {
    while !query.is_empty()
        && let Some(start) = query_offset(text, query)
    {
        let (before, rest) = text.split_at(start);
        let (matched, after) = rest.split_at(query.len());
        x += ui.text(x, y, before, size, weight, base);
        x += ui.text(x, y, matched, size, weight, accent);
        text = after;
    }
    ui.text(x, y, text, size, weight, base);
}

impl ModMenu {
    pub(super) fn draw_settings_results(&mut self, ui: &mut Ui, list: Rect) {
        let total = self.settings_search.entries.len();
        let content = total as f32 * ROW_H;
        self.list_scroll.set_max(content - list.h);
        if total == 0 {
            centered_text(
                ui,
                list,
                "No settings match your search.",
                6.5,
                Weight::Regular,
                self.palette.muted,
            );
            return;
        }

        let offset = self.list_scroll.offset();
        let first = (offset / ROW_H).floor() as usize;
        let last = (((offset + list.h) / ROW_H).ceil() as usize).min(total);
        self.set_clip(ui, Some(list));
        for index in first..last {
            let entry = self.settings_search.entries[index];
            let y = list.y + index as f32 * ROW_H - offset;
            let rect = Rect::new(list.x, y, list.w - 8.0, ROW_H);
            let hit = Hit::SearchResult(entry.target);
            if self.is_hovered(hit) {
                ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.card_hover, 4.0);
            }
            if self.is_focused(hit) {
                outline(ui, rect, self.palette.accent, 4.0);
            }
            ui.rect(
                rect.x,
                y + ROW_H - 0.5,
                rect.w,
                0.5,
                self.palette.divider,
                0.0,
            );
            let right = rect.x + rect.w - 22.0;
            let source = ui.text_width(entry.parent, 5.2, Weight::Regular);
            ui.text(
                right - source,
                y + 4.0,
                entry.parent,
                5.2,
                Weight::Regular,
                self.palette.muted,
            );
            chevron_right(ui, (right + 12.0, y + ROW_H / 2.0), 2.7, self.palette.muted);

            let query = &self.settings_search.query;
            let x = rect.x + 9.0;
            let label_width = right - source - x - 6.0;
            let clipped;
            let label = if ui.text_width(entry.name, 6.2, Weight::SemiBold) > label_width {
                clipped = fit(ui, entry.name, 6.2, Weight::SemiBold, label_width);
                &clipped
            } else {
                entry.name
            };
            match_text(
                ui,
                (x, y + 3.0),
                label,
                query,
                6.2,
                Weight::SemiBold,
                (rgb(TEXT), self.palette.accent_text),
            );
            let (mut description, _) = split_line(ui, entry.description, 5.2, right - x);
            if !contains_query(description, query)
                && let Some(start) = query_offset(entry.description, query)
            {
                (description, _) = split_line(ui, &entry.description[start..], 5.2, right - x);
            }
            match_text(
                ui,
                (x, y + 14.0),
                description,
                query,
                5.2,
                Weight::Regular,
                (self.palette.muted, self.palette.accent_text),
            );
            self.push(rect, hit);
        }
        self.set_clip(ui, None);
        self.scrollbar(
            ui,
            Rect::new(list.x + list.w - 2.5, list.y, 2.5, list.h),
            self.list_scroll,
            content,
        );
    }
}
