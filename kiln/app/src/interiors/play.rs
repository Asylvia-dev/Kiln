use super::{scene, IndoorAvatar, Result, REACH};
use crate::save::{quicksave_path, Save};
use crate::{fight, player_body, sword, stream, App, Game, Bandit, Body, Camera, Collision, Gpu, KeyCode};
use kiln_core::player::Ground;
use kiln_core::swing::{guard, Swing};

fn validate_feet(ground: &Collision, save: &Save) -> Result<()> {
    let [x, y, z] = save.position;
    if !ground.floor(x, y, z).is_finite() || (!save.place.is_interior() && ground.terrain(x,z).is_none()) {
        return Err(format!("no supporting geometry at saved feet {x:.3}, {y:.3}, {z:.3}").into());
    }
    Ok(())
}

pub(crate) fn restored_body(ground: &Collision, save: &Save) -> Result<Body> {
    validate_feet(ground, save)?;
    let [x, y, z] = save.position;
    let mut body = Body::at(ground, x, y, z);
    body.interior = save.place.is_interior();
    body.streaming = !body.interior;
    Ok(body)
}

/// What the crosshair rests on within reach.
pub(crate) enum Aimed {
    Object(u32),
    Person(String),
}

impl App {
    fn notice(&mut self, line: &str) {
        println!("kiln: {line}");
        if let Some(hud) = &mut self.hud { hud.notice(line); }
    }

    pub(crate) fn visit_slot(&mut self, key: KeyCode, slot: &std::path::Path) -> Result<()> {
        match key {
            KeyCode::F5 => {
                let save = self.game.snapshot();
                validate_feet(&self.game.ground, &save)?;
                if self.trip.is_some() {
                    save.write_in(&crate::interior_trip::save_dir()?, slot, self.game.save_order())?;
                } else {
                    save.write(slot, self.game.save_order())?;
                }
                self.notice("Game saved");
            }
            KeyCode::F9 => {
                self.restore(Save::read(slot, self.game.save_order())?)?;
                self.notice("Game loaded");
            }
            _ => return Err("expected a save or load action".into()),
        }
        Ok(())
    }

    pub(crate) fn visit_key(&mut self, key: KeyCode) {
        let result: Result<()> = (|| {
            match key {
                KeyCode::KeyI => {
                    let line = self.game.visits.as_mut().ok_or("inventory unavailable")?.inventory_line();
                    self.notice(&line);
                }
                KeyCode::F5 | KeyCode::F9 => {
                    if self.game.visits.is_none() { return Err("no playable save state".into()); }
                    self.visit_slot(key, &quicksave_path()?)?;
                }
                KeyCode::KeyE => {
                    if self.game.visits.is_none() || !self.activate()? {
                        let hard = self.keys.contains(&KeyCode::ShiftLeft);
                        self.game.hit_queued = Some(if hard { self.game.tune.value.hard_hit } else { self.game.tune.value.shove });
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = result { self.notice(&format!("{}: {e}", match key { KeyCode::F5 => "Save failed", KeyCode::F9 => "Load failed", _ => "Activation failed" })); }
    }

    /// What E would act on right now: a door or an item within reach under the crosshair, or
    /// else a person. The prompt and the key both ask here, so they can never disagree.
    pub(crate) fn aimed_at(&self) -> Option<Aimed> {
        if self.game.bandit.as_ref().and_then(fight::you_fell).is_some() { return None; }
        let visits = self.game.visits.as_ref()?;
        let eye = if self.game.body.third {
            player_body::first_eye(self.game.body.eye(1.0), self.game.cam.yaw, self.game.cam.pitch)
        } else { self.game.cam.pos };
        if let Some(form) = visits.meshes.pick_from_camera(self.game.cam.pos, self.game.cam.dir(), eye, REACH, &self.game.ground) {
            return Some(Aimed::Object(form));
        }
        self.game.resident.as_ref().and_then(|r| r.identify(self.game.cam.pos, self.game.cam.dir(), eye, REACH, &self.game.ground))
            .map(|name| Aimed::Person(name.to_owned()))
    }

    /// The prompt for what is aimed at. A person gets a name and no verb: E only names them so far.
    pub(crate) fn prompt(&self) -> Option<crate::hud::Aim> {
        if self.game.body.fly || self.game.replay.is_some() { return None; }
        match self.aimed_at()? {
            Aimed::Object(form) => self.game.visits.as_ref()?.prompt(form).map(|(verb, name)| (Some(verb), name)),
            Aimed::Person(name) => Some((None, name)),
        }
    }

    pub(crate) fn activate(&mut self) -> Result<bool> {
        let visits = self.game.visits.as_ref().ok_or("no active place")?;
        let form = match self.aimed_at() {
            Some(Aimed::Object(form)) => form,
            Some(Aimed::Person(name)) => {
                self.notice(&name);
                return Ok(true);
            }
            None => return Ok(false),
        };
        let (mut next, message) = visits.use_target(form, self.game.body.feet(1.0), self.game.cam.yaw)?;
        next.resident = self.game.resident.as_ref().map(|r| r.snapshot());
        if let Some(line) = message {
            let w = self.game.world.as_mut().ok_or("item has no resident room")?;
            let changed = w.remove_interior_reference(form);
            if changed.is_empty() { return Err(format!("item {form:06X} has no resident instances").into()); }
            self.state.as_mut().expect("active renderer").gpu.refresh_interior_instances(w, &changed);
            self.game.ground = Collision::build(w);
            let visits = self.game.visits.as_mut().unwrap();
            visits.meshes.remove(form);
            visits.save = next;
            visits.inventory_cursor = 0;
            self.notice(&line);
        } else {
            self.restore(next)?;
        }
        Ok(true)
    }

    /// Stage and validate the destination before retiring the currently playable place.
    /// Dropping the worker joins it, so a queued exterior result cannot reach an interior.
    pub(crate) fn restore(&mut self, mut next: Save) -> Result<()> {
        let visits = self.game.visits.as_ref().ok_or("no active place")?;
        super::Visits::reconcile(&visits.objects, &mut next)?;
        let tick = self.game.resident.as_ref().map(|r| r.restore_tick(next.resident));
        let files = visits.files_for(next.place).clone();
        let unopposed = visits.unopposed(next.place);
        let w = scene(&files, &next, self.game.initial.radius, true)?;
        let ground = Collision::build(&w);
        let mut body = restored_body(&ground, &next)?;
        body.third = self.game.body.third;
        self.game.tune.value.apply_to(&mut body.tune);
        let meshes = visits.targets(&files, &next)?;
        let state = self.state.as_mut().ok_or("place change before window initialization")?;
        let gpu = &mut state.gpu;
        let mut cam = Camera { yaw: next.yaw, pitch: 0.0, pos: body.eye(1.0), fov_y: self.game.cam.fov_y };
        cam.pos = player_body::first_eye(cam.pos, cam.yaw, cam.pitch);
        let new_avatar = if unopposed && self.game.avatar.is_none() {
            Some(IndoorAvatar::load(files.assets(), &ground, &body, &cam, &self.game.tune.value)?)
        } else { None };
        drop(self.game.stream.take());
        self.game.world = None;
        if body.interior {
            gpu.upload(&w);
            self.game.world = Some(w);
        } else {
            gpu.clear_static_scene();
            self.game.initial.centre = w.centre;
            let mut uploader = gpu.stream_uploader();
            gpu.set_chunk(w.centre, uploader.prepare(&w));
            self.game.stream = Some(stream::Stream::new(files.clone(), uploader, self.game.initial));
        }
        // F9 can leave a fallen fight. Start its new round before the destination parks it.
        if let Some(b) = self.game.bandit.as_mut().filter(|b| fight::you_fell(b).is_some()) {
            let fight_ground = if unopposed { &self.game.ground } else { &ground };
            fight::restart(b, fight_ground, &self.game.tune.value);
            if let Some(magic) = &mut self.game.magic { magic.cast.reset(); }
        }
        if unopposed {
            if let Some(b) = self.game.bandit.take() {
                let visible = gpu.dynamic_visibility();
                for id in 0..visible.len() { gpu.set_dynamic_visible(id, false); }
                self.game.parked = Some((b, visible));
            }
            if let Some(mut avatar) = new_avatar {
                avatar.upload(gpu);
                self.game.avatar = Some(avatar);
            } else if let Some(avatar) = &mut self.game.avatar {
                avatar.hide(gpu);
                avatar.enter(&ground, &body, &cam);
            }
            if let Some(hud) = &mut self.hud { hud.bars = Default::default(); }
        } else {
            if let Some(a) = &self.game.avatar { a.hide(gpu); }
            if let Some((b, visibility)) = self.game.parked.take() {
                for (id, visible) in visibility.into_iter().enumerate() { gpu.set_dynamic_visible(id, visible); }
                self.game.bandit = Some(b);
            } else if self.game.bandit.is_none() {
                self.game.bandit = Bandit::load(files.assets(), &ground, &body, &cam, &self.game.tune.value, false);
                if let Some(b) = &mut self.game.bandit { b.upload(gpu); }
            }
            if let Some(b) = &mut self.game.bandit {
                b.carry = Default::default();
                if let Some(p) = &mut b.player { p.reset(); }
                let eye = crate::to_local(b.rd.origin, body.eye(1.0));
                b.sword.teleport(&mut b.rd, sword::place(eye, sword::view_basis(cam.yaw, cam.pitch), guard()));
                b.rd.save_pose();
            } else if let Some(avatar) = &mut self.game.avatar {
                avatar.enter(&ground, &body, &cam);
            }
        }
        if let Some(magic) = &mut self.game.magic {
            magic.cast.enter_scene(body.feet(1.0));
            gpu.set_spell_frame(&crate::gpu::SpellFrame::default());
        }
        self.game.files = Some(files);
        gpu.reset_history();
        self.game.body = body;
        self.game.cam = cam;
        self.game.ground = ground;
        if let Some((r, tick)) = self.game.resident.as_mut().zip(tick) {
            r.restore(tick, next.place, self.game.body.feet(1.0));
        }
        self.game.hit_queued = None;
        self.game.jump_queued = false;
        self.game.reset_queued = false;
        self.slash_gesture = Default::default();
        self.game.swing = Swing::new();
        self.game.swing.tune = self.game.tune.value.swing;
        self.game.cut_aim = Default::default();
        self.game.last_pose = guard();
        self.game.landed = false;
        self.game.hitstop = 0.0;
        self.game.kick = (0.0, 0.0);
        self.game.kick_v = (0.0, 0.0);
        self.last = std::time::Instant::now();
        let visits = self.game.visits.as_mut().unwrap();
        visits.save = next;
        visits.meshes = meshes;
        visits.inventory_cursor = 0;
        Ok(())
    }
}

impl Game {
    pub(crate) fn save_order(&self) -> &kiln_formats::loadorder::LoadOrder {
        self.files.as_ref().expect("playable Skyrim install").index().order()
    }

    pub(crate) fn snapshot(&self) -> Save {
        let mut save = self.visits.as_ref().expect("playable visits").save.clone();
        save.position = self.body.feet(1.0).into();
        save.yaw = self.cam.yaw;
        save.resident = self.resident.as_ref().map(|r| r.snapshot());
        save
    }

    pub(crate) fn indoor_avatar(&self, gpu: &mut Gpu) -> Option<IndoorAvatar> {
        IndoorAvatar::new(self.files.as_ref()?, gpu, &self.ground, &self.body, &self.cam, &self.tune.value)
            .map_err(|e| eprintln!("kiln: no interior avatar: {e}")).ok()
    }
}
