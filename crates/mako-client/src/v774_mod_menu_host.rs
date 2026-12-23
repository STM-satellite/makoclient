//! The 1.8.9 mod menu as the 1.21.11 game's menu.

use mako_render::Ui;

use crate::clipboard::SystemClipboard;
use crate::hud_mods::{DollSpot, HudFrame};
use crate::mod_menu::{Handled, Held, ModMenu, Page, Viewport};
use crate::mods::Mods;
use crate::v774_mod_menu::{MenuInput, MenuReply, MenuScreen, ModMenuHost};
use crate::widgets::Rect;

pub(crate) struct Host {
    pub(crate) menu: ModMenu,
    clipboard: SystemClipboard,
}

impl Host {
    pub(crate) fn new() -> Self {
        let mut menu = ModMenu::new();
        menu.limit_to(crate::v774_mod_menu::has);
        // The renderer runs no shader pack in 1.21.11; the Shaders page says so.
        menu.set_shader_state(crate::mod_menu::ShaderState {
            unavailable: true,
            ..Default::default()
        });
        Self {
            menu,
            clipboard: SystemClipboard::new(),
        }
    }
}

pub fn host() -> Box<dyn ModMenuHost> {
    Box::new(Host::new())
}

fn view(screen: MenuScreen) -> Viewport {
    Viewport::new(screen.width, screen.height, screen.gui_scale)
}

impl ModMenuHost for Host {
    fn is_open(&self) -> bool {
        self.menu.is_open()
    }

    fn shows_hud(&self) -> bool {
        self.menu.shows_hud()
    }

    fn open(&mut self, screen: MenuScreen) -> Option<(f32, f32)> {
        self.menu.open(Page::HudEditor);
        self.menu.take_cursor_request(view(screen))
    }

    fn close(&mut self, mods: &Mods) {
        self.menu.finish_edit(mods);
        self.menu.close();
    }

    fn input(
        &mut self,
        input: MenuInput<'_>,
        screen: MenuScreen,
        shift: bool,
        ctrl: bool,
        mods: &mut Mods,
        frame: &HudFrame,
    ) -> MenuReply {
        let held = Held { shift, ctrl };
        match self
            .menu
            .handle(input, view(screen), mods, frame, held, &mut self.clipboard)
        {
            Handled::Outcome(outcome) => MenuReply {
                click: outcome.click,
                closed: outcome.closed,
            },
            Handled::Done | Handled::Changed => MenuReply::default(),
        }
    }

    fn draw(&mut self, ui: &mut Ui, screen: MenuScreen, mods: &Mods, frame: &HudFrame) {
        // The menu's own text is in the interface font, as in 1.8.9; its widgets swap the
        // game font back in.
        ui.swap_mc_font();
        self.menu.draw(ui, view(screen), mods, frame);
        ui.swap_mc_font();
    }

    fn dolls(&self) -> &[DollSpot] {
        self.menu.dolls()
    }

    fn covers(&self, rect: Rect) -> bool {
        self.menu.covers(rect)
    }

    fn show(&mut self, page: &str) {
        self.menu.open(Page::HudEditor);
        match page {
            "editor" => {}
            "mods" => self.menu.show(Page::Mods),
            id => {
                if let Some(index) = mako_mods::BUILTIN.iter().position(|info| info.id == id) {
                    self.menu.show(Page::Mod(index));
                }
            }
        }
        self.menu.skip_animation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_page_of_1_21_11_says_they_do_not_run_there() {
        assert!(crate::v774_mod_menu::has(mako_mods::SHADERS));
        let host = Host::new();
        let mods = Mods::new(mako_mods::ModConfig::default(), None);
        let (text, error) = host.menu.shader_status_text(&mods);
        assert!(
            !error && text.contains("not available in 1.21.11"),
            "{text}"
        );
    }
}
