//! Handcrafted pixel-art V3 HUD: top status bar (name, bond, star coins,
//! weather, pulsing low-need gauges), tactile 5-icon care dock with press
//! depression, 2-page Pantry & Gourmet Treat tray, Games & Care trays,
//! 4-tab Style Shop (Hats, 6 Rooms, Interactive Floor Decor, Shelf), and
//! 3-tab Companions / Diary / Daily Cozy Quests drawer.
//! Never drawn on the 240x240 squircle AOD.

use crate::assets::{CORE_Y, ROOM_H, ROOM_W};
use crate::color::{Canvas, Rect, argb, rgb, shade};
use crate::font;
use crate::net::{POSTCARDS, PeerInfo};
use crate::save::{QUESTS, State};
use crate::scene;
use crate::sprite::{
    self, CREATURES, HATS, PROPS, Quirk, ROOM_THEMES, SPECIES, SpeciesKind, TOYS, TREATS, TRINKETS, WALL_DECORS,
    species_fav_toy, species_kind, species_quirk,
};

#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub win_w: i32,
    pub win_h: i32,
    pub dst_x: i32,
    pub dst_w: i32,
    pub view_y0: i32,
    pub vis_h: i32,
}

impl Viewport {
    pub fn compute(win_w: i32, win_h: i32) -> Self {
        let win_w = win_w.max(240);
        let win_h = win_h.max(240);
        if win_h >= win_w {
            let vis_h = ((ROOM_W as f64 * win_h as f64 / win_w as f64).round() as i32).clamp(240, ROOM_H);
            let view_y0 = (CORE_Y + 120 - vis_h / 2).clamp(0, ROOM_H - vis_h);
            Viewport { win_w, win_h, dst_x: 0, dst_w: win_w, view_y0, vis_h }
        } else {
            let vis_h = 480;
            let dst_w = (win_h * ROOM_W / vis_h).min(win_w);
            let dst_x = (win_w - dst_w) / 2;
            let view_y0 = (CORE_Y + 120 - vis_h / 2).clamp(0, ROOM_H - vis_h);
            Viewport { win_w, win_h, dst_x, dst_w, view_y0, vis_h }
        }
    }

    pub fn to_room(&self, wx: f64, wy: f64) -> Option<(i32, i32)> {
        let rx = ((wx - self.dst_x as f64) * ROOM_W as f64 / self.dst_w.max(1) as f64).floor() as i32;
        let ry = self.view_y0 + ((wy * self.vis_h as f64 / self.win_h.max(1) as f64).floor() as i32);
        ((0..ROOM_W).contains(&rx) && (0..ROOM_H).contains(&ry)).then_some((rx, ry))
    }

    pub fn blit(&self, room: &Canvas, dst: &mut [u32], night: bool) {
        let margin_col = if night { rgb(22, 19, 32) } else { rgb(226, 206, 186) };
        let w = self.win_w as usize;
        let dst_x = self.dst_x as usize;
        let dst_w = self.dst_w as usize;

        let mut xmap = vec![0usize; dst_w];
        for (i, slot) in xmap.iter_mut().enumerate() {
            *slot = ((i * ROOM_W as usize) / dst_w).min((ROOM_W - 1) as usize);
        }

        for dy in 0..self.win_h as usize {
            let sy = (self.view_y0 as usize + (dy * self.vis_h as usize) / self.win_h as usize)
                .min((ROOM_H - 1) as usize);
            let src_row = room.row(sy as i32);
            let out_row = &mut dst[dy * w..(dy + 1) * w];
            if dst_x > 0 {
                out_row[..dst_x].fill(margin_col);
                out_row[dst_x + dst_w..].fill(margin_col);
            }
            let mid = &mut out_row[dst_x..dst_x + dst_w];
            for (dx, &sx) in xmap.iter().enumerate() {
                mid[dx] = src_row[sx];
            }
        }
    }

    pub fn top_hud_y(&self) -> i32 {
        65.max(self.view_y0 + 18)
    }

    pub fn dock_y(&self) -> i32 {
        (self.view_y0 + self.vis_h - 46).min(ROOM_H - 42)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WardrobeTab {
    Hats,
    Rooms,
    Decor,
    Shelf,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PetsTab {
    Pets,
    Diary,
    Quests,
    Vote,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FriendsTab {
    Nearby,
    Gift,
    Card,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextInputKind {
    RenamePet,
    JoinRoomCode,
}

/// Unowned shop item or room theme currently being previewed / confirmed before buying.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PurchaseItem {
    Hat(usize),
    Room(usize),
    Prop { idx: usize, right: bool },
    WallDecor(usize),
    Toy(usize),
}

impl PurchaseItem {
    pub fn cost(self) -> u32 {
        match self {
            PurchaseItem::Hat(idx) => HATS[idx % HATS.len()].cost,
            PurchaseItem::Room(idx) => ROOM_THEMES[idx % ROOM_THEMES.len()].cost,
            PurchaseItem::Prop { idx, .. } => PROPS[idx % PROPS.len()].cost,
            PurchaseItem::WallDecor(idx) => WALL_DECORS[idx % WALL_DECORS.len()].cost,
            PurchaseItem::Toy(idx) => TOYS[idx % TOYS.len()].cost,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PurchaseItem::Hat(idx) => HATS[idx % HATS.len()].name,
            PurchaseItem::Room(idx) => ROOM_THEMES[idx % ROOM_THEMES.len()].name,
            PurchaseItem::Prop { idx, .. } => PROPS[idx % PROPS.len()].name,
            PurchaseItem::WallDecor(idx) => WALL_DECORS[idx % WALL_DECORS.len()].name,
            PurchaseItem::Toy(idx) => TOYS[idx % TOYS.len()].name,
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            PurchaseItem::Hat(idx) => {
                let i = idx % HATS.len();
                if HATS[i].glows {
                    "GLOWS IN THE DARK!"
                } else if i == 6 {
                    "STAYS ON WHILE SLEEPING"
                } else {
                    "WEARABLE IN APP & AOD"
                }
            }
            PurchaseItem::Room(idx) => ROOM_THEMES[idx % ROOM_THEMES.len()].desc,
            PurchaseItem::Prop { idx, .. } => PROPS[idx % PROPS.len()].desc,
            PurchaseItem::WallDecor(idx) => WALL_DECORS[idx % WALL_DECORS.len()].desc,
            PurchaseItem::Toy(idx) => TOYS[idx % TOYS.len()].desc,
        }
    }

    pub fn is_owned(self, state: &State) -> bool {
        match self {
            PurchaseItem::Hat(idx) => (state.unlocked_hats & (1u16 << (idx % HATS.len()))) != 0,
            PurchaseItem::Room(idx) => (state.unlocked_themes & (1u8 << (idx % ROOM_THEMES.len()))) != 0,
            PurchaseItem::Prop { idx, .. } => (state.unlocked_props & (1u8 << (idx % PROPS.len()))) != 0,
            PurchaseItem::WallDecor(idx) => (state.unlocked_wall_decors & (1u8 << (idx % WALL_DECORS.len()))) != 0,
            PurchaseItem::Toy(idx) => (state.unlocked_toys & (1u8 << (idx % TOYS.len()))) != 0,
        }
    }

    pub fn return_overlay(self) -> Overlay {
        match self {
            PurchaseItem::Hat(idx) => Overlay::Wardrobe { tab: WardrobeTab::Hats, page: ((idx % HATS.len()) / 8) as u8 },
            PurchaseItem::Room(idx) => {
                Overlay::Wardrobe { tab: WardrobeTab::Rooms, page: ((idx % ROOM_THEMES.len()) / 3) as u8 }
            }
            PurchaseItem::Prop { right, .. } => {
                Overlay::Wardrobe { tab: WardrobeTab::Decor, page: if right { 1 } else { 0 } }
            }
            PurchaseItem::WallDecor(_) => Overlay::Wardrobe { tab: WardrobeTab::Decor, page: 2 },
            PurchaseItem::Toy(_) => Overlay::Toys,
        }
    }
}

/// All currently unowned items in the same shop category as `item` (for preview cycling).
pub fn unowned_items_for(state: &State, item: PurchaseItem) -> Vec<PurchaseItem> {
    match item {
        PurchaseItem::Hat(_) => (1..HATS.len())
            .filter(|&i| (state.unlocked_hats & (1u16 << i)) == 0)
            .map(PurchaseItem::Hat)
            .collect(),
        PurchaseItem::Room(_) => (1..ROOM_THEMES.len())
            .filter(|&i| (state.unlocked_themes & (1u8 << i)) == 0)
            .map(PurchaseItem::Room)
            .collect(),
        PurchaseItem::Prop { right, .. } => (1..PROPS.len())
            .filter(|&i| (state.unlocked_props & (1u8 << i)) == 0)
            .map(|idx| PurchaseItem::Prop { idx, right })
            .collect(),
        PurchaseItem::WallDecor(_) => (1..WALL_DECORS.len())
            .filter(|&i| (state.unlocked_wall_decors & (1u8 << i)) == 0)
            .map(PurchaseItem::WallDecor)
            .collect(),
        PurchaseItem::Toy(_) => (0..TOYS.len())
            .filter(|&i| (state.unlocked_toys & (1u8 << i)) == 0)
            .map(PurchaseItem::Toy)
            .collect(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Overlay {
    None,
    Treats { page: u8 },
    Games,
    Toys,
    Care,
    Wardrobe { tab: WardrobeTab, page: u8 },
    PurchaseConfirm { item: PurchaseItem, preview_light: Option<scene::Room>, peek_orig: bool },
    Pets { browsing: usize, first_time: bool, tab: PetsTab, page: u8 },
    Friends { tab: FriendsTab, page: u8 },
    TextInput { kind: TextInputKind },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BannerKind {
    #[default]
    None,
    Invite,
    Playing,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MpHitState {
    pub banner: BannerKind,
    pub peer_count: usize,
    pub connected: bool,
    pub outgoing: bool,
}

pub struct HudMultiplayer<'a> {
    pub active: bool,
    pub via_relay: bool,
    pub relay_status: Option<&'a str>,
    pub room_code: &'a str,
    pub peers: &'a [PeerInfo],
    pub incoming_invite: Option<&'a PeerInfo>,
    pub outgoing_name: Option<&'a str>,
    pub visitor_name: Option<&'a str>,
    pub visitor_species: usize,
    pub visitor_hat: u8,
    pub visitor_bond: u16,
    pub rtt_ms: Option<u16>,
    pub error: Option<&'a str>,
}

impl Default for HudMultiplayer<'static> {
    fn default() -> Self {
        HudMultiplayer {
            active: false,
            via_relay: false,
            relay_status: None,
            room_code: "------",
            peers: &[],
            incoming_invite: None,
            outgoing_name: None,
            visitor_name: None,
            visitor_species: 0,
            visitor_hat: 0,
            visitor_bond: 1,
            rtt_ms: None,
            error: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Dock(usize),
    Treat(usize),
    TreatPage(i8),
    GameChoice(usize),
    ToyItem(usize),
    ToysClose,
    CareChoice(usize),
    WardrobeTab(WardrobeTab),
    WardrobePage(i8),
    WardrobeClose,
    HatItem(usize),
    ThemeItem(usize),
    DecorSlot(u8),
    PropItem(usize),
    WallDecorItem(usize),
    ShelfItem(usize),
    TopBond,
    TopCoins,
    TopMute,
    TopWeather,
    AdoptPrev,
    AdoptNext,
    AdoptConfirm,
    AdoptClose,
    PetsTab(PetsTab),
    DiaryPage(i8),
    OpenRename,
    OpenSupport,
    ToggleLamp,
    CycleWeather,
    FriendsTab(FriendsTab),
    FriendsPage(i8),
    FriendsClose,
    FriendsToggleLan,
    FriendsHostRelay,
    FriendsJoinRelay,
    FriendsInvitePeer(usize),
    FriendsAcceptInvite,
    FriendsDeclineInvite,
    FriendsLeave,
    FriendsOpenGift,
    FriendsWave,
    FriendsJam,
    FriendsGiftTreat(usize),
    FriendsSendCard(usize),
    TextKey(char),
    TextBackspace,
    TextClear,
    TextConfirm,
    TextCancel,
    PurchaseConfirm,
    PurchaseCancel,
    PurchaseCycle(i8),
    PurchaseTogglePeek,
    PurchaseCycleLight,
}

pub struct Palette {
    pub bg: u32,
    pub bg_alt: u32,
    pub border: u32,
    pub active_bg: u32,
    pub active_border: u32,
    pub text: u32,
    pub subtext: u32,
    pub shadow: u32,
    pub track: u32,
    pub bevel_hi: u32,
    pub bevel_lo: u32,
}

impl Palette {
    pub fn for_night(night: bool) -> Self {
        if night {
            Palette {
                bg: argb(234, 36, 30, 52),
                bg_alt: argb(240, 52, 44, 72),
                border: rgb(120, 104, 146),
                active_bg: argb(246, 94, 76, 124),
                active_border: rgb(255, 214, 124),
                text: rgb(248, 242, 232),
                subtext: rgb(192, 184, 212),
                shadow: argb(180, 18, 14, 28),
                track: argb(215, 22, 18, 34),
                bevel_hi: argb(46, 255, 248, 255),
                bevel_lo: argb(82, 12, 8, 22),
            }
        } else {
            Palette {
                bg: argb(238, 252, 244, 232),
                bg_alt: argb(242, 242, 226, 206),
                border: rgb(138, 98, 82),
                active_bg: argb(248, 255, 226, 174),
                active_border: rgb(206, 122, 58),
                text: rgb(74, 48, 44),
                subtext: rgb(132, 96, 86),
                shadow: argb(110, 255, 250, 244),
                track: argb(200, 214, 194, 176),
                bevel_hi: argb(128, 255, 252, 245),
                bevel_lo: argb(44, 104, 68, 52),
            }
        }
    }
}

/// Draw a cozy tactile rounded button with subtle top highlight & bottom shade bevel.
#[allow(clippy::too_many_arguments)]
fn draw_bevel_rect(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, r: i32, fill: u32, border: u32, down: bool, pal: &Palette) {
    c.fill_round_rect(x, y, w, h, r, fill, Some(border));
    if w > 8 && h > 6 {
        let inset = (r / 2).max(2);
        if !down {
            c.fill_rect(x + inset, y + 1, w - inset * 2, 1, pal.bevel_hi);
            c.fill_rect(x + inset, y + h - 2, w - inset * 2, 1, pal.bevel_lo);
        } else {
            c.fill_rect(x + inset, y + 1, w - inset * 2, 1, pal.bevel_lo);
        }
    }
}

/// Draw a glossy filled gauge bar inside `(x, y, w, h)`.
fn draw_gloss_bar(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, col: u32) {
    if w <= 0 || h <= 0 {
        return;
    }
    c.fill_round_rect(x, y, w, h, (h / 2).min(2), col, None);
    if w >= 4 && h >= 3 {
        c.fill_rect(x + 1, y, w - 2, 1, argb(95, 255, 255, 255));
    }
}

pub fn dock_rects(vp: Viewport) -> [Rect; 5] {
    let dy = vp.dock_y();
    let bw = 40;
    let bh = 30;
    let gap = 5;
    let total = 5 * bw + 4 * gap;
    let x0 = (ROOM_W - total) / 2;
    [0, 1, 2, 3, 4].map(|i| Rect::new(x0 + i * (bw + gap), dy + 2, bw, bh))
}

fn treat_tray_y(vp: Viewport) -> i32 {
    vp.dock_y() - 64
}

pub fn treat_pager_rects(vp: Viewport) -> (Rect, Rect) {
    let ty = treat_tray_y(vp);
    (Rect::new(10, ty + 3, 22, 14), Rect::new(ROOM_W - 32, ty + 3, 22, 14))
}

pub fn treat_rects(vp: Viewport, page: u8) -> Vec<(usize, Rect)> {
    let ty = treat_tray_y(vp) + 19;
    let bh = 38;
    if page == 0 {
        let bw = 40;
        let gap = 5;
        let x0 = (ROOM_W - (5 * bw + 4 * gap)) / 2;
        (0..5).map(|i| (i, Rect::new(x0 + i as i32 * (bw + gap), ty, bw, bh))).collect()
    } else {
        let bw = 48;
        let gap = 6;
        let x0 = (ROOM_W - (4 * bw + 3 * gap)) / 2;
        (5..TREATS.len())
            .enumerate()
            .map(|(slot, idx)| (idx, Rect::new(x0 + slot as i32 * (bw + gap), ty, bw, bh)))
            .collect()
    }
}

pub fn game_rects(vp: Viewport) -> [Rect; 6] {
    let bw = 66;
    let bh = 36;
    let gap_x = 6;
    let gap_y = 5;
    let total_w = 3 * bw + 2 * gap_x;
    let x0 = (ROOM_W - total_w) / 2;
    let ty = vp.dock_y() - (2 * bh + gap_y + 10);
    [0, 1, 2, 3, 4, 5].map(|i| {
        let (r, c) = (i / 3, i % 3);
        Rect::new(x0 + c * (bw + gap_x), ty + r * (bh + gap_y), bw, bh)
    })
}

pub fn toy_drawer_rects(vp: Viewport) -> ([Rect; 6], Rect) {
    let y = drawer_y(vp);
    let close = Rect::new(208, y + 6, 18, 18);
    let bw = 66;
    let bh = 47;
    let gap_x = 6;
    let gap_y = 5;
    let x0 = (ROOM_W - (3 * bw + 2 * gap_x)) / 2;
    let cy0 = y + 27;
    let cards = [0, 1, 2, 3, 4, 5].map(|i| {
        let (r, c) = (i / 3, i % 3);
        Rect::new(x0 + c * (bw + gap_x), cy0 + r * (bh + gap_y), bw, bh)
    });
    (cards, close)
}

pub fn mp_banner_rects(vp: Viewport) -> (Rect, Rect, Rect) {
    let y = vp.dock_y() - 23;
    let bar = Rect::new(10, y, ROOM_W - 20, 18);
    let btn_a = Rect::new(ROOM_W - 76, y + 2, 34, 14);
    let btn_b = Rect::new(ROOM_W - 39, y + 2, 26, 14);
    (bar, btn_a, btn_b)
}

pub fn friends_tabs(vp: Viewport) -> ([Rect; 3], Rect) {
    let y = drawer_y(vp);
    let tabs = [
        Rect::new(14, y + 6, 62, 18),
        Rect::new(80, y + 6, 58, 18),
        Rect::new(142, y + 6, 62, 18),
    ];
    let close = Rect::new(208, y + 6, 18, 18);
    (tabs, close)
}

pub fn friends_lan_toggle_rect(vp: Viewport) -> Rect {
    let y = drawer_y(vp);
    Rect::new(ROOM_W - 114, y + 27, 46, 15)
}

pub fn friends_relay_toggle_rect(vp: Viewport) -> Rect {
    let y = drawer_y(vp);
    Rect::new(ROOM_W - 64, y + 27, 48, 15)
}

pub fn friends_join_code_rect(vp: Viewport) -> Rect {
    let y = drawer_y(vp);
    Rect::new(ROOM_W - 76, y + 111, 60, 16)
}

pub fn friends_peer_rects(vp: Viewport, peer_count: usize, page: u8) -> Vec<(usize, Rect, Rect)> {
    let y = drawer_y(vp) + 46;
    let start = (page as usize) * 2;
    let end = (start + 2).min(peer_count);
    (start..end)
        .enumerate()
        .map(|(slot, idx)| {
            let row = Rect::new(16, y + slot as i32 * 31, ROOM_W - 32, 28);
            let btn = Rect::new(row.x0 + row.w - 46, row.y0 + 5, 42, 18);
            (idx, row, btn)
        })
        .collect()
}

pub fn friends_connected_buttons(vp: Viewport) -> [Rect; 4] {
    let y = drawer_y(vp) + 84;
    let bw = 49;
    let gap = 4;
    let x0 = (ROOM_W - (4 * bw + 3 * gap)) / 2;
    [0, 1, 2, 3].map(|i| Rect::new(x0 + i * (bw + gap), y, bw, 22))
}

pub fn friends_gift_rects(vp: Viewport, page: u8) -> Vec<(usize, Rect)> {
    let y = drawer_y(vp) + 44;
    let bh = 52;
    if page == 0 {
        let bw = 38;
        let gap = 4;
        let x0 = (ROOM_W - (5 * bw + 4 * gap)) / 2;
        (0..5).map(|i| (i, Rect::new(x0 + i as i32 * (bw + gap), y, bw, bh))).collect()
    } else {
        let bw = 46;
        let gap = 6;
        let x0 = (ROOM_W - (4 * bw + 3 * gap)) / 2;
        (5..TREATS.len())
            .enumerate()
            .map(|(slot, idx)| (idx, Rect::new(x0 + slot as i32 * (bw + gap), y, bw, bh)))
            .collect()
    }
}

pub fn friends_card_rects(vp: Viewport) -> [Rect; 6] {
    let y = drawer_y(vp) + 30;
    let bw = 66;
    let bh = 32;
    let gap_x = 5;
    let gap_y = 6;
    let x0 = (ROOM_W - (3 * bw + 2 * gap_x)) / 2;
    [0, 1, 2, 3, 4, 5].map(|i| {
        let (r, c) = (i / 3, i % 3);
        Rect::new(x0 + c * (bw + gap_x), y + r * (bh + gap_y), bw, bh)
    })
}

pub fn friends_wave_bar_rect(vp: Viewport) -> Rect {
    let y = drawer_y(vp) + 106;
    Rect::new(40, y, ROOM_W - 80, 19)
}

pub fn care_rects(vp: Viewport) -> [Rect; 4] {
    let ty = vp.dock_y() - 48;
    let bw = 50;
    let bh = 38;
    let gap = 6;
    let total = 4 * bw + 3 * gap;
    let x0 = (ROOM_W - total) / 2;
    [0, 1, 2, 3].map(|i| Rect::new(x0 + i * (bw + gap), ty, bw, bh))
}

const DRAWER_H: i32 = 132;
const CONFIRM_H: i32 = 108;

fn drawer_y(vp: Viewport) -> i32 {
    (CORE_Y + 230).min(vp.view_y0 + vp.vis_h - DRAWER_H - 6)
}

fn confirm_dialog_y(vp: Viewport) -> i32 {
    drawer_y(vp) + (DRAWER_H - CONFIRM_H)
}

/// Hit rectangles for the live preview & confirm purchase dialog:
/// `(prev_item, next_item, cancel_btn, buy_btn, peek_pill, light_pill)`.
pub fn purchase_confirm_rects(vp: Viewport) -> (Rect, Rect, Rect, Rect, Rect, Rect) {
    let y = confirm_dialog_y(vp);
    let prev = Rect::new(16, y + 6, 22, 16);
    let next = Rect::new(ROOM_W - 38, y + 6, 22, 16);
    let cancel = Rect::new(16, y + 77, 96, 24);
    let buy = Rect::new(128, y + 77, 96, 24);
    let pill_y = vp.top_hud_y() + 34;
    let peek_pill = Rect::new(10, pill_y, 56, 16);
    let light_pill = Rect::new(ROOM_W - 66, pill_y, 56, 16);
    (prev, next, cancel, buy, peek_pill, light_pill)
}

pub fn wardrobe_tabs(vp: Viewport) -> ([Rect; 4], Rect) {
    let y = drawer_y(vp);
    let tabs = [
        Rect::new(14, y + 6, 44, 18),
        Rect::new(61, y + 6, 46, 18),
        Rect::new(110, y + 6, 46, 18),
        Rect::new(159, y + 6, 46, 18),
    ];
    let close = Rect::new(209, y + 6, 17, 18);
    (tabs, close)
}

pub fn wardrobe_pager(vp: Viewport) -> (Rect, Rect) {
    let y = drawer_y(vp) + 112;
    (Rect::new(16, y, 50, 15), Rect::new(ROOM_W - 66, y, 50, 15))
}

pub fn hat_rects(vp: Viewport, page: u8) -> Vec<(usize, Rect)> {
    let y = drawer_y(vp) + 28;
    let bw = 50;
    let bh = 38;
    let gap_x = 5;
    let gap_y = 5;
    let x0 = (ROOM_W - (4 * bw + 3 * gap_x)) / 2;
    let start = (page as usize) * 8;
    let end = (start + 8).min(HATS.len());
    (start..end)
        .enumerate()
        .map(|(slot, idx)| {
            let (r, c) = (slot as i32 / 4, slot as i32 % 4);
            (idx, Rect::new(x0 + c * (bw + gap_x), y + r * (bh + gap_y), bw, bh))
        })
        .collect()
}

pub fn theme_rects(vp: Viewport, page: u8) -> Vec<(usize, Rect)> {
    let y = drawer_y(vp) + 29;
    let start = (page as usize) * 3;
    let end = (start + 3).min(ROOM_THEMES.len());
    (start..end)
        .enumerate()
        .map(|(slot, idx)| (idx, Rect::new(16, y + slot as i32 * 27, ROOM_W - 32, 24)))
        .collect()
}

pub fn decor_slot_rects(vp: Viewport) -> [Rect; 3] {
    let y = drawer_y(vp) + 27;
    let bw = 66;
    let gap = 5;
    let x0 = (ROOM_W - (3 * bw + 2 * gap)) / 2;
    [0, 1, 2].map(|i| Rect::new(x0 + i * (bw + gap), y, bw, 14))
}

pub fn prop_rects(vp: Viewport) -> [Rect; 5] {
    let y = drawer_y(vp) + 45;
    let bw = 66;
    let bh = 38;
    let gap_x = 6;
    let gap_y = 4;
    let x0_top = (ROOM_W - (3 * bw + 2 * gap_x)) / 2;
    let x0_bot = (ROOM_W - (2 * bw + gap_x)) / 2;
    [
        Rect::new(x0_top, y, bw, bh),
        Rect::new(x0_top + bw + gap_x, y, bw, bh),
        Rect::new(x0_top + 2 * (bw + gap_x), y, bw, bh),
        Rect::new(x0_bot, y + bh + gap_y, bw, bh),
        Rect::new(x0_bot + bw + gap_x, y + bh + gap_y, bw, bh),
    ]
}

pub fn rename_button_rect(vp: Viewport) -> Rect {
    let card_y = drawer_y(vp);
    Rect::new(ROOM_W - 56, card_y + 28, 40, 14)
}

const KEYPAD_ROWS: [&str; 4] = [
    "ABCDEFGHI",
    "JKLMNOPQR",
    "STUVWXYZ!",
    "012345678",
];

pub fn text_input_rects(vp: Viewport) -> (Vec<(char, Rect)>, Rect, Rect, Rect, Rect, Rect) {
    let y = drawer_y(vp) - 24;
    let mut keys = Vec::with_capacity(37);
    let kw = 21;
    let kh = 18;
    let gap_x = 2;
    let gap_y = 3;
    let x0 = (ROOM_W - (9 * kw + 8 * gap_x)) / 2;
    let ky0 = y + 36;
    for (r, row) in KEYPAD_ROWS.iter().enumerate() {
        for (c, ch) in row.chars().enumerate() {
            keys.push((ch, Rect::new(x0 + c as i32 * (kw + gap_x), ky0 + r as i32 * (kh + gap_y), kw, kh)));
        }
    }
    let act_y = ky0 + 4 * (kh + gap_y) + 2;
    let nine = Rect::new(x0, act_y, 24, 19);
    let clr = Rect::new(x0 + 27, act_y, 36, 19);
    let del = Rect::new(x0 + 66, act_y, 44, 19);
    let ok = Rect::new(x0 + 113, act_y, 60, 19);
    let cancel = Rect::new(x0 + 176, act_y, 29, 19);
    keys.push(('9', nine));
    (keys, clr, del, ok, cancel, Rect::new(14, y + 14, ROOM_W - 28, 18))
}

pub fn shelf_card_rects(vp: Viewport) -> [Rect; 6] {
    let y = drawer_y(vp) + 31;
    let bw = 66;
    let bh = 44;
    let gap_x = 6;
    let gap_y = 6;
    let x0 = (ROOM_W - (3 * bw + 2 * gap_x)) / 2;
    [0, 1, 2, 3, 4, 5].map(|i| {
        let (r, c) = (i / 3, i % 3);
        Rect::new(x0 + c * (bw + gap_x), y + r * (bh + gap_y), bw, bh)
    })
}

pub fn adopt_rects(vp: Viewport) -> (Rect, Rect, Rect, Rect, Rect, Rect, [Rect; 4]) {
    let card_y = drawer_y(vp);
    let prev = Rect::new(14, CORE_Y + 150, 28, 32);
    let next = Rect::new(ROOM_W - 42, CORE_Y + 150, 28, 32);
    let confirm = Rect::new(66, card_y + 102, 108, 22);
    let close = Rect::new(208, card_y + 6, 18, 18);
    let lamp = Rect::new(16, card_y + 102, 42, 22);
    let weather = Rect::new(182, card_y + 102, 42, 22);
    let tabs = [
        Rect::new(14, card_y + 6, 42, 18),
        Rect::new(59, card_y + 6, 46, 18),
        Rect::new(108, card_y + 6, 50, 18),
        Rect::new(161, card_y + 6, 44, 18),
    ];
    (prev, next, confirm, close, lamp, weather, tabs)
}

pub fn vote_button_rect(vp: Viewport) -> Rect {
    let card_y = drawer_y(vp);
    Rect::new(28, card_y + 94, ROOM_W - 56, 26)
}

pub fn hit_test(vp: Viewport, overlay: Overlay, mp: MpHitState, rx: i32, ry: i32) -> Option<Hit> {
    if overlay == Overlay::None && mp.banner != BannerKind::None {
        let (bar, btn_a, btn_b) = mp_banner_rects(vp);
        if bar.contains(rx, ry) {
            return match mp.banner {
                BannerKind::Invite => {
                    if btn_b.contains(rx, ry) {
                        Some(Hit::FriendsDeclineInvite)
                    } else {
                        Some(Hit::FriendsAcceptInvite)
                    }
                }
                BannerKind::Playing => {
                    if btn_b.contains(rx, ry) {
                        Some(Hit::FriendsLeave)
                    } else if btn_a.contains(rx, ry) {
                        Some(Hit::FriendsOpenGift)
                    } else {
                        Some(Hit::FriendsTab(FriendsTab::Nearby))
                    }
                }
                BannerKind::None => None,
            };
        }
    }

    match overlay {
        Overlay::PurchaseConfirm { .. } => {
            let (prev, next, cancel, buy, peek_pill, light_pill) = purchase_confirm_rects(vp);
            if buy.contains(rx, ry) {
                return Some(Hit::PurchaseConfirm);
            }
            if cancel.contains(rx, ry) {
                return Some(Hit::PurchaseCancel);
            }
            if prev.contains(rx, ry) {
                return Some(Hit::PurchaseCycle(-1));
            }
            if next.contains(rx, ry) {
                return Some(Hit::PurchaseCycle(1));
            }
            if peek_pill.contains(rx, ry) {
                return Some(Hit::PurchaseTogglePeek);
            }
            if light_pill.contains(rx, ry) {
                return Some(Hit::PurchaseCycleLight);
            }
            None
        }
        Overlay::TextInput { .. } => {
            let (keys, clr, del, ok, cancel, _) = text_input_rects(vp);
            if cancel.contains(rx, ry) {
                return Some(Hit::TextCancel);
            }
            if ok.contains(rx, ry) {
                return Some(Hit::TextConfirm);
            }
            if del.contains(rx, ry) {
                return Some(Hit::TextBackspace);
            }
            if clr.contains(rx, ry) {
                return Some(Hit::TextClear);
            }
            for (ch, r) in keys {
                if r.contains(rx, ry) {
                    return Some(Hit::TextKey(ch));
                }
            }
            None
        }
        Overlay::Friends { tab, page } => {
            let (tabs, close) = friends_tabs(vp);
            if close.contains(rx, ry) {
                return Some(Hit::FriendsClose);
            }
            if tabs[0].contains(rx, ry) {
                return Some(Hit::FriendsTab(FriendsTab::Nearby));
            }
            if tabs[1].contains(rx, ry) {
                return Some(Hit::FriendsTab(FriendsTab::Gift));
            }
            if tabs[2].contains(rx, ry) {
                return Some(Hit::FriendsTab(FriendsTab::Card));
            }
            match tab {
                FriendsTab::Nearby => {
                    if friends_lan_toggle_rect(vp).contains(rx, ry) {
                        return Some(Hit::FriendsToggleLan);
                    }
                    if friends_relay_toggle_rect(vp).contains(rx, ry) {
                        return Some(Hit::FriendsHostRelay);
                    }
                    if !mp.connected && friends_join_code_rect(vp).contains(rx, ry) {
                        return Some(Hit::FriendsJoinRelay);
                    }
                    if mp.connected {
                        let [wave, jam, gift, bye] = friends_connected_buttons(vp);
                        if wave.contains(rx, ry) {
                            return Some(Hit::FriendsWave);
                        }
                        if jam.contains(rx, ry) {
                            return Some(Hit::FriendsJam);
                        }
                        if gift.contains(rx, ry) {
                            return Some(Hit::FriendsTab(FriendsTab::Gift));
                        }
                        if bye.contains(rx, ry) {
                            return Some(Hit::FriendsLeave);
                        }
                    } else if !mp.outgoing {
                        for (idx, row, _btn) in friends_peer_rects(vp, mp.peer_count, page) {
                            if row.contains(rx, ry) {
                                return Some(Hit::FriendsInvitePeer(idx));
                            }
                        }
                    }
                }
                FriendsTab::Gift => {
                    let (prev_p, next_p) = wardrobe_pager(vp);
                    if prev_p.contains(rx, ry) {
                        return Some(Hit::FriendsPage(-1));
                    }
                    if next_p.contains(rx, ry) {
                        return Some(Hit::FriendsPage(1));
                    }
                    for (idx, r) in friends_gift_rects(vp, page) {
                        if r.contains(rx, ry) {
                            return Some(Hit::FriendsGiftTreat(idx));
                        }
                    }
                }
                FriendsTab::Card => {
                    for (i, r) in friends_card_rects(vp).iter().enumerate() {
                        if r.contains(rx, ry) {
                            return Some(Hit::FriendsSendCard(i));
                        }
                    }
                    if friends_wave_bar_rect(vp).contains(rx, ry) {
                        return Some(Hit::FriendsWave);
                    }
                }
            }
            None
        }
        Overlay::Toys => {
            let (cards, close) = toy_drawer_rects(vp);
            if close.contains(rx, ry) {
                return Some(Hit::ToysClose);
            }
            for (i, r) in cards.iter().enumerate() {
                if r.contains(rx, ry) {
                    return Some(Hit::ToyItem(i));
                }
            }
            None
        }
        Overlay::Wardrobe { tab, page } => {
            let (tabs, close) = wardrobe_tabs(vp);
            if close.contains(rx, ry) {
                return Some(Hit::WardrobeClose);
            }
            if tabs[0].contains(rx, ry) {
                return Some(Hit::WardrobeTab(WardrobeTab::Hats));
            }
            if tabs[1].contains(rx, ry) {
                return Some(Hit::WardrobeTab(WardrobeTab::Rooms));
            }
            if tabs[2].contains(rx, ry) {
                return Some(Hit::WardrobeTab(WardrobeTab::Decor));
            }
            if tabs[3].contains(rx, ry) {
                return Some(Hit::WardrobeTab(WardrobeTab::Shelf));
            }
            match tab {
                WardrobeTab::Hats => {
                    let (prev_p, next_p) = wardrobe_pager(vp);
                    if prev_p.contains(rx, ry) {
                        return Some(Hit::WardrobePage(-1));
                    }
                    if next_p.contains(rx, ry) {
                        return Some(Hit::WardrobePage(1));
                    }
                    for (idx, r) in hat_rects(vp, page) {
                        if r.contains(rx, ry) {
                            return Some(Hit::HatItem(idx));
                        }
                    }
                }
                WardrobeTab::Rooms => {
                    let (prev_p, next_p) = wardrobe_pager(vp);
                    if prev_p.contains(rx, ry) {
                        return Some(Hit::WardrobePage(-1));
                    }
                    if next_p.contains(rx, ry) {
                        return Some(Hit::WardrobePage(1));
                    }
                    for (idx, r) in theme_rects(vp, page) {
                        if r.contains(rx, ry) {
                            return Some(Hit::ThemeItem(idx));
                        }
                    }
                }
                WardrobeTab::Decor => {
                    for (slot, sr) in decor_slot_rects(vp).iter().enumerate() {
                        if sr.contains(rx, ry) {
                            return Some(Hit::DecorSlot(slot as u8));
                        }
                    }
                    for (i, r) in prop_rects(vp).iter().enumerate() {
                        if r.contains(rx, ry) {
                            return Some(if page == 2 { Hit::WallDecorItem(i) } else { Hit::PropItem(i) });
                        }
                    }
                }
                WardrobeTab::Shelf => {
                    for (i, r) in shelf_card_rects(vp).iter().enumerate() {
                        if r.contains(rx, ry) {
                            return Some(Hit::ShelfItem(i));
                        }
                    }
                }
            }
            None
        }
        Overlay::Pets { first_time, tab, .. } => {
            let (prev, next, confirm, close, lamp, weather, tabs) = adopt_rects(vp);
            if !first_time {
                if close.contains(rx, ry) {
                    return Some(Hit::AdoptClose);
                }
                if tabs[0].contains(rx, ry) {
                    return Some(Hit::PetsTab(PetsTab::Pets));
                }
                if tabs[1].contains(rx, ry) {
                    return Some(Hit::PetsTab(PetsTab::Diary));
                }
                if tabs[2].contains(rx, ry) {
                    return Some(Hit::PetsTab(PetsTab::Quests));
                }
                if tabs[3].contains(rx, ry) {
                    return Some(Hit::PetsTab(PetsTab::Vote));
                }
            }
            if tab == PetsTab::Diary {
                let (prev_p, next_p) = wardrobe_pager(vp);
                if prev_p.contains(rx, ry) {
                    return Some(Hit::DiaryPage(-1));
                }
                if next_p.contains(rx, ry) {
                    return Some(Hit::DiaryPage(1));
                }
            }
            if tab == PetsTab::Vote && vote_button_rect(vp).contains(rx, ry) {
                return Some(Hit::OpenSupport);
            }
            if tab == PetsTab::Pets {
                if !first_time && rename_button_rect(vp).contains(rx, ry) {
                    return Some(Hit::OpenRename);
                }
                if prev.contains(rx, ry) {
                    return Some(Hit::AdoptPrev);
                }
                if next.contains(rx, ry) {
                    return Some(Hit::AdoptNext);
                }
                if confirm.contains(rx, ry) {
                    return Some(Hit::AdoptConfirm);
                }
                if !first_time && lamp.contains(rx, ry) {
                    return Some(Hit::ToggleLamp);
                }
                if !first_time && weather.contains(rx, ry) {
                    return Some(Hit::CycleWeather);
                }
            }
            None
        }
        Overlay::Treats { page } => {
            let (p_prev, p_next) = treat_pager_rects(vp);
            if p_prev.contains(rx, ry) {
                return Some(Hit::TreatPage(-1));
            }
            if p_next.contains(rx, ry) {
                return Some(Hit::TreatPage(1));
            }
            for (idx, r) in treat_rects(vp, page) {
                if r.contains(rx, ry) {
                    return Some(Hit::Treat(idx));
                }
            }
            for (i, r) in dock_rects(vp).iter().enumerate() {
                if r.contains(rx, ry) {
                    return Some(Hit::Dock(i));
                }
            }
            None
        }
        Overlay::Games => {
            for (i, r) in game_rects(vp).iter().enumerate() {
                if r.contains(rx, ry) {
                    return Some(Hit::GameChoice(i));
                }
            }
            for (i, r) in dock_rects(vp).iter().enumerate() {
                if r.contains(rx, ry) {
                    return Some(Hit::Dock(i));
                }
            }
            None
        }
        Overlay::Care => {
            for (i, r) in care_rects(vp).iter().enumerate() {
                if r.contains(rx, ry) {
                    return Some(Hit::CareChoice(i));
                }
            }
            for (i, r) in dock_rects(vp).iter().enumerate() {
                if r.contains(rx, ry) {
                    return Some(Hit::Dock(i));
                }
            }
            None
        }
        Overlay::None => {
            let ty = vp.top_hud_y();
            if Rect::new(ROOM_W - 48, ty, 38, 16).contains(rx, ry) {
                return Some(Hit::TopWeather);
            }
            if Rect::new(ROOM_W - 65, ty, 17, 16).contains(rx, ry) {
                return Some(Hit::TopMute);
            }
            if Rect::new(112, ty, 60, 16).contains(rx, ry) {
                return Some(Hit::TopCoins);
            }
            if Rect::new(62, ty, 50, 16).contains(rx, ry) {
                return Some(Hit::TopBond);
            }
            for (i, r) in dock_rects(vp).iter().enumerate() {
                if r.contains(rx, ry) {
                    return Some(Hit::Dock(i));
                }
            }
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    vp: Viewport,
    state: &State,
    scene_room: scene::Room,
    sick: bool,
    clock: u32,
    overlay: Overlay,
    brush_mode: bool,
    brush_strokes: u32,
    brush_cd_rem: u64,
    rally: u32,
    toast: Option<&str>,
    pressed: Option<Hit>,
    cursor: Option<(i32, i32)>,
    mp: &HudMultiplayer<'_>,
    text_buf: &str,
    active_toy: Option<usize>,
) {
    let night = scene_room.night();
    let pal = Palette::for_night(night);

    match overlay {
        Overlay::PurchaseConfirm { item, preview_light, peek_orig } => {
            draw_top_bar(c, vp, state, clock, &pal);
            draw_purchase_confirm(c, vp, state, item, scene_room, preview_light, peek_orig, pressed, &pal);
            if let Some(msg) = toast {
                draw_toast(c, vp, msg, &pal, confirm_dialog_y(vp) - 20);
            }
        }
        Overlay::Toys => {
            draw_top_bar(c, vp, state, clock, &pal);
            draw_toys_drawer(c, vp, state, active_toy, pressed, &pal);
            if let Some(msg) = toast {
                draw_toast(c, vp, msg, &pal, drawer_y(vp) - 20);
            }
        }
        Overlay::TextInput { kind } => {
            draw_top_bar(c, vp, state, clock, &pal);
            draw_text_input(c, vp, kind, text_buf, clock, pressed, &pal);
            if let Some(msg) = toast {
                draw_toast(c, vp, msg, &pal, drawer_y(vp) - 42);
            }
        }
        Overlay::Friends { tab, page } => {
            draw_top_bar(c, vp, state, clock, &pal);
            draw_friends_drawer(c, vp, state, tab, page, clock, pressed, mp, &pal);
            if let Some(msg) = toast {
                draw_toast(c, vp, msg, &pal, drawer_y(vp) - 20);
            }
        }
        Overlay::Pets { browsing, first_time, tab, page } => {
            draw_pets_drawer(c, vp, state, browsing, first_time, tab, page, &pal);
            if let Some(msg) = toast {
                draw_toast(c, vp, msg, &pal, drawer_y(vp) - 20);
            }
        }
        Overlay::Wardrobe { tab, page } => {
            draw_top_bar(c, vp, state, clock, &pal);
            draw_wardrobe(c, vp, state, tab, page, &pal);
            if let Some(msg) = toast {
                draw_toast(c, vp, msg, &pal, drawer_y(vp) - 20);
            }
        }
        Overlay::None | Overlay::Treats { .. } | Overlay::Games | Overlay::Care => {
            draw_top_bar(c, vp, state, clock, &pal);
            let show_mp_bar = overlay == Overlay::None && (mp.incoming_invite.is_some() || mp.visitor_name.is_some());
            if show_mp_bar {
                draw_mp_banner(c, vp, clock, pressed, mp, &pal);
            }
            if rally >= 2 {
                let txt = format!("RALLY X{rally}!");
                let w = font::width(&txt) + 14;
                let rx = (ROOM_W - w) / 2;
                let ry = CORE_Y + 8;
                draw_bevel_rect(c, rx, ry, w, 16, 6, pal.active_bg, pal.active_border, false, &pal);
                font::draw_centered(c, ROOM_W / 2, ry + 5, &txt, pal.text, Some(pal.shadow));
            }
            if brush_mode && overlay == Overlay::None && !show_mp_bar {
                draw_brush_pill(c, vp, brush_strokes, brush_cd_rem, &pal);
            }
            let toast_y = match overlay {
                Overlay::None if brush_mode || show_mp_bar => vp.dock_y() - 44,
                Overlay::None => vp.dock_y() - 22,
                Overlay::Treats { .. } => vp.dock_y() - 84,
                Overlay::Games => vp.dock_y() - 108,
                _ => vp.dock_y() - 68,
            };
            if let Some(msg) = toast {
                draw_toast(c, vp, msg, &pal, toast_y);
            }
            match overlay {
                Overlay::Treats { page } => draw_treat_tray(c, vp, state, page, pressed, &pal),
                Overlay::Games => draw_games_tray(c, vp, pressed, mp, &pal),
                Overlay::Care => draw_care_tray(c, vp, state, brush_mode, pressed, &pal),
                _ => {}
            }
            draw_dock(c, vp, state, sick, clock, overlay, brush_mode, pressed, mp, &pal);
            if brush_mode
                && let Some((cx, cy)) = cursor
            {
                sprite::UI_BRUSH.draw(c, cx - 10, cy - 10, 1, |col, _, _| col);
            }
        }
    }
}

fn draw_brush_pill(c: &mut Canvas, vp: Viewport, strokes: u32, cd_rem: u64, pal: &Palette) {
    let y = vp.dock_y() - 24;
    let w = 156;
    let x = (ROOM_W - w) / 2;
    draw_bevel_rect(c, x, y, w, 18, 6, pal.bg, pal.active_border, false, pal);
    if cd_rem > 0 {
        let txt = format!("CLEAN! READY IN {}S", cd_rem);
        font::draw_centered(c, ROOM_W / 2, y + 6, &txt, pal.subtext, None);
    } else {
        font::draw(c, x + 7, y + 6, "GROOM", pal.text, None);
        let gx = x + 44;
        let gw = w - 52;
        c.fill_round_rect(gx, y + 6, gw, 6, 3, pal.track, None);
        let fw = ((gw - 2) * strokes.min(10) as i32 / 10).max(if strokes > 0 { 3 } else { 0 });
        draw_gloss_bar(c, gx + 1, y + 7, fw, 4, rgb(118, 224, 248));
    }
}

fn draw_mini_icon(c: &mut Canvas, kind: usize, x: i32, y: i32, col: u32) {
    let bits: [u8; 7] = match kind {
        // 0: Tiny pixel apple (Hunger)
        0 => [0b00110, 0b00100, 0b01110, 0b11111, 0b11111, 0b11111, 0b01110],
        // 1: Tiny pixel heart (Happy)
        1 => [0b00000, 0b01010, 0b11111, 0b11111, 0b01110, 0b00100, 0b00000],
        // 2: Tiny pixel bolt (Energy)
        _ => [0b00110, 0b01100, 0b11110, 0b00110, 0b01100, 0b11000, 0b00000],
    };
    for (ry, &row) in bits.iter().enumerate() {
        for rx in 0..5 {
            if (row >> (4 - rx)) & 1 != 0 {
                c.put(x + rx, y + ry as i32, col);
            }
        }
    }
}

fn draw_speaker_icon(c: &mut Canvas, x: i32, y: i32, muted: bool, col: u32, mute_col: u32) {
    // Tiny crisp 9x7 speaker glyph
    let body: [(i32, i32); 11] = [
        (0, 2), (0, 3), (0, 4),
        (1, 2), (1, 3), (1, 4),
        (2, 1), (2, 2), (2, 3), (2, 4), (2, 5),
    ];
    let c0 = if muted { mute_col } else { col };
    for &(dx, dy) in &body {
        c.put(x + dx, y + dy, c0);
    }
    c.put(x + 3, y, c0);
    c.put(x + 3, y + 1, c0);
    c.put(x + 3, y + 2, c0);
    c.put(x + 3, y + 3, c0);
    c.put(x + 3, y + 4, c0);
    c.put(x + 3, y + 5, c0);
    c.put(x + 3, y + 6, c0);
    if muted {
        for k in 0..5 {
            c.put(x + 5 + k / 2, y + 1 + k, rgb(236, 98, 98));
            c.put(x + 7 - k / 2, y + 1 + k, rgb(236, 98, 98));
        }
    } else {
        c.put(x + 5, y + 2, col);
        c.put(x + 5, y + 4, col);
        c.put(x + 6, y + 3, col);
        c.put(x + 7, y + 1, col);
        c.put(x + 8, y + 2, col);
        c.put(x + 8, y + 3, col);
        c.put(x + 8, y + 4, col);
        c.put(x + 7, y + 5, col);
    }
}

fn draw_top_bar(c: &mut Canvas, vp: Viewport, state: &State, clock: u32, pal: &Palette) {
    let y = vp.top_hud_y();
    let x = 10;
    let w = ROOM_W - 20;
    let h = 30;
    draw_bevel_rect(c, x, y, w, h, 7, pal.bg, pal.border, false, pal);

    let full_name = state.display_name();
    let short_name = &full_name[..full_name.len().min(9)];
    font::draw(c, x + 6, y + 5, short_name, pal.text, Some(pal.shadow));
    font::draw(c, x + 64, y + 5, &format!("^LV.{}", state.bond_level()), rgb(242, 102, 152), Some(pal.shadow));
    font::draw(c, x + 112, y + 5, &format!("*{}", state.coins), rgb(246, 178, 42), Some(pal.shadow));

    // Compact clickable audio mute icon beside Weather
    draw_speaker_icon(c, ROOM_W - 60, y + 5, state.muted, pal.text, pal.subtext);

    let w_txt = if state.auto_weather {
        match state.weather {
            crate::scene::Weather::Clear => "AUTO",
            crate::scene::Weather::Rain => "RAIN*",
            crate::scene::Weather::Snow => "SNOW*",
        }
    } else {
        state.weather.label()
    };
    font::draw(c, x + w - 5 - font::width(w_txt), y + 5, w_txt, pal.subtext, None);

    let bar_y = y + 17;
    let bar_w = 56;
    let bar_h = 7;
    let pulse = (clock / 18).is_multiple_of(2);
    let items = [
        (0usize, state.hunger, rgb(248, 156, 56)),
        (1usize, state.happy, rgb(248, 102, 158)),
        (2usize, state.energy, rgb(88, 198, 246)),
    ];
    for (i, &(icon_kind, val, col)) in items.iter().enumerate() {
        let bx = x + 7 + i as i32 * 70;
        let low = val < 250;
        let ic_col = if low && pulse { rgb(250, 92, 92) } else { col };
        draw_mini_icon(c, icon_kind, bx, bar_y, ic_col);
        let gx = bx + 8;
        let track_bd = Some(if low && pulse { rgb(250, 98, 98) } else { pal.border });
        c.fill_round_rect(gx, bar_y, bar_w, bar_h, 3, pal.track, track_bd);
        let fill_w = ((bar_w - 2) * val.clamp(0, 1000) / 1000).max(if val > 0 { 2 } else { 0 });
        draw_gloss_bar(c, gx + 1, bar_y + 1, fill_w, bar_h - 2, col);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_dock(
    c: &mut Canvas,
    vp: Viewport,
    state: &State,
    sick: bool,
    clock: u32,
    overlay: Overlay,
    brush_mode: bool,
    pressed: Option<Hit>,
    mp: &HudMultiplayer<'_>,
    pal: &Palette,
) {
    let dy = vp.dock_y();
    draw_bevel_rect(c, 6, dy - 2, ROOM_W - 12, 38, 10, pal.bg, pal.border, false, pal);

    let pulse = (clock / 22).is_multiple_of(2);
    let rects = dock_rects(vp);
    for (i, r) in rects.iter().enumerate() {
        let active = (i == 0 && matches!(overlay, Overlay::Treats { .. }))
            || (i == 1 && matches!(overlay, Overlay::Games | Overlay::Toys | Overlay::Friends { .. }))
            || (i == 2 && (overlay == Overlay::Care || brush_mode))
            || (i == 3 && matches!(overlay, Overlay::Wardrobe { .. }));
        let down = pressed == Some(Hit::Dock(i));
        let y_off = if down { 1 } else { 0 };
        let bg = if active || down { pal.active_bg } else { pal.bg_alt };
        let bd = if active || down { pal.active_border } else { pal.border };
        draw_bevel_rect(c, r.x0, r.y0 + y_off, r.w, r.h, 7, bg, bd, down || active, pal);

        let cx = r.x0 + r.w / 2;
        let cy = r.y0 + r.h / 2 + y_off;
        match i {
            0 => sprite::ICON_FEED.draw(c, cx - 12, cy - 12, 2, |col, _, _| col),
            1 => sprite::ICON_PLAY.draw(c, cx - 12, cy - 12, 2, |col, _, _| col),
            2 if sick => sprite::UI_TEA.draw(c, cx - 10, cy - 10, 1, |col, _, _| col),
            2 => sprite::UI_BRUSH.draw(c, cx - 10, cy - 10, 1, |col, _, _| col),
            3 => sprite::HAT_CROWN.draw(c, cx - 11, cy - 9, 1, |col, _, _| col),
            _ => sprite::UI_PAW.draw(c, cx - 10, cy - 10, 1, |col, _, _| col),
        }

        // Subtle need/quest/multiplayer notification dot on top-right corner of dock icons!
        let badge = match i {
            0 if state.hunger < 280 => Some(rgb(252, 148, 52)),
            1 if mp.visitor_name.is_some() || mp.incoming_invite.is_some() => Some(rgb(98, 214, 134)),
            1 if state.happy < 280 => Some(rgb(252, 98, 152)),
            2 if sick || state.energy < 240 => Some(rgb(92, 202, 250)),
            4 if state.quest_done != 0b111 => Some(rgb(248, 188, 48)),
            _ => None,
        };
        if let Some(col) = badge {
            let dot_r = if i < 3 && pulse { 3 } else { 2 };
            c.fill_circle(r.x0 + r.w - 5, r.y0 + y_off + 5, dot_r + 1, pal.bg);
            c.fill_circle(r.x0 + r.w - 5, r.y0 + y_off + 5, dot_r, col);
        }
    }
}

fn draw_treat_tray(c: &mut Canvas, vp: Viewport, state: &State, page: u8, pressed: Option<Hit>, pal: &Palette) {
    let ty = treat_tray_y(vp);
    c.fill_round_rect(6, ty, ROOM_W - 12, 60, 9, pal.bg, Some(pal.border));

    let (p_prev, p_next) = treat_pager_rects(vp);
    c.fill_round_rect(p_prev.x0, p_prev.y0, p_prev.w, p_prev.h, 4, pal.bg_alt, Some(pal.border));
    font::draw_centered(c, p_prev.x0 + p_prev.w / 2, p_prev.y0 + 4, "<", pal.text, None);
    c.fill_round_rect(p_next.x0, p_next.y0, p_next.w, p_next.h, 4, pal.bg_alt, Some(pal.border));
    font::draw_centered(c, p_next.x0 + p_next.w / 2, p_next.y0 + 4, ">", pal.text, None);

    let title = if page == 0 { "PANTRY TREATS (1/2)" } else { "GOURMET MENU (2/2)" };
    font::draw_centered(c, ROOM_W / 2, ty + 7, title, pal.text, None);

    let fav = SPECIES[state.pet as usize % SPECIES.len()].favorite_treat;
    for (idx, r) in treat_rects(vp, page) {
        let treat = &TREATS[idx];
        let is_fav = idx == fav;
        let down = pressed == Some(Hit::Treat(idx));
        let y_off = if down { 1 } else { 0 };
        let stock = state.pantry[idx];
        let bg = if is_fav || down { pal.active_bg } else { pal.bg_alt };
        let bd = if is_fav || down { pal.active_border } else { pal.border };
        c.fill_round_rect(r.x0, r.y0 + y_off, r.w, r.h, 7, bg, Some(bd));

        let iw = treat.icon.w * treat.scale;
        let ih = treat.icon.h * treat.scale;
        let icon_y = r.y0 + y_off + (26 - ih) / 2 + 2;
        treat.icon.draw(c, r.x0 + (r.w - iw) / 2, icon_y, treat.scale, |col, _, _| col);

        if is_fav {
            font::draw(c, r.x0 + r.w - 7, r.y0 + y_off + 2, "*", rgb(248, 184, 48), None);
        }

        let (tag, tcol) = if treat.cost == 0 {
            ("FREE".to_owned(), rgb(96, 184, 118))
        } else if stock > 0 {
            (format!("X{stock}"), pal.text)
        } else if state.coins >= treat.cost {
            (format!("*{}", treat.cost), rgb(244, 174, 44))
        } else {
            (format!("*{}", treat.cost), rgb(188, 128, 122))
        };
        font::draw_centered(c, r.x0 + r.w / 2, r.y0 + y_off + 28, &tag, tcol, None);
    }
}

fn draw_games_tray(
    c: &mut Canvas,
    vp: Viewport,
    pressed: Option<Hit>,
    mp: &HudMultiplayer<'_>,
    pal: &Palette,
) {
    let rects = game_rects(vp);
    let ty = rects[0].y0 - 4;
    let th = (rects[5].y0 + rects[5].h + 4) - ty;
    c.fill_round_rect(6, ty, ROOM_W - 12, th, 9, pal.bg, Some(pal.border));
    let labels = ["BALL", "TOYS", "BATTLE", "CATCH", "ORBS", "VISIT"];
    for (i, r) in rects.iter().enumerate() {
        let active = i == 5 && (mp.visitor_name.is_some() || mp.active);
        let down = pressed == Some(Hit::GameChoice(i));
        let y_off = if down { 1 } else { 0 };
        let bg = if active || down { pal.active_bg } else { pal.bg_alt };
        let bd = if active || down { pal.active_border } else { pal.border };
        draw_bevel_rect(c, r.x0, r.y0 + y_off, r.w, r.h, 7, bg, bd, down || active, pal);
        let cx = r.x0 + r.w / 2;
        match i {
            0 => sprite::BALL.draw(c, cx - 12, r.y0 + y_off + 2, 2, |col, _, _| col),
            1 => scene::draw_toy_icon(c, 0, cx - 12, r.y0 + y_off + 2, 2, |col, _, _| col),
            2 => crate::battle::draw_battle_icon(c, cx - 12, r.y0 + y_off + 1, 2),
            3 => sprite::MG_BERRY.draw(c, cx - 10, r.y0 + y_off + 3, 1, |col, _, _| col),
            4 => sprite::UI_MELODY.draw(c, cx - 10, r.y0 + y_off + 3, 1, |col, _, _| col),
            _ => sprite::UI_GIFT.draw(c, cx - 10, r.y0 + y_off + 3, 1, |col, _, _| col),
        }
        font::draw_centered(c, cx, r.y0 + y_off + 26, labels[i], pal.text, None);
        if i == 5 && (mp.visitor_name.is_some() || mp.incoming_invite.is_some() || !mp.peers.is_empty()) {
            c.fill_circle(r.x0 + r.w - 5, r.y0 + y_off + 5, 3, rgb(98, 214, 134));
        }
    }
}

fn draw_toys_drawer(
    c: &mut Canvas,
    vp: Viewport,
    state: &State,
    active_toy: Option<usize>,
    pressed: Option<Hit>,
    pal: &Palette,
) {
    let y = drawer_y(vp);
    draw_bevel_rect(c, 8, y, ROOM_W - 16, DRAWER_H, 10, pal.bg, pal.border, false, pal);

    let (cards, close) = toy_drawer_rects(vp);
    let owned_cnt = (0..TOYS.len()).filter(|&i| (state.unlocked_toys & (1 << i)) != 0).count();
    let title = format!("TOY BOX ({owned_cnt}/{})", TOYS.len());
    font::draw(c, 16, y + 11, &title, pal.text, Some(pal.shadow));
    c.fill_round_rect(close.x0, close.y0, close.w, close.h, 5, pal.bg_alt, Some(pal.border));
    font::draw_centered(c, close.x0 + close.w / 2, close.y0 + 6, "X", pal.text, None);

    let fav_toy = species_fav_toy(state.pet as usize);
    for (i, (r, toy)) in cards.iter().zip(TOYS.iter()).enumerate() {
        let owned = (state.unlocked_toys & (1 << i)) != 0;
        let playing = active_toy == Some(i);
        let down = pressed == Some(Hit::ToyItem(i));
        let y_off = if down { 1 } else { 0 };
        let bg = if playing || down { pal.active_bg } else { pal.bg_alt };
        let bd = if playing || (owned && i == fav_toy) { pal.active_border } else { pal.border };
        draw_bevel_rect(c, r.x0, r.y0 + y_off, r.w, r.h, 6, bg, bd, playing || down, pal);

        let cx = r.x0 + r.w / 2;
        scene::draw_toy_icon(c, i, cx - 12, r.y0 + y_off + 3, 2, |col, _, _| {
            if owned { col } else { shade(col, 118) }
        });
        if i == fav_toy {
            font::draw(c, r.x0 + r.w - 8, r.y0 + y_off + 3, "*", rgb(248, 184, 48), None);
        }
        font::draw_centered(c, cx, r.y0 + y_off + 28, toy.short, pal.text, None);
        let (tag, tcol) = if playing {
            ("PLAYING".to_owned(), rgb(96, 184, 118))
        } else if owned {
            ("PLAY".to_owned(), pal.subtext)
        } else if state.coins >= toy.cost {
            (format!("*{}", toy.cost), rgb(244, 174, 44))
        } else {
            (format!("*{}", toy.cost), rgb(188, 128, 122))
        };
        font::draw_centered(c, cx, r.y0 + y_off + 37, &tag, tcol, None);
    }
}

fn draw_mp_banner(
    c: &mut Canvas,
    vp: Viewport,
    clock: u32,
    pressed: Option<Hit>,
    mp: &HudMultiplayer<'_>,
    pal: &Palette,
) {
    let (bar, btn_a, btn_b) = mp_banner_rects(vp);
    if let Some(inv) = mp.incoming_invite {
        draw_bevel_rect(c, bar.x0, bar.y0, bar.w, bar.h, 6, pal.active_bg, pal.active_border, false, pal);
        let msg = format!("^ {} INVITES!", &inv.name[..inv.name.len().min(9)]);
        font::draw(c, bar.x0 + 6, bar.y0 + 5, &msg, pal.text, Some(pal.shadow));
        let a_down = pressed == Some(Hit::FriendsAcceptInvite);
        let b_down = pressed == Some(Hit::FriendsDeclineInvite);
        draw_bevel_rect(c, btn_a.x0, btn_a.y0, btn_a.w, btn_a.h, 4, rgb(88, 186, 118), pal.active_border, a_down, pal);
        font::draw_centered(c, btn_a.x0 + btn_a.w / 2, btn_a.y0 + 4, "JOIN", rgb(255, 255, 255), None);
        draw_bevel_rect(c, btn_b.x0, btn_b.y0, btn_b.w, btn_b.h, 4, pal.bg_alt, pal.border, b_down, pal);
        font::draw_centered(c, btn_b.x0 + btn_b.w / 2, btn_b.y0 + 4, "NO", pal.text, None);
    } else if let Some(name) = mp.visitor_name {
        draw_bevel_rect(c, bar.x0, bar.y0, bar.w, bar.h, 6, pal.bg, pal.active_border, false, pal);
        let pulse_col = if (clock / 20).is_multiple_of(2) { rgb(98, 214, 134) } else { rgb(242, 102, 152) };
        font::draw(c, bar.x0 + 6, bar.y0 + 5, "^", pulse_col, None);
        let lbl = format!("VISIT: {}", &name[..name.len().min(10)]);
        font::draw(c, bar.x0 + 15, bar.y0 + 5, &lbl, pal.text, Some(pal.shadow));
        let a_down = pressed == Some(Hit::FriendsOpenGift);
        let b_down = pressed == Some(Hit::FriendsLeave);
        draw_bevel_rect(c, btn_a.x0, btn_a.y0, btn_a.w, btn_a.h, 4, pal.active_bg, pal.active_border, a_down, pal);
        font::draw_centered(c, btn_a.x0 + btn_a.w / 2, btn_a.y0 + 4, "GIFT", pal.text, None);
        draw_bevel_rect(c, btn_b.x0, btn_b.y0, btn_b.w, btn_b.h, 4, pal.bg_alt, pal.border, b_down, pal);
        font::draw_centered(c, btn_b.x0 + btn_b.w / 2, btn_b.y0 + 4, "BYE", pal.text, None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_friends_drawer(
    c: &mut Canvas,
    vp: Viewport,
    state: &State,
    tab: FriendsTab,
    page: u8,
    clock: u32,
    pressed: Option<Hit>,
    mp: &HudMultiplayer<'_>,
    pal: &Palette,
) {
    let y = drawer_y(vp);
    c.fill_round_rect(10, y, ROOM_W - 20, DRAWER_H, 9, pal.bg, Some(pal.border));

    let (tabs, close) = friends_tabs(vp);
    let specs = [
        ("NEARBY", FriendsTab::Nearby),
        ("GIFT", FriendsTab::Gift),
        ("CARDS", FriendsTab::Card),
    ];
    for (r, &(lbl, t)) in tabs.iter().zip(specs.iter()) {
        let on = t == tab;
        c.fill_round_rect(
            r.x0,
            r.y0,
            r.w,
            r.h,
            5,
            if on { pal.active_bg } else { pal.bg_alt },
            Some(if on { pal.active_border } else { pal.border }),
        );
        font::draw_centered(c, r.x0 + r.w / 2, r.y0 + 6, lbl, pal.text, None);
    }
    c.fill_round_rect(close.x0, close.y0, close.w, close.h, 5, pal.bg_alt, Some(pal.border));
    font::draw_centered(c, close.x0 + close.w / 2, close.y0 + 6, "X", pal.text, None);

    match tab {
        FriendsTab::Nearby => {
            let lan_btn = friends_lan_toggle_rect(vp);
            let relay_btn = friends_relay_toggle_rect(vp);
            let status_txt = if let Some(name) = mp.visitor_name {
                let tag = if mp.via_relay { "RLY" } else { "LAN" };
                format!("{tag}: {}", &name[..name.len().min(9)])
            } else if mp.via_relay {
                mp.relay_status.unwrap_or("RELAY ON").to_owned()
            } else if mp.active {
                let dots = match (clock / 22) % 4 {
                    0 => "",
                    1 => ".",
                    2 => "..",
                    _ => "...",
                };
                format!("LAN SCAN{dots}")
            } else {
                "OFFLINE".to_owned()
            };
            let status_col = if mp.visitor_name.is_some() || mp.active {
                rgb(98, 214, 134)
            } else {
                pal.subtext
            };
            font::draw(c, 16, y + 31, &status_txt, status_col, None);

            let lan_on = mp.active && !mp.via_relay;
            draw_bevel_rect(
                c,
                lan_btn.x0,
                lan_btn.y0,
                lan_btn.w,
                lan_btn.h,
                5,
                if lan_on { pal.active_bg } else { pal.bg_alt },
                if lan_on { pal.active_border } else { pal.border },
                pressed == Some(Hit::FriendsToggleLan),
                pal,
            );
            font::draw_centered(c, lan_btn.x0 + lan_btn.w / 2, lan_btn.y0 + 4, if lan_on { "LAN*" } else { "LAN" }, pal.text, None);

            let rly_on = mp.active && mp.via_relay;
            draw_bevel_rect(
                c,
                relay_btn.x0,
                relay_btn.y0,
                relay_btn.w,
                relay_btn.h,
                5,
                if rly_on { pal.active_bg } else { pal.bg_alt },
                if rly_on { pal.active_border } else { pal.border },
                pressed == Some(Hit::FriendsHostRelay),
                pal,
            );
            font::draw_centered(c, relay_btn.x0 + relay_btn.w / 2, relay_btn.y0 + 4, if rly_on { "RLY*" } else { "RELAY" }, pal.text, None);

            if let Some(vname) = mp.visitor_name {
                let sp = &SPECIES[mp.visitor_species % SPECIES.len()];
                let card = Rect::new(16, y + 46, ROOM_W - 32, 33);
                c.fill_round_rect(card.x0, card.y0, card.w, card.h, 6, pal.bg_alt, Some(pal.active_border));
                sprite::UI_PAW.draw(c, card.x0 + 6, card.y0 + 6, 1, |col, _, _| col);
                font::draw(c, card.x0 + 30, card.y0 + 6, vname, pal.text, Some(pal.shadow));
                let mode_s = if mp.via_relay { "RLY" } else { "LAN" };
                let ping_s = mp.rtt_ms.map(|ms| format!(" {ms}MS")).unwrap_or_default();
                let sub = format!("{} ^LV.{} {}{}", sp.name, mp.visitor_bond, mode_s, ping_s);
                font::draw(c, card.x0 + 30, card.y0 + 18, &sub[..sub.len().min(28)], pal.subtext, None);

                let [wave, jam, gift, bye] = friends_connected_buttons(vp);
                let btns = [
                    (wave, "WAVE^", Hit::FriendsWave, true),
                    (jam, "JAM*", Hit::FriendsJam, true),
                    (gift, "GIFT", Hit::FriendsTab(FriendsTab::Gift), true),
                    (bye, "BYE", Hit::FriendsLeave, false),
                ];
                for &(r, lbl, h, accent) in &btns {
                    draw_bevel_rect(
                        c,
                        r.x0,
                        r.y0,
                        r.w,
                        r.h,
                        6,
                        if accent { pal.active_bg } else { pal.bg_alt },
                        if accent { pal.active_border } else { pal.border },
                        pressed == Some(h),
                        pal,
                    );
                    font::draw_centered(c, r.x0 + r.w / 2, r.y0 + 8, lbl, pal.text, None);
                }
            } else if let Some(out) = mp.outgoing_name {
                font::draw_centered(c, ROOM_W / 2, y + 62, &format!("INVITING {out}..."), pal.text, Some(pal.shadow));
                font::draw_centered(c, ROOM_W / 2, y + 76, "WAITING FOR PAL TO JOIN", pal.subtext, None);
            } else if !mp.peers.is_empty() {
                for (idx, row, btn) in friends_peer_rects(vp, mp.peers.len(), page) {
                    let peer = &mp.peers[idx];
                    let sp = &SPECIES[peer.species as usize % SPECIES.len()];
                    let down = pressed == Some(Hit::FriendsInvitePeer(idx));
                    draw_bevel_rect(c, row.x0, row.y0, row.w, row.h, 6, pal.bg_alt, pal.border, down, pal);
                    sprite::UI_PAW.draw(c, row.x0 + 4, row.y0 + 4, 1, |col, _, _| col);
                    font::draw(c, row.x0 + 27, row.y0 + 5, &peer.name, pal.text, None);
                    let meta = format!("{} ^LV.{}", sp.name, peer.bond_level);
                    font::draw(c, row.x0 + 27, row.y0 + 16, &meta[..meta.len().min(20)], pal.subtext, None);
                    let (b_lbl, b_bg, b_bd) = if peer.busy {
                        ("BUSY", pal.bg, pal.border)
                    } else {
                        ("VISIT", pal.active_bg, pal.active_border)
                    };
                    c.fill_round_rect(btn.x0, btn.y0, btn.w, btn.h, 5, b_bg, Some(b_bd));
                    font::draw_centered(c, btn.x0 + btn.w / 2, btn.y0 + 6, b_lbl, pal.text, None);
                }
            } else if let Some(err) = mp.error {
                font::draw_centered(c, ROOM_W / 2, y + 62, &err[..err.len().min(30)], rgb(240, 128, 128), None);
                font::draw_centered(c, ROOM_W / 2, y + 76, "CHECK WI-FI OR RELAY", pal.subtext, None);
            } else if mp.via_relay {
                font::draw_centered(c, ROOM_W / 2, y + 58, "RELAY ROOM READY!", pal.text, Some(pal.shadow));
                font::draw_centered(c, ROOM_W / 2, y + 72, &format!("SHARE CODE: {}", mp.room_code), rgb(246, 178, 42), None);
                font::draw_centered(c, ROOM_W / 2, y + 85, "OR TAP JOIN TO VISIT A PAL", pal.subtext, None);
            } else if mp.active {
                font::draw_centered(c, ROOM_W / 2, y + 58, "NO NEARBY PALS YET!", pal.text, None);
                font::draw_centered(c, ROOM_W / 2, y + 72, "OPEN VISIT ON ANOTHER PHONE", pal.subtext, None);
                font::draw_centered(c, ROOM_W / 2, y + 85, "OR TAP RELAY FOR ONLINE!", pal.subtext, None);
            } else {
                font::draw_centered(c, ROOM_W / 2, y + 60, "LAN FOR WI-FI / RELAY ONLINE", pal.text, None);
                font::draw_centered(c, ROOM_W / 2, y + 74, "ZERO BATTERY WHEN CLOSED!", pal.subtext, None);
                font::draw_centered(c, ROOM_W / 2, y + 87, "TOSS BALL OR JAM TOGETHER!", pal.subtext, None);
            }

            if mp.visitor_name.is_none() {
                let code_line = format!("CODE: {}", mp.room_code);
                font::draw(c, 16, y + 116, &code_line, pal.subtext, None);
                let join_r = friends_join_code_rect(vp);
                draw_bevel_rect(
                    c,
                    join_r.x0,
                    join_r.y0,
                    join_r.w,
                    join_r.h,
                    5,
                    pal.active_bg,
                    pal.active_border,
                    pressed == Some(Hit::FriendsJoinRelay),
                    pal,
                );
                font::draw_centered(c, join_r.x0 + join_r.w / 2, join_r.y0 + 5, "JOIN CODE", pal.text, None);
            } else {
                font::draw_centered(c, ROOM_W / 2, y + 116, "TIP: TOSS BALL FOR CO-OP RALLY!", pal.subtext, None);
            }
        }
        FriendsTab::Gift => {
            let hdr = if let Some(vname) = mp.visitor_name {
                format!("SEND A TREAT TO {}!", &vname[..vname.len().min(11)])
            } else {
                "JOIN A PLAYDATE TO GIFT!".to_owned()
            };
            font::draw_centered(c, ROOM_W / 2, y + 30, &hdr, pal.text, None);
            let connected = mp.visitor_name.is_some();
            for (idx, r) in friends_gift_rects(vp, page) {
                let treat = &TREATS[idx];
                let stock = state.pantry[idx];
                let down = pressed == Some(Hit::FriendsGiftTreat(idx));
                let bg = if down && connected { pal.active_bg } else { pal.bg_alt };
                let bd = if down && connected { pal.active_border } else { pal.border };
                draw_bevel_rect(c, r.x0, r.y0, r.w, r.h, 6, bg, bd, down, pal);
                let iw = treat.icon.w * treat.scale;
                let ih = treat.icon.h * treat.scale;
                let icon_y = r.y0 + (32 - ih) / 2 + 2;
                treat.icon.draw(c, r.x0 + (r.w - iw) / 2, icon_y, treat.scale, |col, _, _| {
                    if connected { col } else { shade(col, 110) }
                });
                let (tag, tcol) = if treat.cost == 0 {
                    ("FREE".to_owned(), rgb(96, 184, 118))
                } else if stock > 0 {
                    (format!("X{stock}"), pal.text)
                } else if state.coins >= treat.cost {
                    (format!("*{}", treat.cost), rgb(244, 174, 44))
                } else {
                    (format!("*{}", treat.cost), rgb(188, 128, 122))
                };
                font::draw_centered(c, r.x0 + r.w / 2, r.y0 + 38, &tag, tcol, None);
            }
            draw_pager(c, vp, page, 2, pal);
        }
        FriendsTab::Card => {
            let connected = mp.visitor_name.is_some();
            for (i, (r, card)) in friends_card_rects(vp).iter().zip(POSTCARDS.iter()).enumerate() {
                let down = pressed == Some(Hit::FriendsSendCard(i));
                let bg = if down && connected { pal.active_bg } else { pal.bg_alt };
                let bd = if down && connected { pal.active_border } else { pal.border };
                draw_bevel_rect(c, r.x0, r.y0, r.w, r.h, 6, bg, bd, down, pal);
                let col = if connected { pal.text } else { pal.subtext };
                font::draw_centered(c, r.x0 + r.w / 2, r.y0 + 12, card.short, col, None);
            }
            let wbar = friends_wave_bar_rect(vp);
            let wdown = pressed == Some(Hit::FriendsWave);
            draw_bevel_rect(
                c,
                wbar.x0,
                wbar.y0,
                wbar.w,
                wbar.h,
                6,
                if connected { pal.active_bg } else { pal.bg_alt },
                if connected { pal.active_border } else { pal.border },
                wdown,
                pal,
            );
            let wlbl = if connected { "SEND HEART WAVE ^" } else { "JOIN A PLAYDATE FIRST" };
            font::draw_centered(c, wbar.x0 + wbar.w / 2, wbar.y0 + 6, wlbl, pal.text, None);
        }
    }
}

fn draw_care_tray(c: &mut Canvas, vp: Viewport, state: &State, brush_mode: bool, pressed: Option<Hit>, pal: &Palette) {
    let rects = care_rects(vp);
    let ty = rects[0].y0 - 4;
    c.fill_round_rect(6, ty, ROOM_W - 12, 46, 9, pal.bg, Some(pal.border));
    let labels = ["BRUSH", "TEA", "LAMP", if state.asleep { "WAKE" } else { "SLEEP" }];
    for (i, r) in rects.iter().enumerate() {
        let active = (i == 0 && brush_mode) || (i == 3 && state.asleep);
        let down = pressed == Some(Hit::CareChoice(i));
        let y_off = if down { 1 } else { 0 };
        let bg = if active || down { pal.active_bg } else { pal.bg_alt };
        let bd = if active || down { pal.active_border } else { pal.border };
        c.fill_round_rect(r.x0, r.y0 + y_off, r.w, r.h, 7, bg, Some(bd));
        let cx = r.x0 + r.w / 2;
        match i {
            0 => sprite::UI_BRUSH.draw(c, cx - 10, r.y0 + y_off + 4, 1, |col, _, _| col),
            1 => sprite::UI_TEA.draw(c, cx - 10, r.y0 + y_off + 4, 1, |col, _, _| col),
            2 => sprite::UI_LAMP.draw(c, cx - 10, r.y0 + y_off + 4, 1, |col, _, _| col),
            _ => sprite::ICON_SLEEP.draw(c, cx - 12, r.y0 + y_off + 2, 2, |col, _, _| col),
        }
        font::draw_centered(c, cx, r.y0 + y_off + 28, labels[i], pal.text, None);
    }
}

fn draw_toast(c: &mut Canvas, vp: Viewport, msg: &str, pal: &Palette, y: i32) {
    let _ = vp;
    let w = (font::width(msg) + 16).min(ROOM_W - 16);
    let x = (ROOM_W - w) / 2;
    c.fill_round_rect(x, y, w, 16, 6, pal.bg, Some(pal.active_border));
    font::draw_centered(c, ROOM_W / 2, y + 5, msg, pal.text, Some(pal.shadow));
}

fn draw_pager(c: &mut Canvas, vp: Viewport, page: u8, total: u8, pal: &Palette) {
    let (prev, next) = wardrobe_pager(vp);
    c.fill_round_rect(prev.x0, prev.y0, prev.w, prev.h, 5, pal.bg_alt, Some(pal.border));
    font::draw_centered(c, prev.x0 + prev.w / 2, prev.y0 + 4, "< PREV", pal.text, None);
    c.fill_round_rect(next.x0, next.y0, next.w, next.h, 5, pal.bg_alt, Some(pal.border));
    font::draw_centered(c, next.x0 + next.w / 2, next.y0 + 4, "NEXT >", pal.text, None);
    font::draw_centered(c, ROOM_W / 2, prev.y0 + 4, &format!("PAGE {}/{total}", page + 1), pal.subtext, None);
}

fn draw_wardrobe(c: &mut Canvas, vp: Viewport, state: &State, tab: WardrobeTab, page: u8, pal: &Palette) {
    let y = drawer_y(vp);
    c.fill_round_rect(10, y, ROOM_W - 20, DRAWER_H, 9, pal.bg, Some(pal.border));

    let (tabs, close) = wardrobe_tabs(vp);
    let names = [
        ("HATS", WardrobeTab::Hats),
        ("ROOMS", WardrobeTab::Rooms),
        ("DECOR", WardrobeTab::Decor),
        ("SHELF", WardrobeTab::Shelf),
    ];
    for (r, &(lbl, t)) in tabs.iter().zip(names.iter()) {
        let on = t == tab;
        c.fill_round_rect(
            r.x0,
            r.y0,
            r.w,
            r.h,
            5,
            if on { pal.active_bg } else { pal.bg_alt },
            Some(if on { pal.active_border } else { pal.border }),
        );
        font::draw_centered(c, r.x0 + r.w / 2, r.y0 + 6, lbl, pal.text, None);
    }
    c.fill_round_rect(close.x0, close.y0, close.w, close.h, 5, pal.bg_alt, Some(pal.border));
    font::draw_centered(c, close.x0 + close.w / 2, close.y0 + 6, "X", pal.text, None);

    match tab {
        WardrobeTab::Hats => {
            for (idx, r) in hat_rects(vp, page) {
                let hat = &HATS[idx];
                let unlocked = (state.unlocked_hats & (1 << idx)) != 0;
                let equipped = state.hat as usize == idx;
                let bg = if equipped { pal.active_bg } else { pal.bg_alt };
                let bd = if equipped { pal.active_border } else { pal.border };
                draw_bevel_rect(c, r.x0, r.y0, r.w, r.h, 6, bg, bd, equipped, pal);
                let cx = r.x0 + r.w / 2;
                if let Some(icon) = hat.icon {
                    icon.draw(c, cx - icon.w / 2, r.y0 + 4, 1, |col, _, _| if unlocked { col } else { shade(col, 110) });
                } else {
                    font::draw_centered(c, cx, r.y0 + 11, "---", pal.subtext, None);
                }
                let tag = if equipped {
                    "ON".to_owned()
                } else if unlocked {
                    hat.short.to_owned()
                } else {
                    format!("*{}", hat.cost)
                };
                let tcol = if !unlocked {
                    if state.coins >= hat.cost { rgb(244, 174, 44) } else { rgb(188, 128, 122) }
                } else {
                    pal.text
                };
                font::draw_centered(c, cx, r.y0 + 27, &tag, tcol, None);
            }
            draw_pager(c, vp, page, 2, pal);
        }
        WardrobeTab::Rooms => {
            for (idx, r) in theme_rects(vp, page) {
                let th = &ROOM_THEMES[idx];
                let unlocked = (state.unlocked_themes & (1 << idx)) != 0;
                let active = state.theme as usize == idx;
                let bg = if active { pal.active_bg } else { pal.bg_alt };
                let bd = if active { pal.active_border } else { pal.border };
                draw_bevel_rect(c, r.x0, r.y0, r.w, r.h, 6, bg, bd, active, pal);
                sprite::UI_HOUSE.draw(c, r.x0 + 4, r.y0 + 2, 1, |col, _, _| if unlocked { col } else { shade(col, 120) });
                font::draw(c, r.x0 + 28, r.y0 + 4, th.name, pal.text, None);
                font::draw(c, r.x0 + 28, r.y0 + 14, &th.desc[..th.desc.len().min(22)], pal.subtext, None);
                let right = if active {
                    "ACTIVE".to_owned()
                } else if unlocked {
                    "USE".to_owned()
                } else {
                    format!("*{}", th.cost)
                };
                let rcol = if !unlocked {
                    if state.coins >= th.cost { rgb(244, 174, 44) } else { rgb(188, 128, 122) }
                } else {
                    pal.text
                };
                font::draw(c, r.x0 + r.w - 6 - font::width(&right), r.y0 + 9, &right, rcol, None);
            }
            draw_pager(c, vp, page, 2, pal);
        }
        WardrobeTab::Decor => {
            let slot_labels = ["LEFT SPOT", "RIGHT SPOT", "WALL ART"];
            for (slot, sr) in decor_slot_rects(vp).iter().enumerate() {
                let on = page as usize == slot;
                c.fill_round_rect(
                    sr.x0,
                    sr.y0,
                    sr.w,
                    sr.h,
                    4,
                    if on { pal.active_bg } else { pal.bg_alt },
                    Some(if on { pal.active_border } else { pal.border }),
                );
                font::draw_centered(c, sr.x0 + sr.w / 2, sr.y0 + 4, slot_labels[slot], pal.text, None);
            }
            if page == 2 {
                for (i, (r, wd)) in prop_rects(vp).iter().zip(WALL_DECORS.iter()).enumerate() {
                    let unlocked = (state.unlocked_wall_decors & (1 << i)) != 0;
                    let equipped = state.wall_decor as usize == i;
                    let bg = if equipped { pal.active_bg } else { pal.bg_alt };
                    let bd = if equipped { pal.active_border } else { pal.border };
                    draw_bevel_rect(c, r.x0, r.y0, r.w, r.h, 6, bg, bd, equipped, pal);
                    let cx = r.x0 + r.w / 2;
                    font::draw_centered(c, cx, r.y0 + 9, wd.name, pal.text, None);
                    let tag = if equipped {
                        "ON WALL".to_owned()
                    } else if unlocked {
                        "HANG".to_owned()
                    } else {
                        format!("*{}", wd.cost)
                    };
                    let tcol = if !unlocked {
                        if state.coins >= wd.cost { rgb(244, 174, 44) } else { rgb(188, 128, 122) }
                    } else {
                        pal.subtext
                    };
                    font::draw_centered(c, cx, r.y0 + 23, &tag, tcol, None);
                }
            } else {
                let active_prop = if page == 1 { state.prop_right } else { state.prop };
                for (i, (r, prop)) in prop_rects(vp).iter().zip(PROPS.iter()).enumerate() {
                    let unlocked = (state.unlocked_props & (1 << i)) != 0;
                    let equipped = active_prop as usize == i;
                    let bg = if equipped { pal.active_bg } else { pal.bg_alt };
                    let bd = if equipped { pal.active_border } else { pal.border };
                    draw_bevel_rect(c, r.x0, r.y0, r.w, r.h, 6, bg, bd, equipped, pal);
                    let cx = r.x0 + r.w / 2;
                    if let Some(icon) = prop.icon {
                        let iy = r.y0 + (26 - icon.h).max(2) / 2;
                        icon.draw(c, cx - icon.w / 2, iy, 1, |col, _, _| if unlocked { col } else { shade(col, 105) });
                    } else {
                        font::draw_centered(c, cx, r.y0 + 10, "CLEAR", pal.subtext, None);
                    }
                    let tag = if equipped {
                        "PLACED".to_owned()
                    } else if unlocked {
                        prop.name.to_owned()
                    } else {
                        format!("*{}", prop.cost)
                    };
                    let tcol = if !unlocked {
                        if state.coins >= prop.cost { rgb(244, 174, 44) } else { rgb(188, 128, 122) }
                    } else {
                        pal.text
                    };
                    font::draw_centered(c, cx, r.y0 + 28, &tag, tcol, None);
                }
            }
        }
        WardrobeTab::Shelf => {
            for (i, (r, tr)) in shelf_card_rects(vp).iter().zip(TRINKETS.iter()).enumerate() {
                let unlocked = (state.trinkets & (1 << i)) != 0;
                draw_bevel_rect(
                    c,
                    r.x0,
                    r.y0,
                    r.w,
                    r.h,
                    6,
                    if unlocked { pal.active_bg } else { pal.bg_alt },
                    if unlocked { pal.active_border } else { pal.border },
                    false,
                    pal,
                );
                let cx = r.x0 + r.w / 2;
                tr.icon.draw(c, cx - tr.icon.w / 2, r.y0 + 8, 1, |col, _, _| if unlocked { col } else { shade(col, 65) });
                let lbl = if unlocked { tr.short } else { "LOCKED" };
                font::draw_centered(c, cx, r.y0 + 31, lbl, if unlocked { pal.text } else { pal.subtext }, None);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pets_drawer(
    c: &mut Canvas,
    vp: Viewport,
    state: &State,
    browsing: usize,
    first_time: bool,
    tab: PetsTab,
    diary_page: u8,
    pal: &Palette,
) {
    let sp = &SPECIES[browsing % SPECIES.len()];
    let (prev, next, confirm, close, lamp, weather, tabs) = adopt_rects(vp);
    let card_y = drawer_y(vp);

    // Top banner
    let ty = vp.top_hud_y();
    c.fill_round_rect(14, ty, ROOM_W - 28, 24, 7, pal.bg, Some(pal.border));
    let header = if first_time {
        "CHOOSE YOUR FRIEND"
    } else {
        match tab {
            PetsTab::Pets => "PET ROOM & COMPANIONS",
            PetsTab::Diary => "PET JOURNAL & MEMORIES",
            PetsTab::Quests => "DAILY COZY QUESTS",
            PetsTab::Vote => "SUPPORT & VOTE NEXT PET",
        }
    };
    font::draw_centered(c, ROOM_W / 2, ty + 8, header, pal.text, Some(pal.shadow));

    if tab == PetsTab::Pets {
        c.fill_round_rect(prev.x0, prev.y0, prev.w, prev.h, 8, pal.bg, Some(pal.border));
        font::draw_centered(c, prev.x0 + prev.w / 2, prev.y0 + 12, "<", pal.text, None);
        c.fill_round_rect(next.x0, next.y0, next.w, next.h, 8, pal.bg, Some(pal.border));
        font::draw_centered(c, next.x0 + next.w / 2, next.y0 + 12, ">", pal.text, None);

        let dot_y = CORE_Y + 220;
        let n = CREATURES.len();
        let gap = if n > 26 { 6 } else if n > 16 { 7 } else if n > 10 { 10 } else { 12 };
        let r_on = if n > 16 { 3 } else { 4 };
        let r_off = if n > 16 { 1 } else { 2 };
        let dx0 = ROOM_W / 2 - (n as i32 - 1) * gap / 2;
        for i in 0..n {
            let col = if i == browsing { pal.active_border } else { pal.border };
            c.fill_circle(dx0 + i as i32 * gap, dot_y, if i == browsing { r_on } else { r_off }, col);
        }
    }

    c.fill_round_rect(10, card_y, ROOM_W - 20, DRAWER_H, 9, pal.bg, Some(pal.border));

    if !first_time {
        let tab_specs = [
            ("PETS", PetsTab::Pets),
            ("DIARY", PetsTab::Diary),
            ("QUESTS", PetsTab::Quests),
            ("VOTE^", PetsTab::Vote),
        ];
        for (r, &(lbl, t)) in tabs.iter().zip(tab_specs.iter()) {
            let on = t == tab;
            c.fill_round_rect(
                r.x0,
                r.y0,
                r.w,
                r.h,
                5,
                if on { pal.active_bg } else { pal.bg_alt },
                Some(if on { pal.active_border } else { pal.border }),
            );
            font::draw_centered(c, r.x0 + r.w / 2, r.y0 + 6, lbl, pal.text, None);
        }
        c.fill_round_rect(close.x0, close.y0, close.w, close.h, 5, pal.bg_alt, Some(pal.border));
        font::draw_centered(c, close.x0 + close.w / 2, close.y0 + 6, "X", pal.text, None);
    }

    match tab {
        PetsTab::Diary => {
            sprite::UI_DIARY.draw(c, 18, card_y + 27, 1, |col, _, _| col);
            font::draw(
                c,
                42,
                card_y + 28,
                &format!(
                    "{} - {} ({}D)",
                    state.display_name(),
                    state.bond_title(),
                    state.age_days()
                ),
                pal.text,
                None,
            );
            font::draw(
                c,
                42,
                card_y + 38,
                &format!("RALLY:{} CATCH:{} ORBS:{}", state.best_rally, state.best_catch, state.best_melody),
                pal.subtext,
                None,
            );
            if state.diary.is_empty() {
                font::draw_centered(c, ROOM_W / 2, card_y + 72, "NO MEMORIES YET!", pal.subtext, None);
                font::draw_centered(c, ROOM_W / 2, card_y + 86, "PLAY OR LEAVE ON AOD!", pal.subtext, None);
            } else {
                const PER_PAGE: usize = 5;
                let total_pages = state.diary.len().div_ceil(PER_PAGE).max(1) as u8;
                let p = diary_page.min(total_pages - 1);
                let rev_entries: Vec<_> = state.diary.iter().rev().collect();
                let start = p as usize * PER_PAGE;
                let end = (start + PER_PAGE).min(rev_entries.len());
                for (row, entry) in rev_entries[start..end].iter().enumerate() {
                    let y = card_y + 52 + row as i32 * 11;
                    font::draw(c, 18, y, &entry.time, pal.subtext, None);
                    let max_ch = 25;
                    let msg = if entry.text.len() > max_ch { &entry.text[..max_ch] } else { &entry.text };
                    font::draw(c, 54, y, msg, pal.text, None);
                }
                if total_pages > 1 {
                    draw_pager(c, vp, p, total_pages, pal);
                }
            }
        }
        PetsTab::Quests => {
            let streak = format!("STREAK: {} DAY{}", state.streak_days, if state.streak_days == 1 { "" } else { "S" });
            font::draw(c, 18, card_y + 30, &streak, rgb(246, 178, 42), None);
            let sweep = if state.quest_done == 0b111 { "ALL DONE!" } else { "SWEEP +25*" };
            font::draw(c, ROOM_W - 18 - font::width(sweep), card_y + 30, sweep, pal.subtext, None);

            for i in 0..3 {
                let qid = state.quest_ids[i] as usize % QUESTS.len();
                let spec = &QUESTS[qid];
                let done = (state.quest_done & (1 << i)) != 0;
                let prog = state.quest_prog[i].min(spec.target);
                let ry = card_y + 42 + i as i32 * 28;
                let rx = 16;
                let rw = ROOM_W - 32;
                let rh = 25;
                c.fill_round_rect(
                    rx,
                    ry,
                    rw,
                    rh,
                    6,
                    if done { pal.active_bg } else { pal.bg_alt },
                    Some(if done { pal.active_border } else { pal.border }),
                );
                font::draw(c, rx + 6, ry + 4, spec.title, pal.text, None);
                let right = if done { "DONE!".to_owned() } else { format!("+{}*", spec.coins) };
                let rcol = if done { rgb(98, 206, 128) } else { rgb(244, 174, 44) };
                font::draw(c, rx + rw - 6 - font::width(&right), ry + 4, &right, rcol, None);

                let gx = rx + 6;
                let gy = ry + 15;
                let gw = 148;
                let gh = 6;
                c.fill_round_rect(gx, gy, gw, gh, 3, pal.track, None);
                let fill_w = if done {
                    gw - 2
                } else if prog > 0 {
                    ((gw - 2) * prog as i32 / spec.target.max(1) as i32).max(3)
                } else {
                    0
                };
                if fill_w > 0 {
                    let fcol = if done { rgb(104, 214, 134) } else { rgb(246, 178, 56) };
                    draw_gloss_bar(c, gx + 1, gy + 1, fill_w, gh - 2, fcol);
                }
                let ptxt = format!("{prog}/{}", spec.target);
                font::draw(c, rx + rw - 6 - font::width(&ptxt), ry + 14, &ptxt, pal.subtext, None);
            }
        }
        PetsTab::Pets => {
            let top = if first_time { card_y + 12 } else { card_y + 31 };
            let title_name = if !first_time && browsing as u32 == state.pet && !state.nickname.is_empty() {
                state.nickname.as_str()
            } else {
                sp.name
            };
            font::draw(c, 18, top, title_name, pal.text, Some(pal.shadow));
            if species_kind(browsing) == SpeciesKind::Umbi {
                let bx = 18 + font::width(title_name) + 6;
                if first_time || bx + 32 < rename_button_rect(vp).x0 {
                    c.fill_round_rect(bx, top - 1, 28, 10, 3, pal.active_bg, Some(pal.active_border));
                    font::draw_centered(c, bx + 14, top + 1, "UMBI", pal.text, None);
                }
            }
            if !first_time {
                let rbtn = rename_button_rect(vp);
                c.fill_round_rect(rbtn.x0, rbtn.y0, rbtn.w, rbtn.h, 4, pal.bg_alt, Some(pal.border));
                font::draw_centered(c, rbtn.x0 + rbtn.w / 2, rbtn.y0 + 4, "NAME", pal.text, None);
            } else if species_kind(browsing) != SpeciesKind::Umbi {
                font::draw(c, 18 + font::width(title_name) + 8, top, sp.title, pal.subtext, None);
            }

            let bio = sp.bio;
            if font::width(bio) <= ROOM_W - 40 {
                font::draw(c, 18, top + 14, bio, pal.text, None);
            } else if let Some(split) = bio[..bio.len().min(30)].rfind(' ') {
                font::draw(c, 18, top + 13, &bio[..split], pal.text, None);
                font::draw(c, 18, top + 24, &bio[split + 1..], pal.text, None);
            }

            let fav = &TREATS[sp.favorite_treat];
            let quirk_lbl = match species_quirk(browsing) {
                Quirk::Sunbather => "SUNNY",
                Quirk::Nocturnal => "NIGHT",
                Quirk::Lounger => "COZY",
                Quirk::Acrobat => "ZIPPY",
                Quirk::Melodic => "MUSIC",
            };
            font::draw(c, 18, top + 40, &format!("LOVES: {} [{quirk_lbl}]", fav.short), pal.text, None);
            let idx_lbl = format!("{}/{}", browsing + 1, CREATURES.len());
            font::draw(c, ROOM_W - 18 - font::width(&idx_lbl), top + 40, &idx_lbl, pal.subtext, None);
            font::draw(
                c,
                18,
                top + 52,
                &format!("LV.{} {}  STREAK:{}D", state.bond_level(), state.bond_title(), state.streak_days),
                pal.subtext,
                None,
            );

            c.fill_round_rect(confirm.x0, confirm.y0, confirm.w, confirm.h, 7, pal.active_bg, Some(pal.active_border));
            let btn_label = if first_time {
                "ADOPT ME!"
            } else if browsing as u32 == state.pet {
                "KEEP PLAYING"
            } else {
                "SWITCH PET"
            };
            font::draw_centered(c, confirm.x0 + confirm.w / 2, confirm.y0 + 8, btn_label, pal.text, Some(pal.shadow));

            if !first_time {
                c.fill_round_rect(lamp.x0, lamp.y0, lamp.w, lamp.h, 7, pal.bg_alt, Some(pal.border));
                sprite::UI_LAMP.draw(c, lamp.x0 + (lamp.w - 20) / 2, lamp.y0 + 1, 1, |col, _, _| col);
                c.fill_round_rect(
                    weather.x0,
                    weather.y0,
                    weather.w,
                    weather.h,
                    7,
                    if state.auto_weather { pal.active_bg } else { pal.bg_alt },
                    Some(if state.auto_weather { pal.active_border } else { pal.border }),
                );
                sprite::UI_WEATHER.draw(c, weather.x0 + (weather.w - 20) / 2, weather.y0 + 1, 1, |col, _, _| col);
            }
        }
        PetsTab::Vote => {
            sprite::UI_GIFT.draw(c, 18, card_y + 32, 1, |col, _, _| col);
            font::draw(c, 42, card_y + 33, "PICK THE NEXT PET OR ROOM!", pal.text, None);
            font::draw(c, 42, card_y + 45, "SUPPORTERS VOTE ON NEW", pal.subtext, None);
            font::draw(c, 42, card_y + 56, "CREATURES & COZY ROOMS.", pal.subtext, None);
            font::draw_centered(c, ROOM_W / 2, card_y + 76, "KO-FI.COM/DOCTORLOGIX", rgb(246, 178, 42), None);

            let btn = vote_button_rect(vp);
            draw_bevel_rect(c, btn.x0, btn.y0, btn.w, btn.h, 7, pal.active_bg, pal.active_border, false, pal);
            font::draw_centered(c, btn.x0 + btn.w / 2, btn.y0 + 10, "VOTE ON KO-FI ^", pal.text, Some(pal.shadow));
        }
    }
}

fn draw_text_input(
    c: &mut Canvas,
    vp: Viewport,
    kind: TextInputKind,
    buf: &str,
    clock: u32,
    pressed: Option<Hit>,
    pal: &Palette,
) {
    let y = drawer_y(vp) - 24;
    let h = DRAWER_H + 20;
    c.fill_round_rect(8, y, ROOM_W - 16, h, 9, pal.bg, Some(pal.active_border));
    let title = match kind {
        TextInputKind::RenamePet => "NAME YOUR PET (MAX 10)",
        TextInputKind::JoinRoomCode => "ENTER 6-CHAR ROOM CODE",
    };
    font::draw_centered(c, ROOM_W / 2, y + 4, title, pal.text, Some(pal.shadow));

    let (keys, clr, del, ok, cancel, box_r) = text_input_rects(vp);
    c.fill_round_rect(box_r.x0, box_r.y0, box_r.w, box_r.h, 5, pal.bg_alt, Some(pal.active_border));
    let caret = if (clock / 20).is_multiple_of(2) { "_" } else { "" };
    let shown = format!("{buf}{caret}");
    font::draw_centered(c, box_r.x0 + box_r.w / 2, box_r.y0 + 6, &shown, pal.text, Some(pal.shadow));

    for (ch, r) in keys {
        let down = pressed == Some(Hit::TextKey(ch));
        draw_bevel_rect(
            c,
            r.x0,
            r.y0,
            r.w,
            r.h,
            4,
            if down { pal.active_bg } else { pal.bg_alt },
            if down { pal.active_border } else { pal.border },
            down,
            pal,
        );
        let s = ch.to_string();
        font::draw_centered(c, r.x0 + r.w / 2, r.y0 + 6, &s, pal.text, None);
    }

    let ok_lbl = match kind {
        TextInputKind::RenamePet => "SAVE ^",
        TextInputKind::JoinRoomCode => "JOIN *",
    };
    for &(r, lbl, h, accent) in &[
        (clr, "CLR", Hit::TextClear, false),
        (del, "DEL", Hit::TextBackspace, false),
        (ok, ok_lbl, Hit::TextConfirm, true),
        (cancel, "X", Hit::TextCancel, false),
    ] {
        let down = pressed == Some(h);
        draw_bevel_rect(
            c,
            r.x0,
            r.y0,
            r.w,
            r.h,
            5,
            if accent || down { pal.active_bg } else { pal.bg_alt },
            if accent || down { pal.active_border } else { pal.border },
            down,
            pal,
        );
        font::draw_centered(c, r.x0 + r.w / 2, r.y0 + 6, lbl, pal.text, None);
    }
}

/// Crisp procedural mini emblem for upper-wall decor styles inside the confirm dialog well.
fn draw_wall_decor_mini_icon(c: &mut Canvas, style: usize, cx: i32, cy: i32, night: bool) {
    match style {
        // 1: Ivy Vines
        1 => {
            let stem = rgb(72, 126, 68);
            let leaf_hi = rgb(120, 190, 98);
            let leaf_dk = rgb(62, 118, 60);
            let bud = rgb(252, 174, 202);
            for dx in -11..=11 {
                let sag = (121 - dx * dx) / 28;
                c.put_opaque(cx + dx, cy - 4 + sag, stem);
                if dx % 5 == 0 {
                    let side = if dx % 10 == 0 { 1 } else { -1 };
                    c.put_opaque(cx + dx, cy - 4 + sag + side, leaf_hi);
                    c.put_opaque(cx + dx + 1, cy - 4 + sag + side, leaf_dk);
                    c.put_opaque(cx + dx, cy - 4 + sag + side * 2, leaf_dk);
                }
            }
            for &(ox, oy) in &[(-9, 1), (-9, 5), (9, 1), (9, 5)] {
                c.put_opaque(cx + ox, cy + oy, stem);
                c.put_opaque(cx + ox - ox.signum(), cy + oy + 1, leaf_hi);
                c.put_opaque(cx + ox, cy + oy + 2, stem);
            }
            c.put_opaque(cx - 5, cy - 2, bud);
            c.put_opaque(cx + 5, cy - 2, bud);
        }
        // 2: Starlight Pennant Bunting
        2 => {
            let string = rgb(142, 104, 86);
            let cols = [rgb(248, 148, 168), rgb(252, 210, 114), rgb(138, 202, 240), rgb(152, 218, 162)];
            for dx in -11..=11 {
                let sag = (121 - dx * dx) / 30;
                c.put_opaque(cx + dx, cy - 5 + sag, string);
            }
            for (i, &col) in cols.iter().enumerate() {
                let fx = cx - 9 + i as i32 * 6;
                let fy = cy - 4 + (121 - (fx - cx) * (fx - cx)) / 30;
                for row in 0..6 {
                    let hw = (5 - row) / 2;
                    for px in -hw..=hw {
                        c.put_opaque(fx + px, fy + row, col);
                    }
                }
                if i % 2 == 1 {
                    c.put_opaque(fx, fy + 7, rgb(252, 214, 92));
                }
            }
        }
        // 3: Friend Polaroid Memory String
        3 => {
            let string = rgb(146, 112, 94);
            let paper = rgb(252, 247, 238);
            let border = rgb(166, 144, 130);
            let pics = [rgb(246, 184, 198), rgb(172, 214, 244), rgb(192, 224, 178)];
            for dx in -12..=12 {
                c.put_opaque(cx + dx, cy - 6 + (144 - dx * dx) / 48, string);
            }
            for (i, &pic) in pics.iter().enumerate() {
                let px = cx - 10 + i as i32 * 8;
                let py = cy - 4 + if i == 1 { 2 } else { 0 };
                c.fill_rect(px, py, 7, 9, paper);
                c.fill_rect(px + 1, py + 1, 5, 5, pic);
                c.put_opaque(px, py, border);
                c.put_opaque(px + 6, py, border);
                c.put_opaque(px, py + 8, border);
                c.put_opaque(px + 6, py + 8, border);
            }
        }
        // 4: Moon Dreamcatcher
        _ => {
            let hoop = rgb(212, 166, 98);
            let web = if night { rgb(206, 198, 232) } else { rgb(178, 152, 138) };
            let moon = rgb(252, 226, 128);
            let feathers = [rgb(244, 168, 194), rgb(158, 214, 242), rgb(248, 210, 126)];
            let r = 6;
            let hcy = cy - 3;
            for dy in -r..=r {
                for dx in -r..=r {
                    let d2 = dx * dx + dy * dy;
                    if (26..=40).contains(&d2) {
                        c.put_opaque(cx + dx, hcy + dy, hoop);
                    } else if d2 < 26 && (dx == 0 || dy == 0) {
                        c.put_opaque(cx + dx, hcy + dy, web);
                    }
                }
            }
            c.put_opaque(cx - 1, hcy - 2, moon);
            c.put_opaque(cx - 2, hcy - 1, moon);
            c.put_opaque(cx - 2, hcy, moon);
            c.put_opaque(cx - 2, hcy + 1, moon);
            c.put_opaque(cx - 1, hcy + 2, moon);
            c.put_opaque(cx, hcy + 2, moon);
            for (i, &col) in feathers.iter().enumerate() {
                let fx = cx - 4 + i as i32 * 4;
                let fy0 = hcy + r + 1;
                let len = if i == 1 { 6 } else { 4 };
                for dy in 0..len {
                    c.put_opaque(fx, fy0 + dy, col);
                    if dy > 0 && dy < len - 1 {
                        c.put_opaque(fx + 1, fy0 + dy, col);
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_purchase_confirm(
    c: &mut Canvas,
    vp: Viewport,
    state: &State,
    item: PurchaseItem,
    scene_room: scene::Room,
    preview_light: Option<scene::Room>,
    peek_orig: bool,
    pressed: Option<Hit>,
    pal: &Palette,
) {
    let night = scene_room.night();
    let y = confirm_dialog_y(vp);
    let (prev, next, cancel, buy, peek_pill, light_pill) = purchase_confirm_rects(vp);
    let unowned = unowned_items_for(state, item);
    let can_cycle = unowned.len() > 1;
    let cost = item.cost();
    let can_afford = state.coins >= cost;

    // Top floating Preview / Lighting toggle pills (positioned neatly left & right of the wall shelf).
    let peek_down = pressed == Some(Hit::PurchaseTogglePeek);
    let peek_active = !peek_orig;
    draw_bevel_rect(
        c,
        peek_pill.x0,
        peek_pill.y0,
        peek_pill.w,
        peek_pill.h,
        5,
        if peek_active || peek_down { pal.active_bg } else { pal.bg },
        if peek_active || peek_down { pal.active_border } else { pal.border },
        peek_down,
        pal,
    );
    let peek_lbl = if peek_orig { "CURRENT" } else { "PREVIEW" };
    font::draw_centered(c, peek_pill.x0 + peek_pill.w / 2, peek_pill.y0 + 5, peek_lbl, pal.text, None);

    let light_down = pressed == Some(Hit::PurchaseCycleLight);
    let light_on = preview_light.is_some();
    draw_bevel_rect(
        c,
        light_pill.x0,
        light_pill.y0,
        light_pill.w,
        light_pill.h,
        5,
        if light_on || light_down { pal.active_bg } else { pal.bg },
        if light_on || light_down { pal.active_border } else { pal.border },
        light_down,
        pal,
    );
    let light_lbl = match scene_room {
        scene::Room::Day => "* DAY",
        scene::Room::Evening => "* LAMP",
        scene::Room::Dark => "* DARK",
    };
    font::draw_centered(c, light_pill.x0 + light_pill.w / 2, light_pill.y0 + 5, light_lbl, pal.text, None);

    // Elevated modal confirm dialog anchored cleanly below the rug & floor props.
    c.fill_round_rect(10, y + 2, ROOM_W - 20, CONFIRM_H, 10, argb(76, 18, 12, 26), None);
    draw_bevel_rect(c, 10, y, ROOM_W - 20, CONFIRM_H, 10, pal.bg, pal.active_border, false, pal);

    // Header row with optional < / > preview cycling arrows.
    if can_cycle {
        let p_down = pressed == Some(Hit::PurchaseCycle(-1));
        let n_down = pressed == Some(Hit::PurchaseCycle(1));
        draw_bevel_rect(
            c,
            prev.x0,
            prev.y0,
            prev.w,
            prev.h,
            5,
            if p_down { pal.active_bg } else { pal.bg_alt },
            if p_down { pal.active_border } else { pal.border },
            p_down,
            pal,
        );
        font::draw_centered(c, prev.x0 + prev.w / 2, prev.y0 + 5, "<", pal.text, None);

        draw_bevel_rect(
            c,
            next.x0,
            next.y0,
            next.w,
            next.h,
            5,
            if n_down { pal.active_bg } else { pal.bg_alt },
            if n_down { pal.active_border } else { pal.border },
            n_down,
            pal,
        );
        font::draw_centered(c, next.x0 + next.w / 2, next.y0 + 5, ">", pal.text, None);
    }

    let header = if can_afford {
        match item {
            PurchaseItem::Hat(_) => "BUY THIS HAT?",
            PurchaseItem::Room(_) => "BUY THIS ROOM?",
            PurchaseItem::Prop { right: false, .. } => "BUY LEFT DECOR?",
            PurchaseItem::Prop { right: true, .. } => "BUY RIGHT DECOR?",
            PurchaseItem::WallDecor(_) => "BUY WALL ART?",
            PurchaseItem::Toy(_) => "BUY THIS TOY?",
        }
    } else {
        match item {
            PurchaseItem::Hat(_) => "PREVIEWING HAT",
            PurchaseItem::Room(_) => "PREVIEWING ROOM",
            PurchaseItem::Prop { right: false, .. } => "PREVIEW LEFT",
            PurchaseItem::Prop { right: true, .. } => "PREVIEW RIGHT",
            PurchaseItem::WallDecor(_) => "PREVIEW WALL ART",
            PurchaseItem::Toy(_) => "PREVIEWING TOY",
        }
    };
    font::draw_centered(c, ROOM_W / 2, y + 10, header, pal.text, Some(pal.shadow));

    // Item summary card with 36x36 icon well + name, description, price & remaining balance.
    c.fill_round_rect(16, y + 26, ROOM_W - 32, 46, 7, pal.bg_alt, Some(pal.border));
    let well = Rect::new(21, y + 31, 36, 36);
    c.fill_round_rect(well.x0, well.y0, well.w, well.h, 6, pal.bg, Some(pal.border));
    let wcx = well.x0 + well.w / 2;
    let wcy = well.y0 + well.h / 2;
    match item {
        PurchaseItem::Hat(idx) => {
            if let Some(icon) = HATS[idx % HATS.len()].icon {
                icon.draw(c, wcx - icon.w / 2, wcy - icon.h / 2, 1, |col, _, _| col);
            }
        }
        PurchaseItem::Room(_) => {
            sprite::UI_HOUSE.draw(c, wcx - sprite::UI_HOUSE.w / 2, wcy - sprite::UI_HOUSE.h / 2, 1, |col, _, _| col);
        }
        PurchaseItem::Prop { idx, .. } => {
            if let Some(icon) = PROPS[idx % PROPS.len()].icon {
                icon.draw(c, wcx - icon.w / 2, wcy - icon.h / 2, 1, |col, _, _| col);
            }
        }
        PurchaseItem::WallDecor(idx) => {
            draw_wall_decor_mini_icon(c, idx % WALL_DECORS.len(), wcx, wcy, night);
        }
        PurchaseItem::Toy(idx) => {
            scene::draw_toy_icon(c, idx % TOYS.len(), wcx - 12, wcy - 12, 2, |col, _, _| col);
        }
    }

    let tx = 63;
    let name = item.name();
    font::draw(c, tx, y + 32, name, pal.text, Some(pal.shadow));

    if let PurchaseItem::Toy(idx) = item
        && species_fav_toy(state.pet as usize) == idx % TOYS.len()
    {
        let fav_lbl = "*FAV";
        let fav_col = if night { rgb(252, 206, 78) } else { rgb(206, 134, 24) };
        font::draw(c, ROOM_W - 22 - font::width(fav_lbl), y + 32, fav_lbl, fav_col, None);
    }

    let desc = item.desc();
    let max_desc = 25;
    let desc_shown = if desc.len() > max_desc { &desc[..max_desc] } else { desc };
    font::draw(c, tx, y + 44, desc_shown, pal.subtext, None);

    let gold_col = if night { rgb(250, 196, 68) } else { rgb(196, 122, 24) };
    let ok_col = if night { rgb(124, 224, 152) } else { rgb(52, 138, 78) };
    let warn_col = if night { rgb(246, 138, 132) } else { rgb(186, 76, 72) };

    if can_afford {
        let after = state.coins - cost;
        let cost_txt = format!("COST:*{cost}");
        let left_txt = format!("LEFT:*{after}");
        font::draw(c, tx, y + 57, &cost_txt, gold_col, None);
        font::draw(c, ROOM_W - 22 - font::width(&left_txt), y + 57, &left_txt, ok_col, None);
    } else {
        let short = cost - state.coins;
        let need_txt = format!("NEED *{short} MORE");
        font::draw(c, tx, y + 57, &need_txt, warn_col, None);
    }

    // Bottom confirm / cancel action buttons.
    let c_down = pressed == Some(Hit::PurchaseCancel);
    let c_yoff = if c_down { 1 } else { 0 };
    draw_bevel_rect(
        c,
        cancel.x0,
        cancel.y0 + c_yoff,
        cancel.w,
        cancel.h,
        7,
        if c_down { pal.active_bg } else { pal.bg_alt },
        if c_down { pal.active_border } else { pal.border },
        c_down,
        pal,
    );
    let cancel_lbl = if can_afford { "CANCEL" } else { "BACK" };
    font::draw_centered(c, cancel.x0 + cancel.w / 2, cancel.y0 + c_yoff + 9, cancel_lbl, pal.text, None);

    let b_down = pressed == Some(Hit::PurchaseConfirm) && can_afford;
    let b_yoff = if b_down { 1 } else { 0 };
    if can_afford {
        let b_fill = match (night, b_down) {
            (false, false) => rgb(78, 172, 108),
            (false, true) => rgb(64, 150, 92),
            (true, false) => rgb(68, 158, 98),
            (true, true) => rgb(56, 136, 84),
        };
        let b_border = if night { rgb(146, 232, 172) } else { rgb(48, 120, 72) };
        draw_bevel_rect(c, buy.x0, buy.y0 + b_yoff, buy.w, buy.h, 7, b_fill, b_border, b_down, pal);
        let buy_lbl = format!("BUY *{cost}");
        font::draw_centered(
            c,
            buy.x0 + buy.w / 2,
            buy.y0 + b_yoff + 9,
            &buy_lbl,
            rgb(255, 255, 255),
            Some(rgb(36, 90, 54)),
        );
    } else {
        draw_bevel_rect(c, buy.x0, buy.y0, buy.w, buy.h, 7, pal.bg_alt, pal.border, false, pal);
        let need_lbl = format!("NEED *{cost}");
        font::draw_centered(c, buy.x0 + buy.w / 2, buy.y0 + 9, &need_lbl, warn_col, None);
    }
}
