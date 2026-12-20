//! Cozy Pokemon-style turn-based Pet Battle mode for UpaAOD!
//!
//! Features:
//! - Random rival encounters drawn from all 29 creatures (with occasional cute hats!)
//! - Persistent Battle Level & EXP progression + HP / ATK / DEF scaling
//! - 5 cozy elemental types mapped from species quirks (`SOLAR`, `LUNAR`, `COZY`,
//!   `ZIPPY`, `CHIME`) with a clean 5-way effectiveness cycle
//! - 4 tactical moves per pet with PP (reliable strike, signature elemental attack,
//!   cozy heal, and type-flavored buff/debuff/crit move)
//! - Smooth lunge, typed projectile VFX, hit-flash, shake, draining HP bars,
//!   floating damage popups, fainting slide, and Victory / Level-Up rewards!

use crate::assets::{CORE_Y, ROOM_W};
use crate::audio::{HapticCue, SoundCue};
use crate::color::{Canvas, Rect, argb, rgb};
use crate::font;
use crate::hud::{Palette, Viewport};
use crate::pet::{self, Rng};
use crate::scene::Scene;
use crate::sprite::{CREATURES, HAPPY, HATS, IDLE, Quirk, REACH, SAD, SPECIES, TIRED, WALK, species_quirk};

const PLAYER_POS: (i32, i32) = (64, CORE_Y + 200);
const ENEMY_POS: (i32, i32) = (176, CORE_Y + 102);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BattleType {
    Normal,
    Solar,
    Lunar,
    Cozy,
    Zippy,
    Chime,
}

impl BattleType {
    pub fn from_species(species: usize) -> Self {
        match species_quirk(species) {
            Quirk::Sunbather => BattleType::Solar,
            Quirk::Nocturnal => BattleType::Lunar,
            Quirk::Lounger => BattleType::Cozy,
            Quirk::Acrobat => BattleType::Zippy,
            Quirk::Melodic => BattleType::Chime,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BattleType::Normal => "NORMAL",
            BattleType::Solar => "SOLAR",
            BattleType::Lunar => "LUNAR",
            BattleType::Cozy => "COZY",
            BattleType::Zippy => "ZIPPY",
            BattleType::Chime => "CHIME",
        }
    }

    pub fn color(self) -> u32 {
        match self {
            BattleType::Normal => rgb(188, 178, 168),
            BattleType::Solar => rgb(248, 184, 52),
            BattleType::Lunar => rgb(156, 134, 246),
            BattleType::Cozy => rgb(244, 134, 176),
            BattleType::Zippy => rgb(96, 212, 146),
            BattleType::Chime => rgb(104, 206, 246),
        }
    }

    /// 5-element cozy effectiveness cycle:
    /// `SOLAR > LUNAR > CHIME > ZIPPY > COZY > SOLAR`.
    /// Returns `(multiplier_pct, label_code)`: `135` (+1 = super), `78` (-1 = resisted), `100` (0 = neutral).
    pub fn effectiveness(self, defender: BattleType) -> (i32, i8) {
        use BattleType::*;
        match (self, defender) {
            (Solar, Lunar) | (Lunar, Chime) | (Chime, Zippy) | (Zippy, Cozy) | (Cozy, Solar) => (135, 1),
            (Lunar, Solar) | (Chime, Lunar) | (Zippy, Chime) | (Cozy, Zippy) | (Solar, Cozy) => (78, -1),
            _ => (100, 0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MoveKind {
    Attack { power: i32, crit_pct: i32 },
    Heal { pct: i32 },
    BuffAtkHeal { heal_pct: i32 },
    BuffDefHeal { heal_pct: i32 },
    DebuffDefAttack { power: i32 },
    DebuffAtkAttack { power: i32 },
}

#[derive(Clone, Copy, Debug)]
pub struct MoveSpec {
    pub name: &'static str,
    pub tag: &'static str,
    pub btype: BattleType,
    pub kind: MoveKind,
    pub max_pp: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct MoveSlot {
    pub spec: MoveSpec,
    pub pp: u8,
}

impl MoveSlot {
    fn new(spec: MoveSpec) -> Self {
        MoveSlot { spec, pp: spec.max_pp }
    }
}

pub fn moves_for_species(species: usize) -> [MoveSlot; 4] {
    let btype = BattleType::from_species(species);
    let basic = MoveSpec {
        name: "POUNCE",
        tag: "NORMAL P14",
        btype: BattleType::Normal,
        kind: MoveKind::Attack { power: 14, crit_pct: 12 },
        max_pp: 20,
    };
    let sig = match btype {
        BattleType::Solar => MoveSpec {
            name: "SUNBEAM",
            tag: "SOLAR P20",
            btype,
            kind: MoveKind::Attack { power: 20, crit_pct: 14 },
            max_pp: 10,
        },
        BattleType::Lunar => MoveSpec {
            name: "STARFALL",
            tag: "LUNAR P20",
            btype,
            kind: MoveKind::Attack { power: 20, crit_pct: 14 },
            max_pp: 10,
        },
        BattleType::Cozy => MoveSpec {
            name: "PILLOW POP",
            tag: "COZY P20",
            btype,
            kind: MoveKind::Attack { power: 20, crit_pct: 14 },
            max_pp: 10,
        },
        BattleType::Zippy => MoveSpec {
            name: "ZOOM DASH",
            tag: "ZIPPY P20",
            btype,
            kind: MoveKind::Attack { power: 20, crit_pct: 16 },
            max_pp: 10,
        },
        _ => MoveSpec {
            name: "CHIME WAVE",
            tag: "CHIME P20",
            btype: BattleType::Chime,
            kind: MoveKind::Attack { power: 20, crit_pct: 14 },
            max_pp: 10,
        },
    };
    let heal = MoveSpec {
        name: "COZY SIP",
        tag: "HEAL +35%",
        btype: BattleType::Cozy,
        kind: MoveKind::Heal { pct: 35 },
        max_pp: 4,
    };
    let special = match btype {
        BattleType::Solar => MoveSpec {
            name: "SUN BATH",
            tag: "ATK+ HEAL",
            btype,
            kind: MoveKind::BuffAtkHeal { heal_pct: 16 },
            max_pp: 6,
        },
        BattleType::Lunar => MoveSpec {
            name: "HEX GLOW",
            tag: "P11 DEF-",
            btype,
            kind: MoveKind::DebuffDefAttack { power: 11 },
            max_pp: 8,
        },
        BattleType::Cozy => MoveSpec {
            name: "FLUFF WALL",
            tag: "DEF+ HEAL",
            btype,
            kind: MoveKind::BuffDefHeal { heal_pct: 18 },
            max_pp: 6,
        },
        BattleType::Zippy => MoveSpec {
            name: "QUICK ZAP",
            tag: "P13 CRIT+",
            btype,
            kind: MoveKind::Attack { power: 13, crit_pct: 36 },
            max_pp: 10,
        },
        _ => MoveSpec {
            name: "LULLABY",
            tag: "P11 ATK-",
            btype: BattleType::Chime,
            kind: MoveKind::DebuffAtkAttack { power: 11 },
            max_pp: 8,
        },
    };
    [MoveSlot::new(basic), MoveSlot::new(sig), MoveSlot::new(heal), MoveSlot::new(special)]
}

#[derive(Clone, Debug)]
pub struct Fighter {
    pub species: usize,
    pub name: String,
    pub hat: u8,
    pub level: u32,
    pub btype: BattleType,
    pub max_hp: i32,
    pub hp: i32,
    /// Smoothly animated displayed HP in 1/16 HP units.
    pub shown_hp_x16: i32,
    pub atk: i32,
    pub def: i32,
    pub atk_stage: i8,
    pub def_stage: i8,
    pub moves: [MoveSlot; 4],
    pub hit_flash: u32,
    pub shake: u32,
    pub sink_px: i32,
}

impl Fighter {
    pub fn build(species: usize, name: String, hat: u8, level: u32) -> Self {
        let sp = species % CREATURES.len();
        let btype = BattleType::from_species(sp);
        let lv = level.clamp(1, 50) as i32;
        let (hp_b, atk_b, def_b) = match btype {
            BattleType::Cozy => (6, 0, 2),
            BattleType::Zippy => (-2, 3, 0),
            BattleType::Solar => (2, 2, 0),
            BattleType::Lunar => (0, 2, 1),
            _ => (2, 1, 2),
        };
        let max_hp = 36 + lv * 8 + hp_b;
        let atk = 10 + lv * 3 + atk_b;
        let def = 6 + lv * 2 + def_b;
        Fighter {
            species: sp,
            name,
            hat,
            level: lv as u32,
            btype,
            max_hp,
            hp: max_hp,
            shown_hp_x16: max_hp * 16,
            atk,
            def,
            atk_stage: 0,
            def_stage: 0,
            moves: moves_for_species(sp),
            hit_flash: 0,
            shake: 0,
            sink_px: 0,
        }
    }

    fn effective_atk(&self) -> i32 {
        let mult = match self.atk_stage.clamp(-2, 3) {
            -2 => 72,
            -1 => 85,
            0 => 100,
            1 => 122,
            2 => 144,
            _ => 165,
        };
        (self.atk * mult / 100).max(4)
    }

    fn effective_def(&self) -> i32 {
        let mult = match self.def_stage.clamp(-2, 3) {
            -2 => 70,
            -1 => 84,
            0 => 100,
            1 => 124,
            2 => 146,
            _ => 168,
        };
        (self.def * mult / 100).max(3)
    }

    fn tick_visuals(&mut self) {
        self.hit_flash = self.hit_flash.saturating_sub(1);
        self.shake = self.shake.saturating_sub(1);
        let target = self.hp * 16;
        if self.shown_hp_x16 > target {
            let step = ((self.shown_hp_x16 - target) / 5).max(3);
            self.shown_hp_x16 = (self.shown_hp_x16 - step).max(target);
        } else if self.shown_hp_x16 < target {
            let step = ((target - self.shown_hp_x16) / 5).max(3);
            self.shown_hp_x16 = (self.shown_hp_x16 + step).min(target);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BattlePhase {
    Intro(u32),
    PlayerChoose,
    ActionAnim {
        actor_is_player: bool,
        move_idx: usize,
        timer: u32,
        impact_done: bool,
    },
    PostAction {
        next_is_enemy: bool,
        timer: u32,
    },
    Fainting {
        enemy_fainted: bool,
        timer: u32,
    },
    Finished {
        player_won: bool,
        coins: u32,
        xp_gained: u32,
        bond_gained: u32,
        leveled_up: bool,
        old_lv: u32,
        new_lv: u32,
    },
}

/// Visual/audio events emitted by `Battle::tick` for `Game` to play SFX/haptics/rewards.
#[derive(Clone, Debug)]
pub enum BattleEvent {
    Sound(SoundCue),
    Haptic(HapticCue),
    Completed {
        player_won: bool,
        enemy_name: String,
        coins: u32,
        xp_gained: u32,
        bond_gained: u32,
    },
}

#[derive(Clone)]
struct FloatingText {
    x: i32,
    y: i32,
    text: String,
    color: u32,
    life: u32,
}

#[derive(Clone, Copy)]
struct BattleParticle {
    x: i32,
    y: i32,
    vx: i32,
    vy: i32,
    color: u32,
    life: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BattleTap {
    None,
    Run,
    Move(usize),
    Rematch,
    Done,
    SpeedUp,
}

pub struct Battle {
    pub player: Fighter,
    pub enemy: Fighter,
    pub phase: BattlePhase,
    pub msg1: String,
    pub msg2: String,
    pub clock: u32,
    pub player_xp_before: u32,
    pub player_xp_need: u32,
    pub total_wins: u32,
    popups: Vec<FloatingText>,
    particles: Vec<BattleParticle>,
    reward_emitted: bool,
}

impl Battle {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        player_species: usize,
        player_name: String,
        player_hat: u8,
        player_level: u32,
        xp_into_lv: u32,
        xp_need: u32,
        total_wins: u32,
        rng: &mut Rng,
    ) -> Self {
        let p_sp = player_species % CREATURES.len();
        let mut e_sp = rng.range(0, CREATURES.len() as i32) as usize;
        if e_sp == p_sp {
            e_sp = (e_sp + 1) % CREATURES.len();
        }
        // Roll enemy level near player level for fair, exciting battles.
        let delta = match rng.range(0, 100) {
            0..25 if player_level > 1 => -1i32,
            25..78 => 0,
            _ => 1,
        };
        let enemy_lv = (player_level as i32 + delta).clamp(1, 50) as u32;
        let enemy_hat = if rng.range(0, 100) < 35 {
            rng.range(1, HATS.len() as i32) as u8
        } else {
            0
        };
        let enemy_name = SPECIES[e_sp].name.to_owned();
        let player = Fighter::build(p_sp, player_name, player_hat, player_level);
        let enemy = Fighter::build(e_sp, enemy_name.clone(), enemy_hat, enemy_lv);

        Battle {
            msg1: format!("WILD {} APPEARED!", enemy_name),
            msg2: format!("LV.{} [{}]", enemy.level, enemy.btype.label()),
            player,
            enemy,
            phase: BattlePhase::Intro(58),
            clock: 0,
            player_xp_before: xp_into_lv,
            player_xp_need: xp_need.max(1),
            total_wins,
            popups: Vec::with_capacity(8),
            particles: Vec::with_capacity(32),
            reward_emitted: false,
        }
    }

    /// Trigger a player move (`0..4`). Returns `true` if accepted.
    pub fn choose_move(&mut self, idx: usize) -> bool {
        if !matches!(self.phase, BattlePhase::PlayerChoose) || idx >= 4 {
            return false;
        }
        let all_empty = self.player.moves.iter().all(|m| m.pp == 0);
        if self.player.moves[idx].pp == 0 && !(all_empty && idx == 0) {
            self.msg1 = format!("{} HAS NO PP LEFT!", self.player.moves[idx].spec.name);
            self.msg2 = "PICK ANOTHER MOVE!".to_owned();
            return false;
        }
        if self.player.moves[idx].pp > 0 {
            self.player.moves[idx].pp -= 1;
        }
        let mname = self.player.moves[idx].spec.name;
        self.msg1 = format!("{} USED {}!", self.player.name, mname);
        self.msg2.clear();
        self.phase = BattlePhase::ActionAnim {
            actor_is_player: true,
            move_idx: idx,
            timer: 38,
            impact_done: false,
        };
        true
    }

    pub fn speed_up(&mut self) {
        match &mut self.phase {
            BattlePhase::Intro(t) => *t = (*t).min(4),
            BattlePhase::PostAction { timer, .. } => *timer = (*timer).min(4),
            _ => {}
        }
    }

    fn pick_enemy_move(&self, rng: &mut Rng) -> usize {
        let low_hp = self.enemy.hp * 100 <= self.enemy.max_hp * 42;
        if low_hp && self.enemy.moves[2].pp > 0 && rng.range(0, 100) < 62 {
            return 2;
        }
        let mut weights = [0i32; 4];
        for (i, slot) in self.enemy.moves.iter().enumerate() {
            if slot.pp == 0 {
                continue;
            }
            let w = match slot.spec.kind {
                MoveKind::Heal { .. } => {
                    if self.enemy.hp * 100 < self.enemy.max_hp * 65 { 18 } else { 0 }
                }
                MoveKind::BuffAtkHeal { .. } | MoveKind::BuffDefHeal { .. } => {
                    if self.enemy.atk_stage >= 2 && self.enemy.def_stage >= 2 { 4 } else { 18 }
                }
                MoveKind::Attack { power, .. } | MoveKind::DebuffDefAttack { power } | MoveKind::DebuffAtkAttack { power } => {
                    let (eff, _) = slot.spec.btype.effectiveness(self.player.btype);
                    (power * eff / 100).max(8)
                }
            };
            weights[i] = w;
        }
        let total: i32 = weights.iter().sum();
        if total <= 0 {
            return 0;
        }
        let mut roll = rng.range(0, total);
        for (i, &w) in weights.iter().enumerate() {
            if roll < w {
                return i;
            }
            roll -= w;
        }
        0
    }

    fn spawn_burst(&mut self, x: i32, y: i32, color: u32, count: usize, rng: &mut Rng) {
        for _ in 0..count {
            if self.particles.len() >= 48 {
                break;
            }
            let vx = rng.range(-28, 29);
            let vy = rng.range(-36, 12);
            self.particles.push(BattleParticle {
                x: x * 16,
                y: y * 16,
                vx,
                vy,
                color,
                life: rng.range(18, 34) as u32,
            });
        }
    }

    fn spawn_popup(&mut self, x: i32, y: i32, text: impl Into<String>, color: u32) {
        self.popups.push(FloatingText { x, y, text: text.into(), color, life: 48 });
    }

    fn resolve_move(
        &mut self,
        actor_is_player: bool,
        move_idx: usize,
        rng: &mut Rng,
        events: &mut Vec<BattleEvent>,
    ) {
        let (spec, atk_val, actor_name, def_val, def_type) = if actor_is_player {
            (
                self.player.moves[move_idx].spec,
                self.player.effective_atk(),
                self.player.name.clone(),
                self.enemy.effective_def(),
                self.enemy.btype,
            )
        } else {
            (
                self.enemy.moves[move_idx].spec,
                self.enemy.effective_atk(),
                self.enemy.name.clone(),
                self.player.effective_def(),
                self.player.btype,
            )
        };
        let (actor_pos, target_pos) = if actor_is_player { (PLAYER_POS, ENEMY_POS) } else { (ENEMY_POS, PLAYER_POS) };

        match spec.kind {
            MoveKind::Heal { pct } => {
                let (healed, new_hp) = if actor_is_player {
                    let h = ((self.player.max_hp * pct) / 100).max(8);
                    let before = self.player.hp;
                    self.player.hp = (self.player.hp + h).min(self.player.max_hp);
                    (self.player.hp - before, self.player.hp)
                } else {
                    let h = ((self.enemy.max_hp * pct) / 100).max(8);
                    let before = self.enemy.hp;
                    self.enemy.hp = (self.enemy.hp + h).min(self.enemy.max_hp);
                    (self.enemy.hp - before, self.enemy.hp)
                };
                let _ = new_hp;
                self.msg2 = format!("{actor_name} RECOVERED +{healed} HP!");
                self.spawn_burst(actor_pos.0, actor_pos.1 - 26, rgb(118, 228, 152), 10, rng);
                self.spawn_popup(actor_pos.0, actor_pos.1 - 44, format!("+{healed} HP"), rgb(112, 234, 148));
                events.push(BattleEvent::Sound(SoundCue::BattleHeal));
                events.push(BattleEvent::Haptic(HapticCue::Sparkle));
            }
            MoveKind::BuffAtkHeal { heal_pct } => {
                let healed = if actor_is_player {
                    self.player.atk_stage = (self.player.atk_stage + 1).min(3);
                    let h = ((self.player.max_hp * heal_pct) / 100).max(4);
                    let b = self.player.hp;
                    self.player.hp = (self.player.hp + h).min(self.player.max_hp);
                    self.player.hp - b
                } else {
                    self.enemy.atk_stage = (self.enemy.atk_stage + 1).min(3);
                    let h = ((self.enemy.max_hp * heal_pct) / 100).max(4);
                    let b = self.enemy.hp;
                    self.enemy.hp = (self.enemy.hp + h).min(self.enemy.max_hp);
                    self.enemy.hp - b
                };
                self.msg2 = if healed > 0 {
                    format!("ATK ROSE! (+{healed} HP)")
                } else {
                    format!("{actor_name}'S ATK ROSE!")
                };
                self.spawn_burst(actor_pos.0, actor_pos.1 - 26, spec.btype.color(), 10, rng);
                self.spawn_popup(actor_pos.0, actor_pos.1 - 44, "ATK UP!", rgb(252, 214, 92));
                events.push(BattleEvent::Sound(SoundCue::BattleBuff));
                events.push(BattleEvent::Haptic(HapticCue::Chime));
            }
            MoveKind::BuffDefHeal { heal_pct } => {
                let healed = if actor_is_player {
                    self.player.def_stage = (self.player.def_stage + 1).min(3);
                    let h = ((self.player.max_hp * heal_pct) / 100).max(4);
                    let b = self.player.hp;
                    self.player.hp = (self.player.hp + h).min(self.player.max_hp);
                    self.player.hp - b
                } else {
                    self.enemy.def_stage = (self.enemy.def_stage + 1).min(3);
                    let h = ((self.enemy.max_hp * heal_pct) / 100).max(4);
                    let b = self.enemy.hp;
                    self.enemy.hp = (self.enemy.hp + h).min(self.enemy.max_hp);
                    self.enemy.hp - b
                };
                self.msg2 = if healed > 0 {
                    format!("DEF ROSE! (+{healed} HP)")
                } else {
                    format!("{actor_name}'S DEF ROSE!")
                };
                self.spawn_burst(actor_pos.0, actor_pos.1 - 26, spec.btype.color(), 10, rng);
                self.spawn_popup(actor_pos.0, actor_pos.1 - 44, "DEF UP!", rgb(146, 216, 255));
                events.push(BattleEvent::Sound(SoundCue::BattleBuff));
                events.push(BattleEvent::Haptic(HapticCue::Chime));
            }
            MoveKind::Attack { power, crit_pct: _ }
            | MoveKind::DebuffDefAttack { power }
            | MoveKind::DebuffAtkAttack { power } => {
                let crit_chance = match spec.kind {
                    MoveKind::Attack { crit_pct, .. } => crit_pct,
                    _ => 10,
                };
                let (eff_pct, eff_sign) = spec.btype.effectiveness(def_type);
                let is_crit = rng.range(0, 100) < crit_chance;
                let var = rng.range(88, 113);
                // Clean RPG damage formula: scales smoothly across levels for 4-7 turn battles.
                let raw = (power * (atk_val + 8) / (def_val + 14)).max(4);
                let mut dmg = (raw * eff_pct / 100) * var / 100;
                if is_crit {
                    dmg = (dmg * 145) / 100;
                }
                let dmg = dmg.max(3);

                let target = if actor_is_player { &mut self.enemy } else { &mut self.player };
                target.hp = (target.hp - dmg).max(0);
                target.hit_flash = 16;
                target.shake = 14;

                let mut extra_note = "";
                match spec.kind {
                    MoveKind::DebuffDefAttack { .. } if target.def_stage > -2 => {
                        target.def_stage -= 1;
                        extra_note = " DEF FELL!";
                    }
                    MoveKind::DebuffAtkAttack { .. } if target.atk_stage > -2 => {
                        target.atk_stage -= 1;
                        extra_note = " ATK FELL!";
                    }
                    _ => {}
                }

                self.msg2 = if is_crit && eff_sign > 0 {
                    format!("SUPER CRIT! -{dmg} HP!")
                } else if is_crit {
                    format!("CRITICAL HIT! -{dmg} HP!{extra_note}")
                } else if eff_sign > 0 {
                    format!("SUPER EFFECTIVE! -{dmg} HP!{extra_note}")
                } else if eff_sign < 0 {
                    format!("NOT VERY EFFECTIVE (-{dmg}){extra_note}")
                } else {
                    format!("DEALT {dmg} DAMAGE!{extra_note}")
                };

                let pop_col = if is_crit || eff_sign > 0 {
                    rgb(255, 224, 84)
                } else {
                    rgb(255, 134, 134)
                };
                let pop_txt = if is_crit {
                    format!("CRIT -{dmg}!")
                } else if eff_sign > 0 {
                    format!("SUPER -{dmg}!")
                } else {
                    format!("-{dmg}")
                };
                self.spawn_burst(target_pos.0, target_pos.1 - 24, spec.btype.color(), if eff_sign > 0 { 14 } else { 9 }, rng);
                self.spawn_popup(target_pos.0, target_pos.1 - 46, pop_txt, pop_col);
                events.push(BattleEvent::Sound(SoundCue::BattleHit { super_eff: eff_sign > 0 || is_crit }));
                events.push(BattleEvent::Haptic(if eff_sign > 0 || is_crit { HapticCue::Bonk } else { HapticCue::Bounce }));
            }
        }
    }

    /// Tick one 60Hz battle frame. Emits SFX/haptic/completion events for `Game`.
    pub fn tick(&mut self, rng: &mut Rng) -> Vec<BattleEvent> {
        self.clock = self.clock.wrapping_add(1);
        let mut events = Vec::new();
        self.player.tick_visuals();
        self.enemy.tick_visuals();

        for p in &mut self.particles {
            p.x += p.vx;
            p.y += p.vy;
            p.vy += 2;
            p.life = p.life.saturating_sub(1);
        }
        self.particles.retain(|p| p.life > 0);
        for ft in &mut self.popups {
            if self.clock.is_multiple_of(3) {
                ft.y -= 1;
            }
            ft.life = ft.life.saturating_sub(1);
        }
        self.popups.retain(|ft| ft.life > 0);

        match self.phase {
            BattlePhase::Intro(t) => {
                if t == 50 {
                    events.push(BattleEvent::Sound(SoundCue::PetChirp {
                        species: self.enemy.species as u8,
                        variant: 0,
                    }));
                }
                if t <= 1 {
                    self.phase = BattlePhase::PlayerChoose;
                    self.msg1 = format!("WHAT WILL {} DO?", self.player.name);
                    self.msg2 = format!("VS {} LV.{} [{}]", self.enemy.name, self.enemy.level, self.enemy.btype.label());
                } else {
                    self.phase = BattlePhase::Intro(t - 1);
                }
            }
            BattlePhase::PlayerChoose => {}
            BattlePhase::ActionAnim { actor_is_player, move_idx, timer, mut impact_done } => {
                if !impact_done && timer <= 22 {
                    impact_done = true;
                    self.resolve_move(actor_is_player, move_idx, rng, &mut events);
                }
                if timer <= 1 {
                    self.phase = BattlePhase::PostAction {
                        next_is_enemy: actor_is_player,
                        timer: 42,
                    };
                } else {
                    self.phase = BattlePhase::ActionAnim {
                        actor_is_player,
                        move_idx,
                        timer: timer - 1,
                        impact_done,
                    };
                }
            }
            BattlePhase::PostAction { next_is_enemy, timer } => {
                // Wait until draining HP bar has settled before advancing or fainting!
                let hp_settled = self.player.shown_hp_x16 == self.player.hp * 16
                    && self.enemy.shown_hp_x16 == self.enemy.hp * 16;
                if timer <= 1 && hp_settled {
                    if self.enemy.hp <= 0 {
                        self.msg1 = format!("{} FAINTED!", self.enemy.name);
                        self.msg2 = format!("{} WINS THE BATTLE!", self.player.name);
                        self.phase = BattlePhase::Fainting { enemy_fainted: true, timer: 50 };
                        events.push(BattleEvent::Sound(SoundCue::BattleFaint));
                        events.push(BattleEvent::Haptic(HapticCue::Sparkle));
                    } else if self.player.hp <= 0 {
                        self.msg1 = format!("{} FAINTED!", self.player.name);
                        self.msg2 = "REST UP AND TRY AGAIN!".to_owned();
                        self.phase = BattlePhase::Fainting { enemy_fainted: false, timer: 50 };
                        events.push(BattleEvent::Sound(SoundCue::BattleFaint));
                        events.push(BattleEvent::Haptic(HapticCue::Bonk));
                    } else if next_is_enemy {
                        let e_move = self.pick_enemy_move(rng);
                        if self.enemy.moves[e_move].pp > 0 {
                            self.enemy.moves[e_move].pp -= 1;
                        }
                        let mname = self.enemy.moves[e_move].spec.name;
                        self.msg1 = format!("{} USED {}!", self.enemy.name, mname);
                        self.msg2.clear();
                        self.phase = BattlePhase::ActionAnim {
                            actor_is_player: false,
                            move_idx: e_move,
                            timer: 38,
                            impact_done: false,
                        };
                    } else {
                        self.phase = BattlePhase::PlayerChoose;
                        self.msg1 = format!("WHAT WILL {} DO?", self.player.name);
                        self.msg2 = format!("VS {} LV.{} [{}]", self.enemy.name, self.enemy.level, self.enemy.btype.label());
                    }
                } else if timer > 1 {
                    self.phase = BattlePhase::PostAction { next_is_enemy, timer: timer - 1 };
                }
            }
            BattlePhase::Fainting { enemy_fainted, timer } => {
                if enemy_fainted {
                    self.enemy.sink_px = ((50 - timer) as i32 * 52 / 50).clamp(0, 56);
                } else {
                    self.player.sink_px = ((50 - timer) as i32 * 52 / 50).clamp(0, 56);
                }
                if timer <= 1 {
                    let player_won = enemy_fainted;
                    let coins = if player_won { 18 + self.enemy.level * 4 } else { 0 };
                    let xp_gained = if player_won { 30 + self.enemy.level * 8 } else { 10 };
                    let bond_gained = if player_won { 12 } else { 4 };
                    let old_lv = self.player.level;
                    let new_lv = if self.player_xp_before + xp_gained >= self.player_xp_need && old_lv < 50 {
                        old_lv + 1
                    } else {
                        old_lv
                    };
                    let leveled_up = new_lv > old_lv;
                    if player_won {
                        self.total_wins += 1;
                        self.player.level = new_lv;
                        self.msg1 = if leveled_up {
                            format!("LEVEL UP! LV.{old_lv} -> LV.{new_lv}!")
                        } else {
                            format!("VICTORY VS {}!", self.enemy.name)
                        };
                        self.msg2 = format!("+{coins}* COINS   +{xp_gained} EXP");
                    } else {
                        self.msg1 = format!("{} NEEDS A QUICK REST!", self.player.name);
                        self.msg2 = format!("+{xp_gained} EXP   +{bond_gained}^ BOND");
                    }
                    self.phase = BattlePhase::Finished {
                        player_won,
                        coins,
                        xp_gained,
                        bond_gained,
                        leveled_up,
                        old_lv,
                        new_lv,
                    };
                    if !self.reward_emitted {
                        self.reward_emitted = true;
                        events.push(BattleEvent::Sound(if leveled_up {
                            SoundCue::LevelUp
                        } else if player_won {
                            SoundCue::QuestComplete
                        } else {
                            SoundCue::UiBack
                        }));
                        events.push(BattleEvent::Completed {
                            player_won,
                            enemy_name: self.enemy.name.clone(),
                            coins,
                            xp_gained,
                            bond_gained,
                        });
                    }
                } else {
                    self.phase = BattlePhase::Fainting { enemy_fainted, timer: timer - 1 };
                }
            }
            BattlePhase::Finished { .. } => {}
        }

        events
    }

    pub fn tap(&mut self, vp: Viewport, rx: i32, ry: i32) -> BattleTap {
        let (run_r, move_rs, rematch_r, done_r, box_r) = battle_rects(vp);
        if run_r.contains(rx, ry) {
            return BattleTap::Run;
        }
        match self.phase {
            BattlePhase::PlayerChoose => {
                for (i, r) in move_rs.iter().enumerate() {
                    if r.contains(rx, ry) {
                        return BattleTap::Move(i);
                    }
                }
                BattleTap::None
            }
            BattlePhase::Finished { .. } => {
                if rematch_r.contains(rx, ry) {
                    BattleTap::Rematch
                } else if done_r.contains(rx, ry) {
                    BattleTap::Done
                } else {
                    BattleTap::None
                }
            }
            BattlePhase::Intro(_) | BattlePhase::PostAction { .. } => {
                if box_r.contains(rx, ry) {
                    BattleTap::SpeedUp
                } else {
                    BattleTap::None
                }
            }
            _ => BattleTap::None,
        }
    }

    pub fn draw(&self, c: &mut Canvas, vp: Viewport, scene: &Scene, night: bool) {
        let pal = Palette::for_night(night);

        // Soft atmospheric scrim over the live room backdrop so the battle arena pops cleanly!
        let scrim = if night { argb(82, 16, 12, 32) } else { argb(56, 250, 240, 224) };
        c.fill_rect(0, 0, c.w, c.h, scrim);

        // Cozy battle turf platforms under enemy (top-right) and player (bottom-left).
        draw_turf_pad(c, ENEMY_POS.0, ENEMY_POS.1, 38, 10, night);
        draw_turf_pad(c, PLAYER_POS.0, PLAYER_POS.1, 42, 11, night);

        // Compute dynamic lunge / intro slide / shake / victory hop offsets.
        let (mut px, mut py, mut p_lift, mut p_frame) = (PLAYER_POS.0, PLAYER_POS.1, 0, IDLE);
        let (mut ex, mut ey, mut e_lift, mut e_frame) = (ENEMY_POS.0, ENEMY_POS.1, 0, IDLE);

        match self.phase {
            BattlePhase::Intro(t) => {
                let slide = (t as i32 * 84 / 58).max(0);
                ex += slide;
                if t > 8 {
                    e_frame = WALK[((self.clock / 6) % 2) as usize];
                }
            }
            BattlePhase::ActionAnim { actor_is_player, move_idx, timer, .. } => {
                let progress = 38 - timer as i32; // 0..37
                let lunge = if progress < 16 {
                    progress
                } else if progress < 32 {
                    32 - progress
                } else {
                    0
                };
                let is_self_move = matches!(
                    if actor_is_player { self.player.moves[move_idx].spec.kind } else { self.enemy.moves[move_idx].spec.kind },
                    MoveKind::Heal { .. } | MoveKind::BuffAtkHeal { .. } | MoveKind::BuffDefHeal { .. }
                );
                if actor_is_player {
                    p_frame = if is_self_move { HAPPY } else { REACH };
                    if is_self_move {
                        p_lift = (lunge * 10 / 16).max(0);
                    } else {
                        px += lunge * 22 / 16;
                        py -= lunge * 10 / 16;
                        p_lift = (lunge * 8 / 16).max(0);
                    }
                } else {
                    e_frame = if is_self_move { HAPPY } else { REACH };
                    if is_self_move {
                        e_lift = (lunge * 10 / 16).max(0);
                    } else {
                        ex -= lunge * 22 / 16;
                        ey += lunge * 10 / 16;
                        e_lift = (lunge * 8 / 16).max(0);
                    }
                }
            }
            BattlePhase::Fainting { enemy_fainted, .. } => {
                if enemy_fainted {
                    e_frame = SAD;
                    p_frame = HAPPY;
                } else {
                    p_frame = SAD;
                    e_frame = HAPPY;
                }
            }
            BattlePhase::Finished { player_won, .. } => {
                if player_won {
                    p_frame = HAPPY;
                    let cyc = (self.clock % 32) as i32;
                    p_lift = if cyc < 16 { 10 * cyc * (16 - cyc) / 64 } else { 0 };
                    e_frame = TIRED;
                } else {
                    e_frame = HAPPY;
                    let cyc = (self.clock % 32) as i32;
                    e_lift = if cyc < 16 { 10 * cyc * (16 - cyc) / 64 } else { 0 };
                    p_frame = TIRED;
                }
            }
            _ => {}
        }

        if self.player.shake > 0 {
            px += if (self.player.shake / 2).is_multiple_of(2) { -3 } else { 3 };
            p_frame = SAD;
        }
        if self.enemy.shake > 0 {
            ex += if (self.enemy.shake / 2).is_multiple_of(2) { 3 } else { -3 };
            e_frame = SAD;
        }
        if self.player.hp * 5 <= self.player.max_hp && p_frame == IDLE {
            p_frame = TIRED;
        }
        if self.enemy.hp * 5 <= self.enemy.max_hp && e_frame == IDLE {
            e_frame = TIRED;
        }

        // Draw Enemy (back/upper) then Player (front/lower).
        pet::draw_battle_fighter(
            c,
            scene,
            self.enemy.species,
            self.enemy.hat,
            ex,
            ey,
            e_lift,
            e_frame,
            true,
            0,
            self.clock,
            self.enemy.hit_flash,
            self.enemy.sink_px,
        );
        pet::draw_battle_fighter(
            c,
            scene,
            self.player.species,
            self.player.hat,
            px,
            py,
            p_lift,
            p_frame,
            false,
            0,
            self.clock,
            self.player.hit_flash,
            self.player.sink_px,
        );

        // Active typed attack projectile traveling between attacker and target!
        if let BattlePhase::ActionAnim { actor_is_player, move_idx, timer, .. } = self.phase
            && (16..=32).contains(&timer)
        {
            let spec = if actor_is_player {
                self.player.moves[move_idx].spec
            } else {
                self.enemy.moves[move_idx].spec
            };
            let is_attack = matches!(
                spec.kind,
                MoveKind::Attack { .. } | MoveKind::DebuffDefAttack { .. } | MoveKind::DebuffAtkAttack { .. }
            );
            if is_attack {
                let frac = (32 - timer) as i32; // 0..=16
                let (x0, y0, x1, y1) = if actor_is_player {
                    (PLAYER_POS.0 + 18, PLAYER_POS.1 - 30, ENEMY_POS.0 - 8, ENEMY_POS.1 - 24)
                } else {
                    (ENEMY_POS.0 - 18, ENEMY_POS.1 - 24, PLAYER_POS.0 + 8, PLAYER_POS.1 - 28)
                };
                let bx = x0 + (x1 - x0) * frac / 16;
                let by = y0 + (y1 - y0) * frac / 16;
                let col = spec.btype.color();
                c.fill_circle(bx, by, 7, argb(145, ((col >> 16) & 255) as u8, ((col >> 8) & 255) as u8, (col & 255) as u8));
                c.fill_circle(bx, by, 4, col);
                c.fill_circle(bx, by, 2, rgb(255, 252, 240));
                // Motion trail orb
                let tx = x0 + (x1 - x0) * (frac - 3).max(0) / 16;
                let ty = y0 + (y1 - y0) * (frac - 3).max(0) / 16;
                c.fill_circle(tx, ty, 3, col);
            }
        }

        // Battle impact particles & floating damage/status popups.
        for p in &self.particles {
            let (px, py) = (p.x >> 4, p.y >> 4);
            c.fill_circle(px, py, if p.life > 14 { 2 } else { 1 }, p.color);
        }
        for ft in &self.popups {
            font::draw_centered(c, ft.x, ft.y, &ft.text, ft.color, Some(rgb(28, 20, 36)));
        }

        // ---- Classic Pokemon Battle HUD -------------------------------------
        let ty = vp.top_hud_y();
        let (run_r, move_rs, rematch_r, done_r, box_r) = battle_rects(vp);

        // 1. Top battle header bar + RUN button
        c.fill_round_rect(10, ty, ROOM_W - 20, 20, 6, pal.bg, Some(pal.border));
        font::draw(c, 16, ty + 7, "PET BATTLE", pal.text, Some(pal.shadow));
        let wins_lbl = format!("WINS:{}", self.total_wins);
        font::draw(c, 122, ty + 7, &wins_lbl, pal.subtext, None);
        c.fill_round_rect(run_r.x0, run_r.y0, run_r.w, run_r.h, 4, pal.bg_alt, Some(pal.border));
        font::draw_centered(c, run_r.x0 + run_r.w / 2, run_r.y0 + 5, "RUN", pal.text, None);

        // 2. Enemy status plate (classic Pokemon placement directly left of rival)
        draw_fighter_plate(c, 10, (CORE_Y + 46).max(ty + 26), 124, 38, &self.enemy, None, &pal);

        // 3. Player status plate (middle-right, includes cyan EXP bar!)
        let xp_ratio = if let BattlePhase::Finished { xp_gained, .. } = self.phase {
            ((self.player_xp_before + xp_gained) * 100 / self.player_xp_need).min(100)
        } else {
            (self.player_xp_before * 100 / self.player_xp_need).min(100)
        };
        draw_fighter_plate(c, 106, CORE_Y + 150, 124, 46, &self.player, Some(xp_ratio), &pal);

        // 4. Bottom Pokemon dialogue + command panel
        c.fill_round_rect(box_r.x0, box_r.y0, box_r.w, box_r.h, 9, pal.bg, Some(pal.active_border));

        // Dialogue sub-box
        c.fill_round_rect(box_r.x0 + 6, box_r.y0 + 6, box_r.w - 12, 28, 6, pal.bg_alt, Some(pal.border));
        let l1 = if self.msg1.len() > 33 { &self.msg1[..33] } else { &self.msg1 };
        let l2 = if self.msg2.len() > 33 { &self.msg2[..33] } else { &self.msg2 };
        font::draw_centered(c, ROOM_W / 2, box_r.y0 + 11, l1, pal.text, Some(pal.shadow));
        font::draw_centered(c, ROOM_W / 2, box_r.y0 + 21, l2, pal.subtext, None);

        match self.phase {
            BattlePhase::PlayerChoose => {
                let all_empty = self.player.moves.iter().all(|m| m.pp == 0);
                for (i, (r, slot)) in move_rs.iter().zip(self.player.moves.iter()).enumerate() {
                    let usable = slot.pp > 0 || (all_empty && i == 0);
                    let bg = if usable { pal.bg_alt } else { pal.bg };
                    let bd = if usable { pal.border } else { pal.track };
                    c.fill_round_rect(r.x0, r.y0, r.w, r.h, 6, bg, Some(bd));
                    // Type color accent stripe on left edge of move button
                    let stripe = if usable { slot.spec.btype.color() } else { pal.subtext };
                    c.fill_round_rect(r.x0 + 3, r.y0 + 4, 3, r.h - 8, 1, stripe, None);

                    let name_col = if usable { pal.text } else { pal.subtext };
                    font::draw(c, r.x0 + 9, r.y0 + 6, slot.spec.name, name_col, None);
                    font::draw(c, r.x0 + 9, r.y0 + 17, slot.spec.tag, pal.subtext, None);
                    let pp_txt = format!("PP {}/{}", slot.pp, slot.spec.max_pp);
                    font::draw(c, r.x0 + 9, r.y0 + 28, &pp_txt, if slot.pp == 0 { rgb(220, 108, 104) } else { pal.subtext }, None);

                    // Subtle effectiveness hint on attacking moves so type strategy shines!
                    let is_atk = matches!(
                        slot.spec.kind,
                        MoveKind::Attack { .. } | MoveKind::DebuffDefAttack { .. } | MoveKind::DebuffAtkAttack { .. }
                    );
                    if is_atk && usable {
                        let (_, sign) = slot.spec.btype.effectiveness(self.enemy.btype);
                        if sign > 0 {
                            let h = "SUPER";
                            let hc = if night { rgb(124, 232, 152) } else { rgb(48, 146, 78) };
                            font::draw(c, r.x0 + r.w - 4 - font::width(h), r.y0 + 28, h, hc, None);
                        } else if sign < 0 {
                            let h = "WEAK";
                            font::draw(c, r.x0 + r.w - 4 - font::width(h), r.y0 + 28, h, pal.subtext, None);
                        }
                    }
                }
            }
            BattlePhase::Finished {
                player_won,
                coins,
                xp_gained,
                bond_gained,
                leveled_up,
                old_lv,
                new_lv,
            } => {
                c.fill_round_rect(box_r.x0 + 6, box_r.y0 + 38, box_r.w - 12, 50, 6, pal.bg_alt, Some(pal.border));
                if player_won {
                    let gold = if night { rgb(252, 206, 78) } else { rgb(196, 126, 24) };
                    let ok = if night { rgb(124, 232, 152) } else { rgb(48, 142, 76) };
                    font::draw_centered(
                        c,
                        ROOM_W / 2,
                        box_r.y0 + 46,
                        &format!("+{coins}* COINS   +{xp_gained} EXP"),
                        gold,
                        Some(pal.shadow),
                    );
                    if leveled_up {
                        font::draw_centered(
                            c,
                            ROOM_W / 2,
                            box_r.y0 + 60,
                            &format!("LEVEL UP! LV.{old_lv} -> LV.{new_lv} *"),
                            ok,
                            None,
                        );
                    } else {
                        font::draw_centered(
                            c,
                            ROOM_W / 2,
                            box_r.y0 + 60,
                            &format!("BOND +{bond_gained}^   WINS: {}", self.total_wins),
                            pal.text,
                            None,
                        );
                    }
                    font::draw_centered(c, ROOM_W / 2, box_r.y0 + 74, "GREAT TEAMWORK!", pal.subtext, None);
                } else {
                    font::draw_centered(
                        c,
                        ROOM_W / 2,
                        box_r.y0 + 48,
                        &format!("GOOD TRY! +{xp_gained} EXP  +{bond_gained}^"),
                        pal.text,
                        Some(pal.shadow),
                    );
                    font::draw_centered(
                        c,
                        ROOM_W / 2,
                        box_r.y0 + 64,
                        "NO COINS LOST - TRY AGAIN!",
                        pal.subtext,
                        None,
                    );
                }
                let rem_fill = if night { rgb(68, 158, 98) } else { rgb(78, 172, 108) };
                let rem_bd = if night { rgb(146, 232, 172) } else { rgb(48, 120, 72) };
                c.fill_round_rect(rematch_r.x0, rematch_r.y0, rematch_r.w, rematch_r.h, 7, rem_fill, Some(rem_bd));
                font::draw_centered(
                    c,
                    rematch_r.x0 + rematch_r.w / 2,
                    rematch_r.y0 + 10,
                    "NEXT FOE",
                    rgb(255, 255, 255),
                    Some(rgb(36, 90, 54)),
                );
                c.fill_round_rect(done_r.x0, done_r.y0, done_r.w, done_r.h, 7, pal.bg_alt, Some(pal.border));
                font::draw_centered(c, done_r.x0 + done_r.w / 2, done_r.y0 + 10, "DONE", pal.text, None);
            }
            _ => {
                // Dimmed non-interactive turn status while attack / enemy turn animates.
                c.fill_round_rect(box_r.x0 + 6, box_r.y0 + 38, box_r.w - 12, 86, 6, pal.bg_alt, Some(pal.border));
                let status = match self.phase {
                    BattlePhase::Intro(_) => "GET READY TO BATTLE!",
                    BattlePhase::ActionAnim { actor_is_player: true, .. } => "YOUR PET ATTACKS!",
                    BattlePhase::ActionAnim { actor_is_player: false, .. } => "RIVAL'S TURN!",
                    BattlePhase::PostAction { next_is_enemy: true, .. } => "RIVAL PREPARES A MOVE...",
                    BattlePhase::PostAction { next_is_enemy: false, .. } => "YOUR TURN NEXT!",
                    BattlePhase::Fainting { enemy_fainted: true, .. } => "RIVAL FAINTED!",
                    BattlePhase::Fainting { enemy_fainted: false, .. } => "OH NO! FAINTED!",
                    _ => "",
                };
                font::draw_centered(c, ROOM_W / 2, box_r.y0 + 66, status, pal.text, Some(pal.shadow));
                let dots = match (self.clock / 12) % 4 {
                    0 => "*",
                    1 => "* *",
                    2 => "* * *",
                    _ => "* *",
                };
                font::draw_centered(c, ROOM_W / 2, box_r.y0 + 82, dots, pal.active_border, None);
                if matches!(self.phase, BattlePhase::Intro(_) | BattlePhase::PostAction { .. }) {
                    font::draw_centered(c, ROOM_W / 2, box_r.y0 + 106, "TAP TO SPEED UP", pal.subtext, None);
                }
            }
        }
    }
}

pub fn battle_rects(vp: Viewport) -> (Rect, [Rect; 4], Rect, Rect, Rect) {
    let ty = vp.top_hud_y();
    let run_r = Rect::new(186, ty + 2, 40, 16);
    let dy = (CORE_Y + 230).min(vp.view_y0 + vp.vis_h - 132 - 6);
    let box_r = Rect::new(8, dy, ROOM_W - 16, 132);
    let bw = 103;
    let bh = 40;
    let gx = 6;
    let gy = 6;
    let x0 = box_r.x0 + 6;
    let y0 = box_r.y0 + 38;
    let moves = [
        Rect::new(x0, y0, bw, bh),
        Rect::new(x0 + bw + gx, y0, bw, bh),
        Rect::new(x0, y0 + bh + gy, bw, bh),
        Rect::new(x0 + bw + gx, y0 + bh + gy, bw, bh),
    ];
    let rematch_r = Rect::new(x0, box_r.y0 + 94, bw, 28);
    let done_r = Rect::new(x0 + bw + gx, box_r.y0 + 94, bw, 28);
    (run_r, moves, rematch_r, done_r, box_r)
}

fn draw_turf_pad(c: &mut Canvas, cx: i32, cy: i32, rx: i32, ry: i32, night: bool) {
    let rim = if night { argb(175, 28, 24, 48) } else { argb(150, 118, 144, 96) };
    let outer = if night { argb(175, 58, 52, 92) } else { argb(165, 174, 198, 148) };
    let inner = if night { argb(185, 78, 72, 118) } else { argb(180, 206, 226, 174) };
    let full = rx * rx * ry * ry;
    // Soft underside shadow rim for a grounded Pokemon-style battle pad
    let rim_cy = cy + 2;
    for y in (rim_cy - ry).max(0)..=(rim_cy + ry).min(c.h - 1) {
        let dy = y - rim_cy;
        for x in (cx - rx).max(0)..=(cx + rx).min(c.w - 1) {
            let dx = x - cx;
            if dx * dx * ry * ry + dy * dy * rx * rx <= full {
                c.put(x, y, rim);
            }
        }
    }
    let ya = (cy - ry).max(0);
    let yb = (cy + ry).min(c.h - 1);
    let xa = (cx - rx).max(0);
    let xb = (cx + rx).min(c.w - 1);
    for y in ya..=yb {
        let dy = y - cy;
        for x in xa..=xb {
            let dx = x - cx;
            let d = dx * dx * ry * ry + dy * dy * rx * rx;
            if d <= full {
                let col = if d * 5 < full * 3 { inner } else { outer };
                c.put(x, y, col);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_fighter_plate(
    c: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    f: &Fighter,
    exp_pct: Option<u32>,
    pal: &Palette,
) {
    let bd = if exp_pct.is_some() { pal.active_border } else { pal.border };
    c.fill_round_rect(x, y, w, h, 7, pal.bg, Some(bd));

    let short_name = &f.name[..f.name.len().min(9)];
    font::draw(c, x + 6, y + 5, short_name, pal.text, Some(pal.shadow));
    let lv_s = format!("LV.{}", f.level);
    font::draw(c, x + w - 6 - font::width(&lv_s), y + 5, &lv_s, pal.text, None);

    // HP bar
    font::draw(c, x + 6, y + 16, "HP", pal.subtext, None);
    let gx = x + 21;
    let gw = w - 27;
    let gh = 7;
    c.fill_round_rect(gx, y + 16, gw, gh, 3, pal.track, Some(pal.border));
    let shown_hp = (f.shown_hp_x16 + 8) / 16;
    let ratio_pct = (f.shown_hp_x16 * 100 / (f.max_hp.max(1) * 16)).clamp(0, 100);
    let fill_w = if shown_hp > 0 {
        (((gw - 2) * ratio_pct) / 100).max(2)
    } else {
        0
    };
    if fill_w > 0 {
        let hp_col = if ratio_pct > 50 {
            rgb(94, 206, 126)
        } else if ratio_pct > 20 {
            rgb(248, 194, 62)
        } else {
            rgb(242, 92, 92)
        };
        c.fill_round_rect(gx + 1, y + 17, fill_w, gh - 2, 2, hp_col, None);
        if fill_w >= 4 {
            c.fill_rect(gx + 2, y + 17, fill_w - 2, 1, argb(95, 255, 255, 255));
        }
    }

    // Type badge + numeric HP
    c.fill_circle(x + 8, y + 29, 2, f.btype.color());
    let mut tag = f.btype.label().to_owned();
    if f.atk_stage > 0 {
        tag = format!("A+{}", f.atk_stage);
    } else if f.atk_stage < 0 {
        tag = format!("A{}", f.atk_stage);
    } else if f.def_stage > 0 {
        tag = format!("D+{}", f.def_stage);
    } else if f.def_stage < 0 {
        tag = format!("D{}", f.def_stage);
    }
    font::draw(c, x + 13, y + 26, &tag, pal.subtext, None);
    let hp_txt = format!("{}/{}", shown_hp.clamp(0, f.max_hp), f.max_hp);
    font::draw(c, x + w - 6 - font::width(&hp_txt), y + 26, &hp_txt, pal.text, None);

    // Optional cyan Pokemon-style EXP bar on the player's plate
    if let Some(pct) = exp_pct {
        font::draw(c, x + 6, y + 36, "XP", pal.subtext, None);
        let egx = x + 21;
        let egw = w - 27;
        c.fill_round_rect(egx, y + 37, egw, 4, 2, pal.track, None);
        let ew = ((egw - 2) * pct.min(100) as i32 / 100).max(if pct > 0 { 2 } else { 0 });
        if ew > 0 {
            c.fill_round_rect(egx + 1, y + 38, ew, 2, 1, rgb(92, 206, 250), None);
        }
    }
}

/// Handcrafted 12x12 pixel-art crossed-swords battle emblem for the Play tray.
pub fn draw_battle_icon(c: &mut Canvas, x: i32, y: i32, scale: i32) {
    let rows: [&[u8; 12]; 12] = [
        b".oo......oo.",
        b"oWbo....obWo",
        b"obWbo..obWbo",
        b".obWboobWbo.",
        b"..obWWWWbo..",
        b"...obWWbo...",
        b"..oGobWboGo.",
        b".oGyoWWoyGo.",
        b"..ooGooGoo..",
        b".oRbo..obRo.",
        b"oGGo....oGGo",
        b".oo......oo.",
    ];
    for (ry, row) in rows.iter().enumerate() {
        for (rx, &ch) in row.iter().enumerate() {
            let col = match ch {
                b'o' => rgb(54, 38, 52),
                b'W' => rgb(246, 248, 255),
                b'b' => rgb(172, 192, 224),
                b'G' => rgb(248, 192, 62),
                b'y' => rgb(255, 232, 124),
                b'R' => rgb(228, 96, 114),
                _ => continue,
            };
            for dy in 0..scale {
                for dx in 0..scale {
                    c.put_opaque(x + rx as i32 * scale + dx, y + ry as i32 * scale + dy, col);
                }
            }
        }
    }
}
