//! The office's colours: one palette designed for each mode (add-office-view D6). Room
//! colours are the groups' own, from the theme.

use hq_protocol::GroupColor;

use super::pen::{Color, rgb, rgba};
use crate::theme::{Mode, Theme};

/// Colours that are the same in both modes: outlines, screens, lights and clothes.
pub const INK: Color = rgb(0x22202E);
pub const SCREEN: Color = rgb(0x10141F);
pub const WHITE: Color = rgb(0xFFFFFF);
pub const AMBER: Color = rgb(0xF5A524);
pub const RED: Color = rgb(0xD9525E);
pub const MINT: Color = rgb(0x67E8C9);
pub const SKY_BLUE: Color = rgb(0x8AB4FF);
pub const VIOLET: Color = rgb(0xC4A7FF);
pub const LEAF: Color = rgb(0x4ADE80);
pub const CREAM: Color = rgb(0xFFE3A3);
pub const PALE: Color = rgb(0xE6E8EC);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub mode: Mode,
    groups: [Color; GroupColor::ALL.len()],
    ungrouped: Color,
    yours: Color,
    pub hall_a: Color,
    pub hall_b: Color,
    pub wood_a: Color,
    pub wood_b: Color,
    pub wood_l: Color,
    pub wall: Color,
    pub wall_lo: Color,
    pub cap: Color,
    pub cap_hi: Color,
    pub carpet_a: Color,
    pub desk: Color,
    pub desk_hi: Color,
    pub desk_lo: Color,
    pub metal: Color,
    pub metal_lo: Color,
    pub screen_off: Color,
    pub sofa: Color,
    pub sofa_hi: Color,
    pub sofa_lo: Color,
    pub leaf: Color,
    pub leaf_lo: Color,
    pub pot: Color,
    pub window: Color,
    pub star: Color,
    pub frame: Color,
    pub paper: Color,
    pub shadow: Color,
    pub off: Color,
    pub label: Color,
    pub ink: Color,
    pub dim: Color,
    pub chair: Color,
    pub chair_hi: Color,
    pub glow: Color,
    pub rug: Color,
    pub rug_lounge: Color,
    pub rug_lounge_lo: Color,
    pub game_a: Color,
    pub game_b: Color,
    pub grass_a: Color,
    pub grass_l: Color,
    pub path_a: Color,
    pub path_b: Color,
    pub walk: Color,
    pub walk_lo: Color,
    pub road: Color,
    pub dash: Color,
    pub water: Color,
    pub water_hi: Color,
    pub sand: Color,
    pub can: Color,
    pub can_hi: Color,
    pub can_lo: Color,
    pub trunk: Color,
    pub home: Color,
    pub home_lo: Color,
    pub roof: Color,
    pub roof_hi: Color,
}

impl Palette {
    pub fn of(theme: &Theme) -> Palette {
        let solid =
            |paint: crate::theme::Paint| Color([paint.rgb.r, paint.rgb.g, paint.rgb.b, 255]);
        let base = match theme.mode {
            Mode::Dark => DARK,
            Mode::Light => LIGHT,
        };
        Palette {
            groups: GroupColor::ALL.map(|color| solid(theme.group_color(color))),
            yours: solid(theme.group_color(GroupColor::Yellow)),
            ..base
        }
    }

    pub fn dark(&self) -> bool {
        self.mode == Mode::Dark
    }

    /// A group's colour, or the quiet one of "Ungrouped".
    pub fn room(&self, color: Option<GroupColor>) -> Color {
        color
            .and_then(|color| GroupColor::ALL.iter().position(|known| *known == color))
            .map_or(self.ungrouped, |index| self.groups[index])
    }

    /// The colour of "Your office".
    pub fn yours(&self) -> Color {
        self.yours
    }
}

const DARK: Palette = Palette {
    mode: Mode::Dark,
    groups: [rgb(0x9AA3B2); GroupColor::ALL.len()],
    ungrouped: rgb(0x9AA3B2),
    yours: rgb(0x9AA3B2),
    hall_a: rgb(0x262C3C),
    hall_b: rgb(0x2A3142),
    wood_a: rgb(0x463D4F),
    wood_b: rgb(0x4C4356),
    wood_l: rgb(0x3B3344),
    wall: rgb(0x565273),
    wall_lo: rgb(0x474362),
    cap: rgb(0x1B1E2B),
    cap_hi: rgb(0x2D3245),
    carpet_a: rgb(0x3A3557),
    desk: rgb(0xA27A5E),
    desk_hi: rgb(0xB98D6E),
    desk_lo: rgb(0x6E4F40),
    metal: rgb(0x8A92A8),
    metal_lo: rgb(0x5B6278),
    screen_off: rgb(0x1A1D29),
    sofa: rgb(0x7B5EA7),
    sofa_hi: rgb(0x9273BE),
    sofa_lo: rgb(0x5A4380),
    leaf: rgb(0x4E9B6A),
    leaf_lo: rgb(0x36734E),
    pot: rgb(0xB5694A),
    window: rgb(0x1D2B52),
    star: rgb(0xE8ECFF),
    frame: rgb(0x7A7699),
    paper: rgb(0xDDE2EE),
    shadow: rgba(0x080912, 97),
    off: rgba(0x090B18, 128),
    label: rgba(0x0F1115, 219),
    ink: rgb(0xE6E8EC),
    dim: rgb(0x9AA3B2),
    chair: rgb(0x353B50),
    chair_hi: rgb(0x454C66),
    glow: rgba(0x8AB4FF, 51),
    rug: rgb(0x443B5E),
    rug_lounge: rgb(0x30474F),
    rug_lounge_lo: rgb(0x3E5A63),
    game_a: rgb(0x2A2347),
    game_b: rgb(0x302852),
    grass_a: rgb(0x1E3A33),
    grass_l: rgb(0x2B5145),
    path_a: rgb(0x3D4152),
    path_b: rgb(0x4A4F63),
    walk: rgb(0x454A5E),
    walk_lo: rgb(0x33374A),
    road: rgb(0x1D1F2B),
    dash: rgb(0x6B6F85),
    water: rgb(0x1D4668),
    water_hi: rgb(0x3F7DAE),
    sand: rgb(0x5A5348),
    can: rgb(0x2F6E50),
    can_hi: rgb(0x458F68),
    can_lo: rgb(0x1D4A38),
    trunk: rgb(0x5B4334),
    home: rgb(0x6A4B5E),
    home_lo: rgb(0x543A4B),
    roof: rgb(0x2D3245),
    roof_hi: rgb(0x454C66),
};

const LIGHT: Palette = Palette {
    mode: Mode::Light,
    groups: [rgb(0x5B6475); GroupColor::ALL.len()],
    ungrouped: rgb(0x5B6475),
    yours: rgb(0x5B6475),
    hall_a: rgb(0xDEE3EC),
    hall_b: rgb(0xE7EBF2),
    wood_a: rgb(0xE3C49B),
    wood_b: rgb(0xDDBB8F),
    wood_l: rgb(0xCFAA7C),
    wall: rgb(0xF5EEE1),
    wall_lo: rgb(0xE2D7C4),
    cap: rgb(0x6C7690),
    cap_hi: rgb(0x8A94AD),
    carpet_a: rgb(0xC5D0EA),
    desk: rgb(0xB9835A),
    desk_hi: rgb(0xCD986E),
    desk_lo: rgb(0x875A3D),
    metal: rgb(0xA9B1C2),
    metal_lo: rgb(0x79829A),
    screen_off: rgb(0x4A5266),
    sofa: rgb(0x5E8FC7),
    sofa_hi: rgb(0x7BA8DB),
    sofa_lo: rgb(0x436C9C),
    leaf: rgb(0x4F9E5E),
    leaf_lo: rgb(0x377645),
    pot: rgb(0xC4704C),
    window: rgb(0x9FD3F5),
    star: rgb(0xFFFFFF),
    frame: rgb(0xFFFFFF),
    paper: rgb(0xFFFFFF),
    shadow: rgba(0x3C2D1E, 51),
    off: rgba(0x2E3A5C, 87),
    label: rgba(0xFFFFFF, 235),
    ink: rgb(0x1D2433),
    dim: rgb(0x5B6475),
    chair: rgb(0x56607A),
    chair_hi: rgb(0x6D7893),
    glow: rgba(0xFFFFFF, 0),
    rug: rgb(0xE6E9F6),
    rug_lounge: rgb(0xD6E9E2),
    rug_lounge_lo: rgb(0xB5D3C9),
    game_a: rgb(0xD9CBF0),
    game_b: rgb(0xE4D9F6),
    grass_a: rgb(0xA8D58B),
    grass_l: rgb(0x8DC272),
    path_a: rgb(0xD8C6A2),
    path_b: rgb(0xE8DABB),
    walk: rgb(0xD3D8E2),
    walk_lo: rgb(0xB4BBCA),
    road: rgb(0x7B8397),
    dash: rgb(0xF3F4F8),
    water: rgb(0x79C3EC),
    water_hi: rgb(0xCDEDFC),
    sand: rgb(0xEBD9AE),
    can: rgb(0x5BAA5C),
    can_hi: rgb(0x83CB79),
    can_lo: rgb(0x3E8548),
    trunk: rgb(0x8A6142),
    home: rgb(0xE3A98F),
    home_lo: rgb(0xCC8C71),
    roof: rgb(0x7A5A6E),
    roof_hi: rgb(0x93718A),
};
