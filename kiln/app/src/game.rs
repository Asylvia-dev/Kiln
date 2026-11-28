//! The state of a playable session.
use crate::{fight, interiors, live_magic, resident, road_crossing, stream, tuning, world, Bandit, Body, Camera, Collision, DT};
use kiln_core::player::{FLAG_JUMP, FLAG_SPRINT};
use std::sync::Arc;

pub(super) struct Game {
    pub(super) files: Option<Arc<world::WorldFiles>>,
    pub(super) visits: Option<interiors::Visits>,
    pub(super) resident: Option<resident::ResidentPlay>,
    pub(super) parked: Option<(Bandit, Vec<bool>)>,
    pub(super) avatar: Option<interiors::IndoorAvatar>,
    pub(super) stream: Option<stream::Stream>,
    pub(super) initial: stream::Tile,
    pub(super) replay: Option<road_crossing::RoadReplay>,
    pub(super) failure: Option<String>,
    pub(super) world: Option<world::WorldData>,
    pub(super) ground: Collision,
    pub(super) body: Body,
    pub(super) cam: Camera,
    pub(super) jump_queued: bool,
    pub(super) bandit: Option<Bandit>,
    pub(super) tune: tuning::TuneFile,
    pub(super) tune_poll: f32,
    pub(super) hit_queued: Option<f32>,
    pub(super) reset_queued: bool,
    pub(super) swing: kiln_core::swing::Swing,
    pub(super) cut_aim: kiln_core::swing::CutAim,
    pub(super) last_pose: kiln_core::swing::Pose,
    /// Hit-stop left (s), and the camera kick (yaw, pitch offsets and their rates).
    pub(super) hitstop: f32,
    pub(super) kick: (f32, f32),
    pub(super) kick_v: (f32, f32),
    /// This swing has landed (hit-stop and kick happen once per swing).
    pub(super) landed: bool,
    pub(super) magic: Option<live_magic::LiveMagic>,
}

impl Game {
    pub(super) fn new(ground: Collision, body: Body, cam: Camera, initial: stream::Tile, tune: tuning::TuneFile) -> Self {
        Self {
            ground, body, cam, initial, tune, files: None, visits: None, resident: None, parked: None,
            avatar: None, stream: None, replay: None, failure: None, world: None, bandit: None,
            jump_queued: false, tune_poll: 0., hit_queued: None, reset_queued: false,
            swing: kiln_core::swing::Swing::new(), cut_aim: Default::default(), last_pose: crate::guard_pose(),
            hitstop: 0., kick: (0., 0.), kick_v: (0., 0.), landed: false, magic: None,
        }
    }

    pub(crate) fn trip_magic(&self) -> Result<&live_magic::LiveMagic, &'static str> {
        self.magic.as_ref().ok_or("trip requires spellcasting")
    }

    pub(crate) fn trip_resident(&self) -> Result<&resident::ResidentPlay, &'static str> {
        self.resident.as_ref().ok_or("trip requires the Riverwood resident")
    }

    /// One fixed walking tick. Missing streamed ground holds the actors and the replay in place.
    pub(super) fn tick(&mut self, mx: f32, mz: f32, shift_held: bool, space_held: bool,
        replay_input: Option<(f32, u32)>) -> Option<Vec<fight::Event>> {
        let (mx, mz) = if let Some((yaw, _)) = replay_input {
            self.cam.yaw = yaw;
            (0.0, 1.0)
        } else { (mx, mz) };
        // A fallen player stays down until the fight restarts.
        let fallen = self.bandit.as_ref().and_then(fight::you_fell).is_some();
        let (mx, mz) = if fallen { (0.0, 0.0) } else { (mx, mz) };
        let mut flags = 0;
        // Let the feet settle toward walking speed as the player sets up and delivers a cut.
        use kiln_core::swing::Phase;
        let attacking = matches!(self.swing.phase, Phase::Prepare | Phase::Windup { .. } | Phase::Strike { .. } | Phase::Rebound);
        if shift_held && !attacking && !fallen { flags |= FLAG_SPRINT; }
        if (self.jump_queued || space_held) && !fallen { flags |= FLAG_JUMP; }
        self.jump_queued = false;
        if let Some((_, recorded)) = replay_input { flags = recorded; }
        let advanced = self.body.tick(&self.ground, mx, mz, self.cam.yaw, flags);
        if !advanced {
            if let Some(r) = &mut self.replay { r.blocked(); }
            return None;
        }
        self.resident_tick();
        let mut you = fight::You {
            body: &mut self.body, swing: &mut self.swing, cut_aim: &mut self.cut_aim, last_pose: &mut self.last_pose,
            landed: &mut self.landed, cam_yaw: self.cam.yaw, cam_pitch: self.cam.pitch, sprint_held: flags & FLAG_SPRINT != 0,
        };
        let events = if let Some(m) = &mut self.magic {
            m.tick(self.bandit.as_mut(), self.avatar.as_mut(), &mut you, &self.ground, &self.tune.value, &self.cam)
        } else if let Some(b) = &mut self.bandit {
            fight::tick(b, &mut you, &self.ground, &self.tune.value, DT)
        } else if let Some(avatar) = self.avatar.as_mut() {
            avatar.tick(&mut you, &self.ground, &self.tune.value, DT)
        } else { Vec::new() };
        Some(events)
    }
}
