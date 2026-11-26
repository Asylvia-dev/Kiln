//! Play matching first- and third-person one-handed animations from the Skyrim install.
//! The clips supply bone-local transforms. The player rig grounds the legs and equips
//! its fitted socket on the sampled hand before it gives the physical sword a target.
use crate::body::Skeleton;
use glam::{Mat4, Quat, Vec3};
use kiln_core::swing::{Dir, Footwork, Phase, Swing};
use kiln_formats::{bsa::Archives, hkx};

#[path = "spell_arms.rs"]
mod spell_arms;
pub use spell_arms::HandPose;
pub(super) use spell_arms::SpellArms;
pub(super) use spell_arms::palm_normal;

const SKELETON: &str = r"meshes\actors\character\character assets\skeleton.hkx";
const FP_SKELETON: &str = r"meshes\actors\character\_1stperson\characterassets\skeletonfirst.hkx";
const FP_CLIPS: &str = r"meshes\actors\character\_1stperson\animations";
const CLIP_DIR: &str = r"meshes\actors\character\animations";

#[derive(Clone, Copy)]
pub(crate) struct Joint {
    scale: Vec3,
    rotation: Quat,
    translation: Vec3,
}

impl Joint {
    pub(crate) fn from_matrix(matrix: Mat4) -> Self {
        let (scale, rotation, translation) = matrix.to_scale_rotation_translation();
        Self { scale, rotation: rotation.normalize(), translation }
    }

    pub(crate) fn matrix(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }

    pub(crate) fn between(self, next: Self, t: f32) -> Self {
        Self {
            scale: self.scale.lerp(next.scale, t),
            rotation: self.rotation.slerp(next.rotation, t),
            translation: self.translation.lerp(next.translation, t),
        }
    }
}

fn matrix(v: hkx::Transform) -> Mat4 {
    Mat4::from_scale_rotation_translation(
        v.scale.into(),
        Quat::from_array(v.rotation).normalize(),
        v.translation.into(),
    )
}

fn read(archives: &Archives, path: &str) -> Result<Vec<u8>, String> {
    archives.read(path).map_err(|err| format!("{path}: {err}"))?.ok_or_else(|| format!("missing {path}"))
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Idle,
    Block,
    Forehand,
    Backhand,
    StepLeft,
    StepRight,
    Jab,
    Advance,
    Overhead,
    DownCut,
    DownReturn,
    RisingForehand,
    RisingBackhand,
}

impl Action {
    fn attack(swing: &Swing) -> Self {
        match swing.dir {
            Dir::Thrust if swing.opener_footwork() == Some(Footwork::Advance) => Self::Advance,
            Dir::Thrust => Self::Jab,
            Dir::Cut(0.0, _) if swing.heavy() => Self::Overhead,
            Dir::Cut(0.0, _) if swing.downcut_from_left() => Self::DownReturn,
            Dir::Cut(right, up) if up < -0.7 => {
                if right > 0.0 { Self::DownReturn } else { Self::DownCut }
            }
            Dir::Cut(right, _) if swing.landing_return() => {
                if right < 0.0 { Self::RisingForehand } else { Self::RisingBackhand }
            }
            Dir::Cut(right, _) => match swing.opener_footwork() {
                Some(Footwork::Left) if right < 0.0 => Self::StepLeft,
                Some(Footwork::Right) if right > 0.0 => Self::StepRight,
                _ if right < 0.0 => Self::Forehand,
                _ => Self::Backhand,
            },
        }
    }

    // Fraction of the source take at the chamber and end of the playable stroke.
    fn window(self) -> (f32, f32) {
        match self {
            Self::StepLeft | Self::StepRight => (10.0 / 38.0, 19.0 / 38.0),
            Self::Jab => (10.0 / 32.0, 14.0 / 32.0),
            Self::Advance => (9.0 / 32.0, 15.0 / 32.0),
            // Keep the chamber high enough to read in both cameras. Past frame
            // 20 the original viewmodel draws the hilt down into a full body's coat.
            Self::Overhead => (16.25 / 41.0, 19.75 / 41.0),
            // Start with the hand raised beside the head. The earlier frames in
            // the backhand fold the point behind the camera. Both cuts cross the
            // sightline on frames 13–14 and finish low on the far side.
            Self::DownCut => (11.0 / 44.0, 18.0 / 44.0),
            Self::DownReturn => (12.0 / 44.0, 18.8 / 44.0),
            Self::RisingForehand | Self::RisingBackhand => (0.0, 12.0 / 14.0),
            _ => (8.0 / 44.0, 17.0 / 44.0),
        }
    }

    fn attacking(self) -> bool {
        !matches!(self, Self::Idle | Self::Block)
    }

    fn aim_weights(self) -> (f32, f32) {
        match self {
            Self::Jab | Self::Advance => (1.0, 0.0),
            Self::Overhead | Self::DownCut | Self::DownReturn => (0.0, 1.0),
            _ => (0.0, 0.0),
        }
    }

    fn diagonal(self) -> bool {
        matches!(self, Self::DownCut | Self::DownReturn)
    }
}

pub(crate) struct Clip {
    // Frame-major, in NIF bone order, already retargeted at load.
    frames: Vec<Vec<Joint>>,
    pub(crate) duration: f32,
}

impl Clip {
    fn load(
        archives: &Archives,
        name: &str,
        bind: &[Joint],
        mapping: &[Option<(usize, Mat4)>],
    ) -> Result<Self, String> {
        let path = format!(r"{CLIP_DIR}\{name}.hkx");
        let animation = hkx::animation(&read(archives, &path)?).map_err(|e| format!("{path}: {e}"))?;
        if animation.frames.len() < 2 || animation.duration <= 0.0 {
            return Err(format!("{path}: no playable frames"));
        }
        let targets = animation
            .bone_indices
            .iter()
            .map(|&i| {
                mapping.get(i).copied().ok_or_else(|| format!("{path}: bone index {i} outside skeleton"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut frames = Vec::with_capacity(animation.frames.len());
        for native in animation.frames {
            let mut pose = bind.to_vec();
            for (&track, target) in native.iter().zip(&targets) {
                if let Some((nif, correction)) = *target {
                    pose[nif] = Joint::from_matrix(correction * matrix(track));
                }
            }
            frames.push(pose);
        }
        Ok(Self { frames, duration: animation.duration })
    }

    pub(crate) fn sample(&self, fraction: f32, out: &mut [Joint]) {
        let last = self.frames.len() - 1;
        let frame = fraction.clamp(0.0, 1.0) * last as f32;
        let (a, b) = (&self.frames[frame as usize], &self.frames[(frame as usize + 1).min(last)]);
        for ((joint, &a), &b) in out.iter_mut().zip(a).zip(b) {
            *joint = a.between(b, frame.fract());
        }
    }
}

// The first-person skeleton has a camera parent hierarchy and shorter forearms.
// Retarget orientations in character space; keep the actual player's limb lengths.
struct UpperBody<'a> {
    source: hkx::Skeleton,
    nif: &'a Skeleton,
    // For each upper-body NIF joint: source bone and bind-space axis correction.
    bones: Vec<Option<(usize, Quat)>>,
    com: usize,
    spine: usize,
    neck: usize,
    sword_arm: Vec<bool>,
    shoulder: usize,
    hand: usize,
    source_weapon: usize,
    source_camera: usize,
    source_spine: usize,
    fitted: Quat,
}

fn compose(parents: &[Option<usize>], local: &[Mat4]) -> Vec<Mat4> {
    let mut world = Vec::with_capacity(local.len());
    for (i, &m) in local.iter().enumerate() {
        world.push(parents[i].map_or(m, |p| world[p] * m));
    }
    world
}

fn rotation(m: Mat4) -> Quat {
    Joint::from_matrix(m).rotation
}

impl<'a> UpperBody<'a> {
    fn load(archives: &Archives, nif: &'a Skeleton, fitted: Mat4) -> Result<Self, String> {
        let source = hkx::skeleton(&read(archives, FP_SKELETON)?)?;
        let rest: Vec<_> = source.reference.iter().copied().map(matrix).collect();
        let source_world = compose(&source.parents, &rest);
        let target_world = nif.world(&nif.bind_local);
        let find = |name: &str| nif.find(name).ok_or_else(|| format!("missing NIF joint {name}"));
        let native = |name: &str| {
            source
                .names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
                .ok_or_else(|| format!("missing first-person joint {name}"))
        };
        let spine = find("NPC Spine [Spn0]")?;
        let neck = find("NPC Neck [Neck]")?;
        let arm = find("NPC R UpperArm [RUar]")?;
        let mut upper = vec![false; nif.names.len()];
        let mut sword_arm = upper.clone();
        let mut bones = vec![None; nif.names.len()];
        for (i, name) in nif.names.iter().enumerate() {
            upper[i] = i != neck && (i == spine || nif.parent[i].is_some_and(|p| upper[p]));
            sword_arm[i] = i == arm || nif.parent[i].is_some_and(|p| sword_arm[p]);
            if upper[i] {
                if let Ok(j) = native(name) {
                    bones[i] = Some((j, rotation(source_world[j]).inverse() * rotation(target_world[i])));
                }
            }
        }
        Ok(Self {
            com: find("NPC COM [COM ]")?,
            spine,
            neck,
            sword_arm,
            shoulder: arm,
            hand: find("NPC R Hand [RHnd]")?,
            source_camera: native("Camera1st [Cam1]")?,
            source_weapon: native("Weapon")?,
            source_spine: native("NPC Spine [Spn0]")?,
            source,
            bones,
            nif,
            fitted: rotation(fitted),
        })
    }

    /// Turn out of the low finish of the downcut, then follow the other standing
    /// cut through extension. Turning the whole arm at the shoulder keeps the
    /// elbow and the edge on the same rising plane in both cameras.
    fn rising_return(&self, down: &Clip, side: &Clip, forehand: bool) -> Clip {
        let (outgoing, entry, exit, angle) = if forehand {
            (Action::DownReturn, 10.25, 15.5, 35.0_f32)
        } else {
            (Action::DownCut, 10.5, 16.0, -35.0_f32)
        };
        let low = outgoing.window().1 * 44.0;
        let parent = self.nif.parent[self.shoulder].unwrap();
        let tilt = Quat::from_rotation_y(angle.to_radians());
        let mut turn = down.frames[0].clone();
        let mut stroke = side.frames[0].clone();
        let mut frames = Vec::with_capacity(15);
        // Twelve intervals cover the strike. Two more carry the edge into recovery.
        for i in 0..=14 {
            let u = i as f32 / 12.0;
            down.sample((low - 5.0 * u) / 44.0, &mut turn);
            side.sample((entry + (exit - entry) * u) / 44.0, &mut stroke);
            let local: Vec<_> = stroke.iter().map(|j| j.matrix()).collect();
            let basis = rotation(self.nif.world(&local)[parent]);
            stroke[self.shoulder].rotation = basis.inverse() * tilt * basis * stroke[self.shoulder].rotation;
            let t = u.min(1.0);
            let blend = t * t * (3.0 - 2.0 * t);
            for (joint, &to) in turn.iter_mut().zip(&stroke) {
                *joint = joint.between(to, blend);
            }
            frames.push(turn.clone());
        }
        Clip { frames, duration: side.duration * (exit - entry) / 44.0 * 14.0 / 12.0 }
    }

    fn combine(&self, archives: &Archives, name: &str, lower: Clip, action: Action) -> Result<Clip, String> {
        let path = format!(r"{FP_CLIPS}\{name}.hkx");
        let upper = hkx::animation(&read(archives, &path)?).map_err(|e| format!("{path}: {e}"))?;
        if upper.duration <= 0.0
            || upper.frames.len() < 2
            || upper.bone_indices.iter().any(|&i| i >= self.source.names.len())
        {
            return Err(format!("{path}: invalid first-person tracks"));
        }
        let rest: Vec<_> = self.source.reference.iter().copied().map(matrix).collect();
        let last = (upper.frames.len() - 1) as f32;
        let mut frames = Vec::with_capacity(upper.frames.len());
        let mut pose = lower.frames[0].clone();
        for (frame, tracks) in upper.frames.iter().enumerate() {
            let f = frame as f32 / last;
            let (start, end) = action.window();
            // Align the plant and release in the separately authored first/third takes.
            let (plant, release) = match action {
                Action::Overhead => (16.0 / 41.0, 21.0 / 41.0),
                _ => (12.0 / 39.0, 18.0 / 39.0),
            };
            let lower_time = if !action.attacking() || action == Action::Jab {
                f
            } else if f < start {
                f / start * plant
            } else if f < end {
                plant + (release - plant) * (f - start) / (end - start)
            } else {
                release + (1.0 - release) * (f - end) / (1.0 - end)
            };
            lower.sample(lower_time, &mut pose);
            let mut local = rest.clone();
            for (&bone, &track) in upper.bone_indices.iter().zip(tracks) {
                local[bone] = matrix(track);
            }
            let source = compose(&self.source.parents, &local);
            let mut world = self.nif.world(&pose.iter().map(|j| j.matrix()).collect::<Vec<_>>());
            // The game eye is lower than Skyrim's view rig. Share the belt position between
            // the planted stance and the view rig so the spine stays attached in either view.
            let camera = source[self.source_camera].w_axis.truncate();
            let aimed_waist = source[self.source_spine].w_axis.truncate() - camera
                + Vec3::Z * (crate::EYE / kiln_formats::UNIT_M);
            let com_parent = self.nif.parent[self.com].map_or(Mat4::IDENTITY, |i| world[i]);
            let shift = aimed_waist - world[self.spine].w_axis.truncate();
            pose[self.com].translation += com_parent.inverse().transform_vector3(shift) * 0.72;
            world[self.com] = com_parent * pose[self.com].matrix();
            // The head is outside Skyrim's viewmodel and has no usable first-person pose.
            // Counter the new parent basis at the neck while retaining the third-person gaze.
            let neck_world = rotation(world[self.neck]);
            // Kiln shows these same arms in both cameras over a grounded combat stance.
            let raise = Quat::from_rotation_x(match action {
                Action::Idle => 8.0_f32.to_radians(),
                _ => 0.0,
            });
            for (i, bone) in self.bones.iter().enumerate() {
                let parent = self.nif.parent[i].map_or(Mat4::IDENTITY, |p| world[p]);
                if i == self.neck {
                    pose[i].rotation = rotation(parent).inverse() * neck_world;
                } else if let Some((j, align)) = *bone {
                    let goal = if i == self.hand {
                        rotation(source[self.source_weapon]) * self.fitted.inverse()
                    } else {
                        rotation(source[j]) * align
                    };
                    let goal = if self.sword_arm[i] { raise * goal } else { goal };
                    pose[i].rotation = rotation(parent).inverse() * goal;
                    if i != self.spine {
                        pose[i].translation = self.nif.bind_local[i].w_axis.truncate()
                            + local[j].w_axis.truncate()
                            - rest[j].w_axis.truncate();
                    }
                }
                world[i] = parent * pose[i].matrix();
            }
            frames.push(pose.clone());
        }
        let mut clip = Clip { frames, duration: upper.duration };
        if action == Action::Block {
            // Brace around an authored guard frame. Keep breathing in the shoulders
            // and hands without opening a chest-height gap halfway around the loop.
            let mut braced = clip.frames[0].clone();
            clip.sample(0.9 / clip.duration, &mut braced);
            for frame in &mut clip.frames {
                for (joint, anchor) in frame.iter_mut().zip(&braced) {
                    *joint = anchor.between(*joint, 0.25);
                }
            }
        }
        Ok(clip)
    }
}

pub struct CombatMotion {
    pub(super) hands: Option<SpellArms>,
    clips: [Option<Clip>; 13],
    flight_legs: Vec<(usize, Quat)>,
    current: Action,
    posed: Vec<Joint>,
    previous: Vec<Joint>,
    transition: f32,
    transition_length: f32,
    weight: f32,
    clock: f32,
    initialized: bool,
    native: bool,
    committed: bool,
    last_phase: Phase,
    // How far into the rising cut to enter after a high physical catch.
    return_entry: f32,
    aim: (f32, f32),
    previous_aim: (f32, f32),
    fraction: f32,
}

pub(crate) struct ClipRig {
    bind: Vec<Joint>,
    mapping: Vec<Option<(usize, Mat4)>>,
}

impl ClipRig {
    pub(crate) fn load(archives: &Archives, nif: &Skeleton) -> Result<Self, String> {
        let source = hkx::skeleton(&read(archives, SKELETON)?).map_err(|e| format!("{SKELETON}: {e}"))?;
        let bind: Vec<_> = nif.bind_local.iter().copied().map(Joint::from_matrix).collect();
        let mapping: Vec<_> = source
            .names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let j = nif.find(name)?;
                // Character-controller translation and yaw own the root. Keep the full COM,
                // pelvis and spine tracks: they contain the lean and rotation of each stroke.
                let p = source.parents[i]?;
                let parent = nif.parent[j]?;
                if !nif.names[parent].eq_ignore_ascii_case(&source.names[p]) {
                    return None;
                }
                Some((j, nif.bind_local[j] * matrix(source.reference[i]).inverse()))
            })
            .collect();
        for bone in ["NPC COM [COM ]", "NPC Spine2 [Spn2]", "NPC R Hand [RHnd]", "Weapon"] {
            let i = source.names.iter().position(|n| n.eq_ignore_ascii_case(bone));
            if i.and_then(|i| mapping[i]).is_none() {
                return Err(format!("incompatible character skeleton at {bone}"));
            }
        }
        Ok(Self { bind, mapping })
    }

    pub(crate) fn clip(&self, archives: &Archives, name: &str) -> Result<Clip, String> {
        Clip::load(archives, name, &self.bind, &self.mapping)
    }
}

impl CombatMotion {
    pub fn load(archives: &Archives, nif: &Skeleton, fitted_socket: Mat4) -> Result<Self, String> {
        let rig = ClipRig::load(archives, nif)?;
        // Skyrim names standing cuts for the side they start on. The strafe clips
        // include their own shoulder/torso motion, with opposite travel on A and D.
        let upper = UpperBody::load(archives, nif, fitted_socket)?;
        let load = |first, third, action| {
            upper.combine(archives, first, rig.clip(archives, third)?, action)
        };
        let optional = |first, third, action| {
            load(first, third, action).map_err(|e| {
                eprintln!("kiln: {first}/{third} unavailable; using the procedural attack ({e})");
            }).ok()
        };
        // The install contains a dedicated first-person stab but no third-person
        // copy. Give it a planted stance for the short jab and a forward step for
        // the longer thrust. The overhead uses both takes of the standing power attack.
        let mut clips = [
            Some(load("1hm_idle", "1hm_idle", Action::Idle)?),
            Some(load("1hm_blockidle", "1hm_blockidle", Action::Block)?),
            Some(load("1hm_attackright", "1hm_attackright", Action::Forehand)?),
            Some(load("1hm_attackleft", "1hm_attackleft", Action::Backhand)?),
            Some(load("1hm_walkleftattackright", "1hm_walkleftattackright", Action::StepLeft)?),
            Some(load("1hm_walkrightattackleft", "1hm_walkrightattackleft", Action::StepRight)?),
            optional("1hm_attackstab", "1hm_idle", Action::Jab),
            optional("1hm_attackstab", "1hm_walkfwdattackright", Action::Advance),
            optional("1hm_attackpower", "1hm_attackpower", Action::Overhead),
            // Skyrim supplies the diagonals on the view rig. Its planted forehand
            // and backhand provide matching hip rotation on the equipped body.
            optional("1hm_attackrightdiagonal", "1hm_attackright", Action::DownCut),
            optional("1hm_attacklefttdiagonal", "1hm_attackleft", Action::DownReturn),
            None,
            None,
        ];
        for (outgoing, side, rising) in [
            (Action::DownCut, Action::Backhand, Action::RisingBackhand),
            (Action::DownReturn, Action::Forehand, Action::RisingForehand),
        ] {
            clips[rising as usize] = clips[outgoing as usize].as_ref().map(|down| {
                upper.rising_return(down, clips[side as usize].as_ref().unwrap(), side == Action::Forehand)
            });
        }
        // The fall loop holds a split-legged pose. Take its six leg rotations.
        // The controller supplies the height and the combat clip supplies the torso.
        let flight = rig.clip(archives, "mt_jumpfall");
        let hands = SpellArms::load(archives, &upper, &rig.bind)
            .map_err(|e| eprintln!("kiln: installed spell poses unavailable ({e})")).ok();
        let mut player = Self::new(clips, rig.bind);
        player.hands = hands;
        match flight {
            Ok(clip) => {
                for name in ["NPC L Thigh [LThg]", "NPC L Calf [LClf]", "NPC L Foot [Lft ]",
                             "NPC R Thigh [RThg]", "NPC R Calf [RClf]", "NPC R Foot [Rft ]"] {
                    if let Some(i) = nif.find(name) {
                        player.flight_legs.push((i, clip.frames[0][i].rotation));
                    }
                }
            }
            Err(e) => eprintln!("kiln: airborne leg pose unavailable ({e})"),
        }
        Ok(player)
    }

    fn new(clips: [Option<Clip>; 13], bind: Vec<Joint>) -> Self {
        Self {
            hands: None,
            clips,
            flight_legs: Vec::new(),
            current: Action::Idle,
            previous: bind.clone(),
            posed: bind,
            transition: 0.0,
            transition_length: 0.0,
            weight: 1.0,
            clock: 0.0,
            initialized: false,
            native: true,
            committed: false,
            last_phase: Phase::Guard,
            return_entry: 0.0,
            aim: (0.0, 0.0),
            previous_aim: (0.0, 0.0),
            fraction: 0.0,
        }
    }

    pub fn pose_flight_legs(&self, local: &mut [Mat4], weight: f32) {
        for &(bone, target) in &self.flight_legs {
            let (scale, rotation, translation) = local[bone].to_scale_rotation_translation();
            local[bone] = Mat4::from_scale_rotation_translation(scale, rotation.slerp(target, weight), translation);
        }
    }

    pub fn reset(&mut self) {
        self.initialized = false;
        self.native = true;
        self.committed = false;
        self.last_phase = Phase::Guard;
        self.return_entry = 0.0;
        self.aim = (0.0, 0.0);
        self.previous_aim = self.aim;
        self.fraction = 0.0;
        self.clock = 0.0;
        self.current = Action::Idle;
    }

    /// Contributions of the pointed stroke and the overhead after pose blending.
    pub fn aim_weights(&self) -> (f32, f32) {
        (self.aim.0 * self.weight, self.aim.1 * self.weight)
    }

    fn clip(&self, action: Action) -> &Clip {
        self.clips[action as usize].as_ref().expect("selected an unloaded combat clip")
    }

    /// Write one pose in NIF local space and return its contribution to the socket.
    pub fn sample(&mut self, swing: &Swing, dt: f32, out: &mut [Mat4]) -> f32 {
        let dt = dt.max(0.0);
        let t = swing.phase_elapsed();
        let tune = &swing.tune;
        let recovery = swing.recovery_duration();
        let phase = |duration: f32| (t / duration.max(0.001)).clamp(0.0, 1.0);
        let idle_duration = self.clip(Action::Idle).duration;
        self.clock = (self.clock + dt) % idle_duration;
        let idle = self.clock / idle_duration;
        let active = Action::attack(swing);
        let available = self.clips[active as usize].is_some();
        if swing.phase != Phase::Recover {
            self.committed = swing.striking() && available;
        }
        let new_windup = matches!(swing.phase, Phase::Windup { .. }) && self.last_phase != swing.phase;
        if new_windup {
            self.return_entry = if self.last_phase == Phase::Rebound && swing.landing_return() {
                // A head-height catch leaves the physical blade high in front. Join
                // the return closer to its crossing instead of drawing to the low hip.
                let at = swing.phase_origin();
                let tip_height = at.grip.z + crate::sword::SwordTune::default().blade_to * at.q.rotate(kiln_core::m::V3::Z).z;
                0.65 * ((tip_height + 0.24) / 0.60).clamp(0.0, 1.0)
            } else { 0.0 };
        }
        let (mut chamber, finish) = active.window();
        let entry = if swing.landing_return() { self.return_entry } else { 0.0 };
        chamber += (finish - chamber) * entry;
        let (action, fraction, use_native, blend) = match swing.phase {
            Phase::Windup { heavy } if available => {
                let windup = swing.windup_duration(heavy);
                let u = phase(windup);
                // The vanilla overhead swings deeply behind the camera while loading.
                // Blend up to the high hand immediately before its forward release and
                // hold that pose for as long as the button stays down.
                let fraction = if heavy || entry > 0.0 { chamber }
                    else if active.diagonal() { chamber - (1.0 - u) * 0.22 / 44.0 }
                    else { chamber * (0.65 + 0.35 * u) };
                // Carry the change of plane through the first part of the return
                // while the solver unloads the caught blade.
                (active, fraction, true, windup + entry * 0.09)
            }
            Phase::Strike { heavy } if available => {
                let u = phase(swing.strike_duration(heavy));
                // The stab's early source frames draw the point back. Bring it
                // through that section quickly, then settle into full extension.
                let u = if matches!(active, Action::Jab | Action::Advance) {
                    1.0 - (1.0 - u).powf(2.6)
                } else { u };
                (active, chamber + u * (finish - chamber), true, 0.05)
            }
            Phase::Recover if self.committed && self.current.attacking() && phase(recovery) < 0.18 => {
                // The short jab ends before the full lunge. Retract it from its own
                // finish; sampling forward here would extend it a second time.
                let last = (self.clip(self.current).frames.len() - 1) as f32;
                let frames = match self.current {
                    Action::Jab => -0.5,
                    Action::Advance => 0.5,
                    Action::Overhead => 0.12,
                    Action::DownCut | Action::DownReturn => 0.40,
                    _ => 2.0,
                };
                let tail = phase(recovery) / 0.18 * frames / last;
                (self.current, self.current.window().1 + tail, true, recovery)
            }
            Phase::Recover if self.current.attacking() => (Action::Idle, idle, true, 0.82 * recovery),
            Phase::Prepare if self.current.attacking() => (self.current, self.fraction, true, 0.0),
            Phase::Block => {
                let length = self.clip(Action::Block).duration;
                (Action::Block, (t % length) / length, true, tune.block_time)
            }
            Phase::Windup { .. } | Phase::Strike { .. } => (Action::Idle, idle, false, 0.09),
            Phase::Recover | Phase::Rebound if !self.native => (Action::Idle, idle, false, recovery),
            Phase::Rebound => (Action::Idle, idle, true, recovery),
            Phase::LowerBlock => (Action::Idle, idle, true, tune.block_time),
            _ => (Action::Idle, idle, true, 0.12),
        };
        self.last_phase = swing.phase;
        if self.current != action || new_windup {
            self.previous.copy_from_slice(&self.posed);
            self.current = action;
            self.previous_aim = self.aim;
            self.transition = 0.0;
            self.transition_length = blend;
        }
        self.fraction = fraction;
        self.clips[action as usize].as_ref().unwrap().sample(fraction, &mut self.posed);
        self.aim = action.aim_weights();
        self.transition += dt;
        if self.initialized && self.transition < self.transition_length {
            let u = self.transition / self.transition_length;
            let smooth = u * u * (3.0 - 2.0 * u);
            // Spread the lift into the high chamber across the whole windup.
            // Concentrating it in the middle can jerk the elbow on a linked cut.
            let amount = if active.diagonal() && matches!(swing.phase, Phase::Windup { .. }) {
                0.5 * (smooth + u)
            } else { smooth };
            self.aim.0 = self.previous_aim.0 + (self.aim.0 - self.previous_aim.0) * amount;
            self.aim.1 = self.previous_aim.1 + (self.aim.1 - self.previous_aim.1) * amount;
            for (joint, &start) in self.posed.iter_mut().zip(&self.previous) {
                *joint = start.between(*joint, amount);
            }
        }
        self.native = use_native;
        let target_weight = if use_native { 1.0 } else { 0.0 };
        if self.initialized {
            self.weight += (target_weight - self.weight).clamp(-dt / 0.10, dt / 0.10);
        } else {
            self.weight = target_weight;
            self.transition = self.transition_length;
            self.initialized = true;
        }
        for (local, joint) in out.iter_mut().zip(&self.posed) {
            *local = joint.matrix();
        }
        self.weight
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::swing::{guard, CutSide};

    fn test_player(missing: Option<Action>) -> CombatMotion {
        let bind = Joint::from_matrix(Mat4::IDENTITY);
        let clips = std::array::from_fn(|i| {
            let end = if i == Action::Idle as usize { bind } else { Joint { translation: Vec3::X, ..bind } };
            (missing.map(|a| a as usize) != Some(i)).then(|| Clip {
                frames: vec![vec![bind], vec![end]], duration: 1.0,
            })
        });
        CombatMotion::new(clips, vec![bind])
    }

    #[test]
    fn light_downcut_plays_the_diagonal_at_its_authored_cadence_and_recovers_from_its_own_finish() {
        let mut player = test_player(None);
        let mut swing = Swing::new();
        let mut out = [Mat4::IDENTITY];
        let dt = 1.0 / 60.0;
        let (chamber, finish) = Action::DownCut.window();
        for side in [Action::DownCut, Action::DownReturn] {
            let (high, low) = side.window();
            assert!((low - high) * 44.0 >= 6.5);
        }
        player.sample(&swing, 0.0, &mut out);
        swing.primary_with_flick(guard(), Footwork::Advance, Some(CutSide::Down));
        swing.release_primary();
        let mut strike_samples = Vec::new();
        for _ in 0..45 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
            if swing.striking() {
                assert!(!swing.heavy() && player.current == Action::DownCut);
                strike_samples.push(out[0].w_axis.x);
            } else if swing.phase == Phase::Recover {
                // The synthetic take moves one unit from start to end. At release
                // this measures the source fraction on the actual playback path.
                assert!((out[0].w_axis.x - finish).abs() < 1e-5);
                break;
            }
        }
        assert!(strike_samples.len() > 3);
        assert!((strike_samples[0] - chamber).abs() < 1e-5);
        assert!(strike_samples.windows(2).all(|w| w[1] > w[0]));
        assert!(strike_samples[strike_samples.len() / 2] > chamber + 0.40 * (finish - chamber));
    }

    #[test]
    fn missing_diagonal_take_keeps_the_light_downcut_playable_and_side_clips_available() {
        let mut player = test_player(Some(Action::DownCut));
        let mut swing = Swing::new();
        let mut out = [Mat4::IDENTITY];
        let dt = 1.0 / 60.0;
        player.sample(&swing, 0.0, &mut out);
        swing.primary_from(guard(), Footwork::Airborne);
        swing.release_primary();
        for _ in 0..12 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        assert!(swing.striking() && !swing.heavy());
        assert_eq!(player.weight, 0.0);
        assert_eq!(player.aim_weights(), (0.0, 0.0));
        for _ in 0..45 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        swing.primary_with_flick(guard(), Footwork::Standing, Some(CutSide::Right));
        swing.release_primary();
        for _ in 0..10 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        assert!(swing.striking() && player.current == Action::Backhand);
        assert_eq!(player.weight, 1.0);
    }

    #[test]
    fn charged_overhead_holds_its_pose_then_rebounds_smoothly_from_contact() {
        let mut player = test_player(None);
        let mut swing = Swing::new();
        let mut out = [Mat4::IDENTITY];
        let dt = 1.0 / 60.0;
        player.sample(&swing, 0.0, &mut out);
        swing.primary_press(guard());
        for _ in 0..45 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        let chamber = out;
        assert_eq!(player.aim_weights(), (0.0, 1.0));
        for _ in 0..180 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
            assert_eq!(out, chamber);
        }
        swing.release_primary();
        swing.tick(dt);
        player.sample(&swing, dt, &mut out);
        assert_eq!(out, chamber);
        for _ in 0..3 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        assert!(out[0].w_axis.x > chamber[0].w_axis.x);
        swing.hit_scenery(guard());
        player.sample(&swing, dt, &mut out);
        assert!(player.aim_weights().1 > 0.0 && player.aim_weights().1 < 1.0);
        for _ in 0..56 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        assert_eq!(player.aim_weights(), (0.0, 0.0));
    }

    #[test]
    fn missing_stab_falls_back_without_disabling_loaded_actions() {
        let mut player = test_player(Some(Action::Jab));
        let mut swing = Swing::new();
        let dt = 1.0 / 60.0;
        let mut out = [Mat4::IDENTITY];
        player.sample(&swing, 0.0, &mut out);
        swing.thrust_press(guard());
        for _ in 0..11 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        assert!(swing.striking());
        assert_eq!(player.aim_weights(), (0.0, 0.0));
        assert_eq!(player.weight, 0.0);
        for _ in 0..40 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        swing.primary_from(guard(), Footwork::Advance);
        swing.release_primary();
        for _ in 0..10 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        assert!(swing.striking());
        assert_eq!(player.aim_weights(), (1.0, 0.0));
    }

    #[test]
    fn cancelling_a_chamber_returns_from_the_current_pose() {
        let mut player = test_player(None);
        let mut swing = Swing::new();
        let mut out = [Mat4::IDENTITY];
        let dt = 1.0 / 60.0;
        player.sample(&swing, 0.0, &mut out);
        swing.primary_press(guard());
        swing.release_primary();
        for _ in 0..4 {
            swing.tick(dt);
            player.sample(&swing, dt, &mut out);
        }
        assert_eq!(swing.phase, Phase::Windup { heavy: false });
        let chamber = out[0].w_axis.x;
        assert!(chamber > 0.0);
        swing.cancel_input(guard());
        assert_eq!(swing.phase, Phase::Recover);
        player.sample(&swing, dt, &mut out);
        assert!(out[0].w_axis.x <= chamber, "cancel must not sample the strike's follow-through");
    }
}
