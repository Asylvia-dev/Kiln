//! The state of a playable session.
use crate::{interiors, live_magic, resident, road_crossing, stream, tuning, world, Bandit, Body, Camera, Collision};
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
