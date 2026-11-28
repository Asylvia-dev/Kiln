use super::*;
use crate::resident_actor::ResidentActor;
use crate::tuning::Tuning;
use crate::{Game, Collision, Gpu, DT};
use glam::Vec3;

pub(crate) struct ResidentPlay {
    pub(super) life: Life,
    actor: ResidentActor,
    pub(super) tick: u64,
    start: u64,
    pub(super) active: bool,
    show_clock: bool,
}

impl ResidentPlay {
    pub fn open(files: &WorldFiles, visits: &Visits, hour: u8, show_clock: bool, tune: &Tuning) -> Result<Self> {
        let life = Life::read(files, visits)?;
        let start = schedule::tick_at(hour, 0).ok_or("invalid start hour")?;
        let tick = life.read_tick(visits.save.resident, start);
        let (feet, yaw, activity) = life.pose(life.schedule.sample(tick));
        let actor = ResidentActor::load(files.assets(), &life.person, feet, yaw, activity, tune)?;
        Ok(Self { life, actor, tick, start, active: false, show_clock })
    }

    pub fn clock(&self) -> Option<(u8, u8)> {
        self.show_clock.then(|| schedule::clock_time(self.tick))
    }

    pub fn upload(&mut self, gpu: &mut Gpu) {
        self.actor.upload(gpu);
        self.actor.hide(gpu);
    }

    pub fn draw(&self, gpu: &Gpu, alpha: f32) {
        gpu.set_light_tick(self.tick);
        if self.active { self.actor.draw(gpu, alpha); } else { self.actor.hide(gpu); }
    }

    pub fn snapshot(&self) -> ResidentRow {
        let actor = placed(self.life.person.home.form);
        let package = self.life.schedule.sample(self.tick).package;
        ResidentRow { assignment: Some(ResidentState { actor, package }), tick: self.tick }
    }

    pub fn restore_tick(&self, state: Option<ResidentRow>) -> u64 {
        self.life.read_tick(state, self.start)
    }

    pub fn restore(&mut self, tick: u64, place: Place, viewer: Vec3) {
        self.tick = tick;
        self.active = false;
        self.update_actor(place, viewer, None);
    }

    pub(super) fn advance(&mut self, ticks: u64, place: Place, viewer: Vec3, near: Option<(&Collision, &Tuning)>) {
        self.tick = self.tick.saturating_add(ticks);
        // Bulk travel can cross a threshold or a whole day. Materialize the new
        // pose directly; never interpolate between the two coordinate spaces.
        if ticks > 1 { self.active = false; }
        self.update_actor(place, viewer, near);
    }

    fn update_actor(&mut self, place: Place, viewer: Vec3, near: Option<(&Collision, &Tuning)>) {
        let s = self.life.schedule.sample(self.tick);
        let feet = nav::from_nav(s.waypoint.pos);
        if s.waypoint.place != place.global || feet.distance_squared(viewer) > 48.0 * 48.0 {
            self.active = false;
            return;
        }
        let (feet, yaw, activity) = self.life.pose(s);
        if let Some((ground, tune)) = near.filter(|_| self.active) {
            self.actor.tick(feet, yaw, activity, DT, ground, tune);
        } else {
            self.actor.place(feet, yaw, activity);
        }
        self.active = true;
    }

    pub(super) fn ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        self.active.then(|| self.actor.ray_distance(origin, dir, max)).flatten()
    }

    pub fn identify(&self, cam: Vec3, dir: Vec3, eye: Vec3, reach: f32, ground: &Collision) -> Option<&str> {
        let d = self.ray(cam, dir, cam.distance(eye) + reach)?;
        if ground.raycast_distance(cam, dir, d).is_some() { return None; }
        let hit = cam + dir*d - eye;
        if hit.length() > reach || ground.raycast_distance(eye, hit, hit.length()).is_some() { return None; }
        Some(&self.life.person.editor_id)
    }
}

impl Game {
    pub(crate) fn resident_tick(&mut self) {
        if let Some((r, v)) = self.resident.as_mut().zip(self.visits.as_ref()) {
            r.advance(1, v.save.place, self.body.feet(1.0), Some((&self.ground, &self.tune.value)));
        }
    }
}
