//! A nearby resident wears his installed outfit, plays civilian animations, and has
//! the same pose-driven physical capsules as the bandit. The schedule owns his feet.
use crate::{
    body::{Character, Prop}, collision::Collision, combat_motion::{Clip, ClipRig, Joint},
    fight::body_frames, gpu::Gpu, ragdoll::Ragdoll, tuning::Tuning, Bandit,
};
use glam::{Mat4, Vec3};
use kiln_core::m::{Q, V3};
use kiln_formats::{bsa::Archives, esm::resident::Resident, nif, norm_path, UNIT_M};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Activity {
    Stand,
    Eat,
    Sway,
    Walk,
}

/// The walk clip contains the local pose. Skyrim stores its extracted root motion
/// separately under the animation generator's numeric binding in the bound-anims file.
pub(crate) fn walk_cycle(arch: &Archives, female: bool) -> Result<(f32, f32), String> {
    let actor = if female { "defaultfemale" } else { "defaultmale" };
    let text = |path: String| -> Result<String, String> {
        let bytes = arch.read(&path).map_err(|e| e.to_string())?.ok_or_else(|| format!("missing {path}"))?;
        String::from_utf8(bytes).map(|s| s.replace('\r', "")).map_err(|e| format!("{path}: {e}"))
    };
    let generators = text(format!(r"meshes\animationdata\{actor}.txt"))?;
    let mut names = generators.lines();
    names.find(|n| n.eq_ignore_ascii_case("MT_WalkForward")).ok_or("missing MT_WalkForward generator")?;
    let id = names.next().ok_or("missing walk binding")?;
    let offsets = text(format!(r"meshes\animationdata\boundanims\anims_{actor}.txt"))?;
    let mut record = offsets.split("\n\n").map(str::lines)
        .find(|lines| lines.clone().next() == Some(id)).ok_or("missing bound walk motion")?;
    record.next();
    let duration: f32 = record.next().and_then(|s| s.parse().ok()).ok_or("invalid walk duration")?;
    let keys: usize = record.next().and_then(|s| s.parse().ok()).ok_or("invalid walk key count")?;
    let last = keys.checked_sub(1).and_then(|i| record.nth(i)).ok_or("missing walk displacement")?;
    let mut coords = last.split_whitespace().map(str::parse::<f32>);
    let key_time = coords.next().and_then(Result::ok).ok_or("invalid walk key time")?;
    let dx = coords.next().and_then(Result::ok).ok_or("missing walk X")?;
    let dy = coords.next().and_then(Result::ok).ok_or("missing walk Y")?;
    let stride = dx.hypot(dy) * UNIT_M;
    if !(duration > 0.0 && duration.is_finite() && (duration - key_time).abs() < 0.001 && stride > 0.0 && stride.is_finite()) {
        return Err("invalid walk cycle root motion".into());
    }
    Ok((stride, duration))
}

pub(crate) struct ResidentActor {
    body: Character,
    rig: Ragdoll,
    clips: [Clip; 4],
    activity: Activity,
    phase: f32,
    stride: f32,
    transition: f32,
    source: Vec<Joint>,
    previous: Vec<Joint>,
    current: Vec<Joint>,
    previous_feet: Vec3,
    feet: Vec3,
    previous_yaw: f32,
    yaw: f32,
    targets: Vec<(V3, Q)>,
    parts: Vec<usize>,
    bread: Prop,
    eating_hand: usize,
    bread_parts: Vec<usize>,
}

impl ResidentActor {
    pub(crate) fn load(
        arch: &Archives, resident: &Resident, feet: Vec3, yaw: f32, activity: Activity, tune: &Tuning,
    ) -> Result<Self, String> {
        let mesh = |relative: &str| format!(r"meshes\{}", norm_path(relative));
        let skeleton = mesh(&resident.skeleton);
        let mut models: Vec<_> = resident.model_paths.iter().map(|path| mesh(path)).collect();
        models.push(format!(r"meshes\actors\character\facegendata\facegeom\skyrim.esm\{:08x}.nif", resident.form));
        let paths: Vec<_> = models.iter().map(String::as_str).collect();
        let body = Character::load_weighted(arch, &skeleton, &paths, resident.weight)?;
        if let Some(missing) = body.missing_bones.first() {
            return Err(format!("resident mesh bone missing from {skeleton}: {missing}"));
        }
        if let Some(missing) = paths.iter().find(|p| !body.parts.iter().any(|s| s.name.starts_with(**p))) {
            return Err(format!("resident mesh has no skinned geometry: {missing}"));
        }
        let mapping = ClipRig::load(arch, &body.skel)?;
        let sex = if resident.female { "female" } else { "male" };
        let civilian = |name| mapping.clip(arch, &format!(r"{sex}\{name}"));
        let clips = [
            civilian("mt_idle")?, mapping.clip(arch, "animobjecteatingidlevar1")?,
            civilian("mt_idle_a_sway_fast")?, civilian("mt_walkforward")?,
        ];
        let current: Vec<_> = body.skel.bind_local.iter().map(|&m| Joint::from_matrix(m)).collect();
        let (stride, duration) = walk_cycle(arch, resident.female)?;
        if (duration - clips[Activity::Walk as usize].duration).abs() > 0.001 {
            return Err("walk motion duration differs from its bound clip".into());
        }
        let skel_bytes = arch.read(&skeleton).map_err(|e| e.to_string())?.ok_or("missing resident skeleton")?;
        let rag = nif::ragdoll(&skel_bytes).map_err(|e| e.to_string())?;
        if rag.bodies.is_empty() { return Err("resident skeleton has no physical body".into()); }
        let rig = Bandit::stand_up(&body, &rag, feet, yaw, &tune.stance);
        // MT_Eating's behavior event payload names ANIO 00064101 AnimObjectBread.
        // Its NIF's Prn names this parent. The mesh carries its own grip offset.
        let (bread, eating_hand) = Prop::attached(arch, r"meshes\animobjects\animobjectbread.nif", &body.skel)?;
        let mut actor = Self {
            body, rig, clips, activity, stride, phase: 0.0, transition: 1.0,
            previous: current.clone(), source: current.clone(), current,
            previous_feet: feet, feet, previous_yaw: yaw, yaw, targets: Vec::new(), parts: Vec::new(),
            bread, eating_hand, bread_parts: Vec::new(),
        };
        actor.place(feet, yaw, activity);
        Ok(actor)
    }

    /// Materialize at the schedule's current location. No pose, root velocity, or
    /// render interpolation crosses a door, fast-forward or restored save.
    pub(crate) fn place(&mut self, feet: Vec3, yaw: f32, activity: Activity) {
        self.activity = activity;
        self.phase = 0.0;
        self.transition = 1.0;
        self.clips[activity as usize].sample(0.0, &mut self.current);
        self.previous.clone_from(&self.current);
        self.feet = feet;
        self.previous_feet = feet;
        self.yaw = yaw;
        self.previous_yaw = yaw;
        self.rig.origin = feet;
        self.pose_targets();
        // The root spring's fixed anchor starts at the posed pelvis as well.
        if let Some((anchor, _)) = self.rig.anchor {
            self.targets[anchor] = (self.targets[self.rig.com_body].0, Q::ID);
        }
        for (body, &(x, q)) in self.rig.phys.bodies.iter_mut().zip(&self.targets) {
            (body.x, body.x_prev, body.q, body.q_prev) = (x, x, q, q);
            (body.v, body.w) = (V3::ZERO, V3::ZERO);
        }
        self.rig.save_pose();
    }

    fn pose_targets(&mut self) {
        let world = self.body.skel.world(&locals(&self.current));
        body_frames(&self.rig, &world, self.feet, self.yaw, &mut self.targets);
    }

    pub(crate) fn tick(&mut self, feet: Vec3, yaw: f32, activity: Activity, dt: f32, ground: &Collision, tune: &Tuning) {
        let distance = (feet - self.feet).with_y(0.0).length();
        let activity = if distance > 0.02 * dt { Activity::Walk } else { activity };
        if self.activity != activity {
            self.source.clone_from(&self.current);
            self.transition = 0.0;
            self.phase = 0.0;
            self.activity = activity;
        }
        let clip = &self.clips[activity as usize];
        self.phase += if activity == Activity::Walk { distance / self.stride } else { dt / clip.duration };
        self.phase = self.phase.fract();
        self.previous.clone_from(&self.current);
        clip.sample(self.phase, &mut self.current);
        self.transition = (self.transition + dt / 0.18).min(1.0);
        if self.transition < 1.0 {
            for (current, &old) in self.current.iter_mut().zip(&self.source) {
                *current = old.between(*current, self.transition);
            }
        }
        (self.previous_feet, self.feet) = (self.feet, feet);
        (self.previous_yaw, self.yaw) = (self.yaw, yaw);
        self.pose_targets();
        self.rig.track(&self.targets, &tune.fight.track, &tune.stance, false, dt);
        self.rig.step(dt, ground);
    }

    pub(crate) fn ray_distance(&self, eye: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        let direction = crate::to_local(Vec3::ZERO, dir.try_normalize()?);
        self.rig.raycast(crate::to_local(self.rig.origin, eye), direction, max).map(|(_, _, distance)| distance)
    }

    pub(crate) fn upload(&mut self, gpu: &mut Gpu) {
        let pose = self.body.skel.world(&locals(&self.current));
        self.parts = (0..self.body.parts.len()).map(|i| self.body.upload_skin(gpu, i, &pose)).collect();
        self.bread_parts = self.bread.parts.iter().map(|(v, i, t, a, two)| gpu.add_dynamic(v, i, t, *a, *two)).collect();
        self.hide(gpu);
    }

    pub(crate) fn draw(&self, gpu: &Gpu, alpha: f32) {
        let local: Vec<_> = self.previous.iter().zip(&self.current).map(|(&a, &b)| a.between(b, alpha).matrix()).collect();
        let world = self.body.skel.world(&local);
        let feet = self.previous_feet.lerp(self.feet, alpha);
        let turn = self.yaw - self.previous_yaw;
        let yaw = self.previous_yaw + turn.sin().atan2(turn.cos()) * alpha;
        let model = crate::char_model(feet, yaw);
        for (i, &id) in self.parts.iter().enumerate() {
            gpu.set_dynamic_visible(id, true);
            self.body.update_skin(gpu, id, i, &world, model);
        }
        for (&id, part) in self.bread_parts.iter().zip(&self.bread.parts) {
            let eating = self.activity == Activity::Eat;
            gpu.set_dynamic_visible(id, eating);
            if eating { gpu.update_dynamic(id, &part.0, model * world[self.eating_hand]); }
        }
    }

    pub(crate) fn hide(&self, gpu: &Gpu) {
        for &id in self.parts.iter().chain(&self.bread_parts) { gpu.set_dynamic_visible(id, false); }
    }
}

fn locals(joints: &[Joint]) -> Vec<Mat4> {
    joints.iter().map(|joint| joint.matrix()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{find_data_dir, WorldFiles};
    use std::collections::HashMap;

    #[test]
    #[ignore = "installed Skyrim SE"]
    fn installed_embry_body_tracks_his_walk() {
        let files = WorldFiles::open(&find_data_dir(None).expect("Skyrim Data")).unwrap();
        let npc = kiln_formats::esm::resident::embry(files.plugin(), files.index()).unwrap();
        let tune = Tuning::default();
        let start = Vec3::new(5.0, 0.0, -5.0);
        let mut actor = ResidentActor::load(files.archives(), &npc, start, 0.0, Activity::Stand, &tune).unwrap();
        assert_eq!(actor.rig.body_bone.iter().flatten().count(), 18);
        assert_eq!(actor.body.parts.len(), 14, "six outfit shapes and eight FaceGen shapes");
        assert_eq!(actor.body.parts.iter().filter(|p| p.face_maps.is_some()).count(), 1);
        assert_eq!(actor.body.parts.iter().filter(|p| p.blend_coverage).count(), 4);
        let bind = actor.body.bind_world();
        for (i, part) in actor.body.parts.iter().enumerate().filter(|(_, p)| p.name.contains(r"\facegeom\")) {
            let vertices = actor.body.skin(i, &bind);
            let (bottom, top) = vertices.iter().map(|v| v.pos[2] * UNIT_M)
                .fold((f32::MAX, f32::MIN), |(min, max), h| (min.min(h), max.max(h)));
            assert!(bottom > 1.45 && top < 2.05, "{} at {bottom:.2}..{top:.2} m", part.name);
        }
        let (stride, duration) = walk_cycle(files.archives(), false).unwrap();
        assert!((stride / duration - 1.178).abs() < 0.001);
        let ground = Collision::from_parts((0,0), &[], Vec::new(), HashMap::from([((0,0), vec![0.; 33*33])]));
        let mut feet = start;
        let ray = |feet| feet + Vec3::new(0., 1.05, -1.0);
        for _ in 0..120 {
            feet.z -= stride / duration * crate::DT;
            actor.tick(feet, 0.0, Activity::Stand, crate::DT, &ground, &tune);
            assert!(actor.ray_distance(ray(feet), Vec3::Z, 1.5).is_some(), "moving pelvis left the visible body");
        }
        let other = Vec3::new(2., 0., -18.);
        actor.place(other, 1.0, Activity::Sway);
        assert!(actor.ray_distance(ray(other), Vec3::Z, 1.5).is_some());
        assert!(actor.ray_distance(ray(feet), Vec3::Z, 1.5).is_none());
        // The installed clip's bite sound is at 1.933 s. At that instant a corner
        // of the bread on the NIF's named hand must reach his FaceGen mouth.
        let clip = &actor.clips[Activity::Eat as usize];
        clip.sample(1.93333 / clip.duration, &mut actor.current);
        let pose = actor.body.skel.world(&locals(&actor.current));
        let mouth = actor.body.parts.iter().position(|p| p.name.ends_with(":MaleMouthHumanoidDefault")).unwrap();
        let teeth = actor.body.skin(mouth, &pose);
        let bite = actor.bread.parts[0].0.iter().map(|v| pose[actor.eating_hand].transform_point3(v.pos.into()))
            .flat_map(|p| teeth.iter().map(move |v| p.distance(v.pos.into()) * UNIT_M))
            .fold(f32::INFINITY, f32::min);
        assert!(bite < 0.05, "bread is {bite:.3} m from the mouth at its sound event");
        println!("PASS installed resident: 14 skinned outfit and face shapes, 18 capsules followed 120 walking ticks at {:.3} m/s and moved to the restored marker", stride / duration);
    }
}
