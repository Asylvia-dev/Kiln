//! Independent one-handed takes on the same body seen by both cameras. Each take keeps
//! its clavicle orientation in character space and its descendants in parent space.
use super::{compose, matrix, read, rotation, Clip, Joint, Skeleton, UpperBody, FP_CLIPS};
use glam::{Mat4, Quat, Vec3};
use kiln_formats::{bsa::Archives, hkx};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HandPose {
    Empty,
    Sword,
    SpellIdle,
    SpellCharge(f32),
    /// Zero is the instant the missile leaves the extended palm. One finishes recovery.
    SpellRelease(f32),
}

struct Arm {
    joints: Vec<usize>,
    shoulder: usize,
    wrist: usize,
    wrist_slot: usize,
    wrist_parents: Vec<usize>,
    fingers: [usize; 2],
    idle: Clip,
    charge: Clip,
    ready: Clip,
    release: Clip,
    launch: f32,
    prev: Vec<Joint>,
    current: Vec<Joint>,
    active: bool,
    clock: f32,
}

pub(crate) struct SpellArms {
    arms: [Arm; 2],
}

impl SpellArms {
    pub(super) fn load(
        archives: &Archives, upper: &UpperBody<'_>, bind: &[Joint],
    ) -> Result<Self, String> {
        let nif = upper.nif;
        let rest: Vec<_> = upper.source.reference.iter().copied().map(matrix).collect();
        let load = |side: &str, prefix: &str| -> Result<Arm, String> {
            let find = |bone: &str, short: &str| {
                let name = format!("NPC {side} {bone} [{side}{short}]");
                nif.find(&name).ok_or_else(|| format!("missing spell joint {name}"))
            };
            let clavicle = find("Clavicle", "Clv")?;
            let mut masked = vec![false; bind.len()];
            let joints: Vec<_> = (0..bind.len()).filter(|&i| {
                masked[i] = i == clavicle || nif.parent[i].is_some_and(|p| masked[p]);
                masked[i]
            }).collect();
            // Exclude the shoulders, hips and feet of the *other* hand's take.
            // The clavicle attaches at the live torso; only its orientation is absolute.
            let clip = |action: &str| -> Result<Clip, String> {
                let path = format!(r"{FP_CLIPS}\{prefix}_{action}.hkx");
                let source = hkx::animation(&read(archives, &path)?).map_err(|e| format!("{path}: {e}"))?;
                if source.frames.len() < 2 || source.duration <= 0.
                    || source.bone_indices.iter().any(|&i| i >= rest.len()) {
                    return Err(format!("{path}: invalid spell tracks"));
                }
                let frames = source.frames.iter().map(|tracks| {
                    let mut local = rest.clone();
                    for (&i, &track) in source.bone_indices.iter().zip(tracks) { local[i] = matrix(track); }
                    let take = compose(&upper.source.parents, &local);
                    let mut body = vec![Quat::IDENTITY; bind.len()];
                    joints.iter().map(|&i| {
                        let mut joint = bind[i];
                        let parent = body[nif.parent[i].unwrap()];
                        if let Some((j, align)) = upper.bones[i] {
                            body[i] = rotation(take[j]) * align;
                            joint.rotation = parent.inverse() * body[i];
                        } else {
                            body[i] = parent * joint.rotation;
                        }
                        joint
                    }).collect()
                }).collect();
                Ok(Clip { frames, duration: source.duration })
            };
            let idle = clip("idle")?;
            let current = idle.frames[0].clone();
            let wrist = find("Hand", "Hnd")?;
            let wrist_slot = joints.iter().position(|&j| j == wrist).ok_or("hand outside spell arm")?;
            let mut wrist_parents = Vec::new();
            let mut parent = nif.parent[wrist];
            while let Some(slot) = parent.and_then(|p| joints.iter().position(|&j| j == p)) {
                wrist_parents.push(slot);
                parent = nif.parent[joints[slot]];
            }
            wrist_parents.reverse();
            let mut arm = Arm {
                shoulder: find("UpperArm", "Uar")?, wrist, wrist_slot, wrist_parents,
                fingers: [find("Finger10", "F10")?, find("Finger40", "F40")?],
                prev: current.clone(), current, active: false, clock: 0.0,
                idle, charge: clip("precharge")?, ready: clip("readyloop")?,
                release: clip("release")?, launch: 0.0, joints,
            };
            // The release contains no event annotation. Use maximum forward reach of
            // the authored knuckles relative to their own shoulder as the launch frame.
            let mut world = nif.world(&nif.bind_local);
            let mut furthest = f32::NEG_INFINITY;
            for (i, frame) in arm.release.frames.iter().enumerate() {
                arm.apply(nif, &mut world, frame, frame, 1.);
                let point = arm.fingers.map(|j| world[j].w_axis.y);
                let reach = 0.5 * (point[0] + point[1]) - world[arm.shoulder].w_axis.y;
                if reach > furthest {
                    furthest = reach;
                    arm.launch = i as f32 / (arm.release.frames.len() - 1) as f32;
                }
            }
            // Fit a forward cast once. Later, a single rotation at the clavicle carries
            // this entire articulated arm (and its socket normal) to either hand's aim.
            let mut frames = std::mem::take(&mut arm.release.frames);
            let last = (frames.len() - 1) as f32;
            for (i, frame) in frames.iter_mut().enumerate() {
                arm.apply(nif, &mut world, frame, frame, 1.);
                let wrist = world[arm.wrist].w_axis.truncate();
                let [index, little] = arm.fingers.map(|j| world[j].w_axis.truncate() - wrist);
                let normal = palm_normal(usize::from(side == "R"), index, little);
                let time = i as f32 / last;
                let strength = if time < arm.launch {
                    time / arm.launch
                } else {
                    1. - (time - arm.launch) / (1. - arm.launch).max(f32::EPSILON)
                };
                let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(normal, Vec3::Y), strength);
                let shoulder = Quat::IDENTITY.slerp(turn, 0.4);
                arm.turn_joint(nif, &world, frame, arm.shoulder, shoulder);
                arm.turn_joint(nif, &world, frame, arm.wrist, shoulder.inverse() * turn);
            }
            arm.release.frames = frames;
            Ok(arm)
        };
        Ok(Self { arms: [load("L", "mlh")?, load("R", "mrh")?] })
    }

    pub(crate) fn advance(&mut self, poses: [HandPose; 2], aims: [Vec3; 2], dt: f32) {
        for (side, arm) in self.arms.iter_mut().enumerate() {
            if dt == 0.0 { arm.clock = 0.0; }
            arm.clock += dt;
            let pose = poses[side];
            let (clip, at) = match pose {
                HandPose::SpellIdle => (&arm.idle, (arm.clock / arm.idle.duration).fract()),
                HandPose::SpellCharge(f) if f >= 1. => (&arm.ready, (arm.clock / arm.ready.duration).fract()),
                HandPose::SpellCharge(f) => (&arm.charge, f),
                HandPose::SpellRelease(f) => (&arm.release, arm.launch + (1. - arm.launch) * f),
                _ => { arm.active = false; continue; }
            };
            std::mem::swap(&mut arm.current, &mut arm.prev);
            clip.sample(at, &mut arm.current);
            // Take up part of the authored throwing stroke as the charge fills.
            // On release the remainder reaches the launch frame in one fixed tick.
            if let HandPose::SpellCharge(f) = pose {
                let u = ((f - 0.65) / 0.35).clamp(0., 1.);
                if u > 0. {
                    let parent = |joints: &[Joint]| arm.wrist_parents.iter()
                        .fold(Quat::IDENTITY, |q, &slot| q * joints[slot].rotation);
                    let cupped = parent(&arm.current) * arm.current[arm.wrist_slot].rotation;
                    let at = u * arm.launch * (arm.release.frames.len() - 1) as f32;
                    let (a, b) = (at.floor() as usize, at.ceil() as usize);
                    let weight = 0.58 * u * u * (3. - 2. * u);
                    for (slot, joint) in arm.current[..arm.wrist_slot].iter_mut().enumerate() {
                        let take = arm.release.frames[a][slot].between(arm.release.frames[b][slot], at.fract());
                        *joint = joint.between(take, weight);
                    }
                    // Carry the elbow forward, keeping the cupped palm and its charge
                    // visible until the hand opens and turns outward on release.
                    let slot = arm.wrist_slot;
                    let releasing = arm.release.frames[a][slot].rotation
                        .slerp(arm.release.frames[b][slot].rotation, at.fract());
                    let ready = parent(&arm.current).inverse() * cupped;
                    arm.current[slot].rotation = ready.slerp(releasing, 0.7 * weight);
                }
            }
            let aim = aims[side].normalize_or(Vec3::Y);
            arm.current[0].rotation = Quat::from_rotation_arc(Vec3::Y, aim) * arm.current[0].rotation;
            if !arm.active || dt == 0.0 { arm.prev.clone_from(&arm.current); }
            arm.active = true;
        }
    }

    pub(crate) fn pose(&self, nif: &Skeleton, world: &mut [Mat4], alpha: f32) {
        for arm in &self.arms {
            if arm.active { arm.apply(nif, world, &arm.prev, &arm.current, alpha); }
        }
    }
}

pub(crate) fn palm_normal(side: usize, index: Vec3, little: Vec3) -> Vec3 {
    let normal = index.cross(little);
    (if side == 0 { -normal } else { normal }).normalize_or(Vec3::Y)
}

impl Arm {
    fn apply(&self, nif: &Skeleton, world: &mut [Mat4], a: &[Joint], b: &[Joint], t: f32) {
        for (slot, &bone) in self.joints.iter().enumerate() {
            let mut j = if t >= 1. { b[slot] } else { a[slot].between(b[slot], t) };
            world[bone] = if slot == 0 {
                j.translation = world[bone].w_axis.truncate();
                j.matrix()
            } else {
                world[nif.parent[bone].unwrap()] * j.matrix()
            };
        }
    }

    fn turn_joint(&self, nif: &Skeleton, world: &[Mat4], frame: &mut [Joint], bone: usize, turn: Quat) {
        let basis = super::rotation(world[nif.parent[bone].unwrap()]);
        let slot = self.joints.iter().position(|&j| j == bone).unwrap();
        frame[slot].rotation = basis.inverse() * turn * basis * frame[slot].rotation;
    }
}
