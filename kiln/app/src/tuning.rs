//! Live tuning: `tune.txt` at the project root, reread whenever it changes while the game runs.
//! Lines are `key = value`; `#` starts a comment. Unknown keys are reported, never fatal.

use crate::ragdoll::Stance;
use crate::sword::{CombatTune, SwordTune};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    pub stance: Stance,
    /// Impulse of a shove (E) and a hard hit (Shift+E), N·s.
    pub shove: f32,
    pub hard_hit: f32,
    /// How firmly walking into a body nudges it (impulse per metre of overlap per kg).
    pub push_nudge: f32,
    /// Player movement.
    pub walk_speed: f32,
    pub sprint_mult: f32,
    pub jump_speed: f32,
    pub ground_friction: f32,
    pub air_control: f32,
    /// Your sword and arm, and how a landed blow feels.
    pub sword: SwordTune,
    pub swing: kiln_core::swing::SwingTune,
    pub swing_dead_zone: f32,
    pub combat: CombatTune,
    /// Multipliers on hit-stop and camera kick.
    pub hitstop: f32,
    pub kick: f32,
    /// The bandit as a fighter, health and damage for both of you.
    pub fight: crate::fight::FightTune,
    pub projectile_mass_kg: f32,
    pub splash_impulse_ratio: f32,
    pub regen_fraction_s: f32,
    pub regen_delay_s: f32,
    /// How far ahead the bandit waits when a game starts (m), and how many frame times the game's
    /// clock averages.
    pub bandit_waits: f32,
    pub frame_average: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        let t = kiln_core::tune::DEFAULTS;
        let magic = kiln_core::magic::MagicTune::default();
        use kiln_core::tune::*;
        Tuning { stance: Stance::default(), shove: 80.0, hard_hit: 220.0, push_nudge: 1.5, walk_speed: t[WALK_SPEED], sprint_mult: t[SPRINT_MULT], jump_speed: t[JUMP_SPEED], ground_friction: t[GROUND_FRICTION], air_control: t[AIR_CONTROL], sword: SwordTune::default(), swing: kiln_core::swing::SwingTune::default(), swing_dead_zone: 8.0, combat: CombatTune::default(), hitstop: 1.0, kick: 1.0, fight: Default::default(), projectile_mass_kg: magic.mass_kg, splash_impulse_ratio: magic.splash_impulse_ratio, regen_fraction_s: magic.regen_fraction_s, regen_delay_s: magic.regen_delay_ticks as f32 * crate::DT, bandit_waits: 18.0, frame_average: 12.0 }
    }
}

macro_rules! fields {
    ($m:ident) => {
        $m!(
            ("magic.projectile_mass_kg", projectile_mass_kg, "Effective mass carried by a newly released missile (kg)"),
            ("magic.splash_impulse_ratio", splash_impulse_ratio, "Carrier momentum fraction at the centre of a splash"),
            ("magic.regen_fraction_s", regen_fraction_s, "Fraction of the magicka pool restored per second"),
            ("magic.regen_delay_s", regen_delay_s, "Seconds before magicka recovery after a cast"),
            ("stance.spine_hz", stance.spine_hz, "Spine, neck and head muscle stiffness (Hz)"),
            ("stance.leg_hz", stance.leg_hz, "Leg muscle stiffness (Hz)"),
            ("stance.arm_hz", stance.arm_hz, "Arm muscle stiffness (Hz)"),
            ("stance.zeta", stance.zeta, "Muscle damping ratio (1 = critical)"),
            ("stance.root_hz", stance.root_hz, "Root assist spring (Hz): how firmly the body is held up"),
            ("stance.root_upright_hz", stance.root_upright_hz, "Root assist uprightness (Hz)"),
            ("stance.root_zeta", stance.root_zeta, "Root assist damping ratio"),
            ("stance.follow", stance.follow, "How fast the root drifts to where a hit pushed it (1/s); 0 = punching bag"),
            ("stance.support_reach", stance.support_reach, "How far (m) his centre may settle from his feet after a hit"),
            ("stance.gravity_comp", stance.gravity_comp, "Share of limb weight the muscles carry (0..1)"),
            ("stance.limit_margin", stance.limit_margin, "How far inside joint limits the stance stays (rad); applies when you press R"),
            ("stance.elbow_bend", stance.elbow_bend, "Relaxed elbow bend (rad); applies when you press R"),
            ("stance.hit_softness", stance.hit_softness, "How loose the body goes at a full hit (multiplier - 1)"),
            ("stance.hit_reference", stance.hit_reference, "Impulse that counts as a full hit (N·s)"),
            ("stance.recover", stance.recover, "Seconds for muscle tone to return"),
            ("shove", shove, "E: shove impulse (N·s)"),
            ("hard_hit", hard_hit, "Shift+E: hard hit impulse (N·s)"),
            ("push_nudge", push_nudge, "How firmly walking into him nudges him"),
            ("player.walk_speed", walk_speed, "Player walk speed (m/s)"),
            ("player.sprint_mult", sprint_mult, "Sprint speed multiplier"),
            ("player.jump_speed", jump_speed, "Jump take-off speed (m/s)"),
            ("player.ground_friction", ground_friction, "How fast you reach speed on the ground"),
            ("player.air_control", air_control, "Steering in the air"),
            ("sword.mass", sword.mass, "Sword mass (kg); applies when you press R"),
            ("sword.strength_hz", sword.strength_hz, "How tightly your arm holds the blade to the swing (Hz); applies when you press R"),
            ("sword.max_force", sword.max_force, "Strongest pull your arm puts on the sword (N)"),
            ("sword.max_torque", sword.max_torque, "Strongest twist your arm puts on the sword (N·m)"),
            ("sword.sprint_drop", sword.sprint_drop, "How far the grip lowers at full sprint (metres)"),
            ("sword.sprint_sway", sword.sprint_sway, "Side-to-side movement of the grip at full sprint (peak metres)"),
            ("swing.windup", swing.windup, "Seconds to chamber a tapped cut"),
            ("input.jump_attack_lead", swing.jump_input_lead, "Seconds a click can lead takeoff and still start a jump slash"),
            ("input.swing_dead_zone", swing_dead_zone, "Mouse travel for a deliberate sideways or downward slash (raw counts)"),
            ("swing.overhead_hold", swing.heavy_after, "Seconds to hold left mouse to choose an overhead"),
            ("swing.strike", swing.strike, "Seconds for a light cut to travel from chamber to follow-through"),
            ("swing.jab_strike", swing.jab_strike, "Seconds for the middle-button jab to extend"),
            ("swing.thrust_strike", swing.thrust_strike, "Seconds for the advancing thrust to extend"),
            ("swing.heavy_strike", swing.heavy_strike, "Seconds for a heavy cut to travel from chamber to follow-through"),
            ("swing.recover", swing.recover, "Seconds to return to a ready grip after a miss"),
            ("block.raise_time", swing.block_time, "Seconds to raise or lower a frontal block"),
            ("combat.reaction", combat.reaction, "How hard he recoils from a landed blow (times its impulse)"),
            ("combat.flinch_reference", combat.flinch_reference, "Blow (N·s) that makes him flinch as hard as a full hit"),
            ("combat.heavy_force", combat.heavy_force, "How much harder your arm drives in a heavy attack"),
            ("combat.guard_force", combat.guard_force, "How firmly your arm holds the sword at guard"),
            ("combat.impact_min", combat.impact_min, "Blow (N·s) that counts as landing and stops the strike"),
            ("combat.hitstop", hitstop, "Hit-stop length (multiplier; 0 turns it off)"),
            ("combat.kick", kick, "Camera kick on a landed blow (multiplier; 0 turns it off)"),
            ("health.max", fight.damage.max, "Health of each fighter, you and the bandit"),
            ("damage.per_impulse", fight.damage.per_impulse, "Health lost per N·s of blade contact above the floor, on the torso"),
            ("damage.floor", fight.damage.floor, "Blade contact (N·s) that does no harm"),
            ("damage.head", fight.damage.head, "Damage multiplier for a blow to the head or neck"),
            ("damage.arm", fight.damage.arm, "Damage multiplier for a blow to an arm"),
            ("damage.hand", fight.damage.hand, "Damage multiplier for a blow to a hand"),
            ("damage.leg", fight.damage.leg, "Damage multiplier for a blow to a leg"),
            ("damage.cap", fight.damage.cap, "Most one blow can take, as a share of full health"),
            ("fight.stagger_blow", fight.stagger_blow, "Blow (N·s) that staggers whoever takes it (a heavy always does)"),
            ("fight.stagger_time", fight.stagger_time, "Shortest stagger (s)"),
            ("fight.knockback", fight.knockback, "How far a staggering blow pushes the feet (m/s per N·s)"),
            ("fight.restart", fight.restart, "Seconds after a death before the fight starts over"),
            ("bandit.guard_height", fight.guard_height, "Height above your feet he watches while guarding, where his raised blade goes (m)"),
            ("body.hip_spring", fight.hip_spring, "How quickly your hips and his settle to what the boots need while walking (rad/s)"),
            ("body.landing_crouch", fight.landing_crouch, "Deepest crouch the hips start toward for a boot that has yet to land (m)"),
            ("body.landing_margin", fight.landing_margin, "How much lower than a landing needs the hips go, so a deeper plant finds them ready (m)"),
            ("fight.fallen_follow", fight.fallen_follow, "How tightly the camera follows your head down when you fall (rad/s)"),
            ("fight.fallen_lift", fight.fallen_lift, "How far above your fallen head the view settles (m)"),
            ("fight.fallen_settle", fight.fallen_settle, "Seconds the fallen view takes to rise to that height"),
            ("bandit.walk_speed", fight.walk, "His footwork speed in a fight (m/s)"),
            ("bandit.turn_rate", fight.turn_rate, "How fast he turns to face you (rad/s)"),
            ("bandit.engage", fight.ai.engage, "Distance he likes to fight from (m)"),
            ("bandit.reach", fight.ai.reach, "Distance he strikes from; he steps in to it while winding up (m)"),
            ("bandit.reaction", fight.ai.reaction, "Seconds before he reads your swing"),
            ("bandit.block_chance", fight.ai.block_chance, "Share of your attacks he raises his guard against (0..1)"),
            ("bandit.evade_chance", fight.ai.evade_chance, "Share of your attacks he steps back from (0..1)"),
            ("bandit.telegraph", fight.ai.telegraph, "Seconds his attacks take to wind up"),
            ("bandit.telegraph_spread", fight.ai.telegraph_spread, "How much his wind-up varies either way (s)"),
            ("bandit.press_telegraph", fight.ai.press_telegraph, "His quicker wind-up when you leave an opening (s)"),
            ("bandit.press_chance", fight.ai.press_chance, "How often he punishes an opening (0..1)"),
            ("bandit.heavy_chance", fight.ai.heavy_chance, "Share of his attacks that are overheads (0..1)"),
            ("bandit.thrust_chance", fight.ai.thrust_chance, "Share of his attacks that are thrusts (0..1)"),
            ("bandit.rest_min", fight.ai.rest_min, "Shortest rest between his attacks (s)"),
            ("bandit.rest_max", fight.ai.rest_max, "Longest rest between his attacks (s)"),
            ("bandit.guard_hold", fight.ai.guard_hold, "How long he keeps his guard up after your attack (s)"),
            ("bandit.strafe", fight.ai.strafe, "His sideways drift while circling (share of walk speed)"),
            ("bandit.aggro", fight.ai.aggro, "Beyond this distance he lets you go and waits (m)"),
            ("bandit.waits", bandit_waits, "How far ahead of you he waits when a game starts (m); applies at the next start"),
            ("frame.average", frame_average, "Frame times the game's clock averages, 1 to 32; 1 moves by each frame's own measured time"),
            ("bandit.give_up", fight.ai.give_up, "Once he has taken you on, how far he follows you (along his path) before he gives up (m)"),
            ("bandit.too_close", fight.ai.too_close, "Closer than this he backs off (m)"),
            ("bandit.defend_range", fight.ai.defend_range, "He answers attacks started within this distance (m)"),
            ("bandit.evade_time", fight.ai.evade_time, "How long a step back lasts (s)"),
            ("bandit.heavy_hold", fight.ai.heavy_hold, "How long he holds an overhead past the moment it turns heavy (s)"),
            ("bandit.recover_step", fight.ai.recover_step, "How long he backs off after a strike (s)"),
            ("fight.reel_soft", fight.reel_soft, "Muscle softness above which a staggered fighter is still reeling (0..1.5)"),
            ("bandit.track_hz", fight.track.spine_hz, "How tightly his body follows his moves: spine (Hz)"),
            ("bandit.track_leg_hz", fight.track.leg_hz, "How tightly his body follows his moves: legs (Hz)"),
            ("bandit.track_arm_hz", fight.track.arm_hz, "How tightly his body follows his moves: arms (Hz)"),
            ("bandit.track_root_hz", fight.track.root_hz, "How tightly his body follows his feet (Hz)")
        )
    };
}

impl Tuning {
    pub fn magic(&self) -> kiln_core::magic::MagicTune {
        kiln_core::magic::MagicTune { mass_kg: self.projectile_mass_kg, splash_impulse_ratio: self.splash_impulse_ratio,
            regen_fraction_s: self.regen_fraction_s, regen_delay_ticks: (self.regen_delay_s * 60.0).ceil() as u32 }
    }

    pub fn file_text(&self) -> String {
        let mut s = String::from("# Kiln live tuning. Edit and save while the game runs; changes apply at once.\n\n");
        macro_rules! write {
            ($(($k:expr, $($f:ident).+, $doc:expr)),*) => { $( s += &format!("# {}\n{} = {}\n\n", $doc, $k, self.$($f).+); )* };
        }
        fields!(write);
        s
    }

    /// The entries for keys `text` doesn't mention yet (new settings added since it was written).
    pub fn missing_text(&self, text: &str) -> String {
        let has = |k: &str| text.lines().any(|l| l.split('#').next().unwrap_or("").split('=').next().unwrap_or("").trim() == k);
        let mut s = String::new();
        macro_rules! write {
            ($(($k:expr, $($f:ident).+, $doc:expr)),*) => { $( if !has($k) { s += &format!("# {}\n{} = {}\n\n", $doc, $k, self.$($f).+); } )* };
        }
        fields!(write);
        s
    }

    fn set(&mut self, key: &str, v: f32) -> bool {
        if key.starts_with("magic.") && (!v.is_finite() || v < 0.0 || (key == "magic.projectile_mass_kg" && v == 0.0)) {
            eprintln!("kiln: invalid magic setting {key} = {v}");
            return true;
        }
        if key == "input.jump_attack_lead" && v < 0.0 {
            eprintln!("kiln: {key} must be zero or a positive duration");
            return true;
        }
        if key == "input.swing_dead_zone" && v <= 0.0 {
            eprintln!("kiln: {key} must be a positive motion threshold");
            return true;
        }
        if matches!(key, "swing.windup" | "swing.overhead_hold" | "swing.strike" | "swing.jab_strike" | "swing.thrust_strike" | "swing.heavy_strike" | "swing.recover" | "block.raise_time") && v <= 0.0 {
            eprintln!("kiln: {key} must be a positive duration");
            return true;
        }
        macro_rules! set {
            ($(($k:expr, $($f:ident).+, $doc:expr)),*) => { match key { $( $k => { self.$($f).+ = v; true } )* _ => false } };
        }
        fields!(set)
    }

    pub fn apply_to(&self, t: &mut kiln_core::tune::Tune) {
        use kiln_core::tune::*;
        t[WALK_SPEED] = self.walk_speed;
        t[SPRINT_MULT] = self.sprint_mult;
        t[JUMP_SPEED] = self.jump_speed;
        t[GROUND_FRICTION] = self.ground_friction;
        t[AIR_CONTROL] = self.air_control;
    }
}

pub struct TuneFile {
    pub path: PathBuf,
    stamp: Option<SystemTime>,
    pub value: Tuning,
}

impl TuneFile {
    /// Opens `tune.txt`, writing the defaults if it doesn't exist yet.
    pub fn open(path: &Path) -> TuneFile {
        if !path.exists() {
            let _ = std::fs::write(path, Tuning::default().file_text());
        } else if let Ok(text) = std::fs::read_to_string(path) {
            // Settings added since the file was written are appended with their defaults; the
            // player's own values stay as they are.
            let extra = Tuning::default().missing_text(&text);
            if !extra.is_empty() {
                let sep = if text.ends_with("\n\n") { "" } else if text.ends_with('\n') { "\n" } else { "\n\n" };
                let _ = std::fs::write(path, format!("{text}{sep}{extra}"));
            }
        }
        let mut f = TuneFile { path: path.to_path_buf(), stamp: None, value: Tuning::default() };
        f.poll();
        f
    }

    /// Rereads the file if it changed. Returns true when the values changed.
    pub fn poll(&mut self) -> bool {
        let stamp = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if stamp.is_none() || stamp == self.stamp {
            return false;
        }
        self.stamp = stamp;
        let Ok(text) = std::fs::read_to_string(&self.path) else { return false };
        let mut t = Tuning::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                eprintln!("kiln: tune.txt line {}: expected key = value", n + 1);
                continue;
            };
            match v.trim().parse::<f32>() {
                Ok(x) if x.is_finite() => {
                    if !t.set(k.trim(), x) {
                        eprintln!("kiln: tune.txt line {}: unknown key {}", n + 1, k.trim());
                    }
                }
                _ => eprintln!("kiln: tune.txt line {}: {} is not a number", n + 1, v.trim()),
            }
        }
        self.value = t;
        println!("kiln: tuning reloaded from {}", self.path.display());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Tuning;

    #[test]
    fn magic_tuning_preserves_valid_mass_and_rounds_delay_up() {
        let mut t = Tuning::default();
        t.set("magic.projectile_mass_kg", 1.5);
        t.set("magic.projectile_mass_kg", 0.);
        t.set("magic.projectile_mass_kg", f32::NAN);
        t.set("magic.regen_delay_s", 0.021);
        t.set("magic.regen_fraction_s", -0.5);
        let magic = t.magic();
        assert_eq!(magic.mass_kg, 1.5);
        assert_eq!(magic.regen_delay_ticks, 2);
        assert_eq!(magic.regen_fraction_s, 0.03);
    }

    #[test]
    fn mouse_flick_threshold_and_hold_time_tune_independently() {
        let mut tuning = Tuning::default();
        assert!(tuning.set("swing.overhead_hold", 0.31));
        assert!(tuning.set("input.swing_dead_zone", 14.0));
        assert!(tuning.set("input.swing_dead_zone", -1.0));
        assert!(tuning.set("swing.overhead_hold", 0.0));
        assert_eq!(tuning.swing.heavy_after, 0.31);
        assert_eq!(tuning.swing_dead_zone, 14.0);
        assert!(tuning.file_text().contains("input.swing_dead_zone = 14"));
    }
}
