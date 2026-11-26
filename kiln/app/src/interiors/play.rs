use super::{scene, IndoorAvatar, Result, REACH};
use crate::save::{quicksave_path, Save};
use crate::{fight, player_body, sword, stream, App, Bandit, Body, Camera, Collision, Gpu, KeyCode};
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

impl App {
    pub(crate) fn snapshot(&self) -> Save {
        let mut save = self.visits.as_ref().expect("playable visits").save.clone();
        save.position = self.body.feet(1.0).into();
        save.yaw = self.cam.yaw;
        save.resident = self.resident.as_ref().map(|r| r.snapshot());
        save
    }

    fn notice(&mut self, line: &str) {
        println!("kiln: {line}");
        if let Some(hud) = &mut self.hud { hud.notice(line); }
    }

    pub(crate) fn visit_slot(&mut self, key: KeyCode, slot: &std::path::Path) -> Result<()> {
        match key {
            KeyCode::F5 => {
                let save = self.snapshot();
                validate_feet(&self.ground, &save)?;
                save.write(slot)?;
                self.notice("Game saved");
            }
            KeyCode::F9 => {
                self.restore(Save::read(slot)?)?;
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
                    let line = self.visits.as_mut().ok_or("inventory unavailable")?.inventory_line();
                    self.notice(&line);
                }
                KeyCode::F5 | KeyCode::F9 => {
                    if self.visits.is_none() { return Err("no playable save state".into()); }
                    self.visit_slot(key, &quicksave_path()?)?;
                }
                KeyCode::KeyE => {
                    if self.visits.is_none() || !self.activate()? {
                        let hard = self.keys.contains(&KeyCode::ShiftLeft);
                        self.hit_queued = Some(if hard { self.tune.value.hard_hit } else { self.tune.value.shove });
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = result { self.notice(&format!("{}: {e}", match key { KeyCode::F5 => "Save failed", KeyCode::F9 => "Load failed", _ => "Activation failed" })); }
    }

    pub(crate) fn activate(&mut self) -> Result<bool> {
        if self.bandit.as_ref().and_then(fight::you_fell).is_some() { return Ok(false); }
        let visits = self.visits.as_ref().ok_or("no active place")?;
        let eye = if self.body.third {
            player_body::first_eye(self.body.eye(1.0), self.cam.yaw, self.cam.pitch)
        } else { self.cam.pos };
        let Some(form) = visits.meshes.pick_from_camera(self.cam.pos, self.cam.dir(), eye, REACH, &self.ground) else {
            if let Some(name) = self.resident.as_ref().and_then(|r| r.identify(self.cam.pos, self.cam.dir(), eye, REACH, &self.ground)) {
                self.notice(&name.to_owned());
                return Ok(true);
            }
            return Ok(false)
        };
        let (mut next, message) = visits.use_target(form, self.body.feet(1.0), self.cam.yaw)?;
        next.resident = self.resident.as_ref().map(|r| r.snapshot());
        if let Some(line) = message {
            let w = self.world.as_mut().ok_or("item has no resident room")?;
            let changed = w.remove_interior_reference(form);
            if changed.is_empty() { return Err(format!("item {form:06X} has no resident instances").into()); }
            self.state.as_mut().expect("active renderer").gpu.refresh_interior_instances(w, &changed);
            self.ground = Collision::build(w);
            let visits = self.visits.as_mut().unwrap();
            visits.meshes.remove(form);
            visits.save = next;
            visits.inventory_cursor = 0;
            self.notice(&line);
        } else {
            self.restore(next)?;
        }
        Ok(true)
    }

    pub(crate) fn indoor_avatar(&self, gpu: &mut Gpu) -> Option<IndoorAvatar> {
        IndoorAvatar::new(self.files.as_ref()?, gpu, &self.ground, &self.body, &self.cam, &self.tune.value)
            .map_err(|e| eprintln!("kiln: no interior avatar: {e}")).ok()
    }

    /// Stage and validate the destination before retiring the currently playable place.
    /// Dropping the worker joins it, so a queued exterior result cannot reach an interior.
    pub(crate) fn restore(&mut self, next: Save) -> Result<()> {
        let visits = self.visits.as_ref().ok_or("no active place")?;
        visits.validate(&next)?;
        let tick = self.resident.as_ref().map(|r| r.restore_tick(next.resident)).transpose()?;
        let files = visits.files_for(next.place).clone();
        let unopposed = visits.unopposed(next.place);
        let w = scene(&files, &next, self.initial.radius, true)?;
        let ground = Collision::build(&w);
        let mut body = restored_body(&ground, &next)?;
        body.third = self.body.third;
        self.tune.value.apply_to(&mut body.tune);
        let meshes = visits.targets(&files, &next)?;
        let state = self.state.as_mut().ok_or("place change before window initialization")?;
        let gpu = &mut state.gpu;
        let mut cam = Camera { yaw: next.yaw, pitch: 0.0, pos: body.eye(1.0), fov_y: self.cam.fov_y };
        cam.pos = player_body::first_eye(cam.pos, cam.yaw, cam.pitch);
        let new_avatar = if unopposed && self.avatar.is_none() {
            Some(IndoorAvatar::load(files.archives(), &ground, &body, &cam, &self.tune.value)?)
        } else { None };
        drop(self.stream.take());
        self.world = None;
        if body.interior {
            gpu.upload(&w);
            self.world = Some(w);
        } else {
            gpu.clear_static_scene();
            self.initial.centre = w.centre;
            let mut uploader = gpu.stream_uploader();
            gpu.set_chunk(w.centre, uploader.prepare(&w));
            self.stream = Some(stream::Stream::new(files.clone(), uploader, self.initial));
        }
        // F9 can leave a fallen fight. Start its new round before the destination parks it.
        if let Some(b) = self.bandit.as_mut().filter(|b| fight::you_fell(b).is_some()) {
            let fight_ground = if unopposed { &self.ground } else { &ground };
            fight::restart(b, fight_ground, &self.tune.value);
            if let Some(magic) = &mut self.magic { magic.cast.reset(); }
        }
        if unopposed {
            if let Some(b) = self.bandit.take() {
                let visible = gpu.dynamic_visibility();
                for id in 0..visible.len() { gpu.set_dynamic_visible(id, false); }
                self.parked = Some((b, visible));
            }
            if let Some(mut avatar) = new_avatar {
                avatar.upload(gpu);
                self.avatar = Some(avatar);
            } else if let Some(avatar) = &mut self.avatar {
                avatar.hide(gpu);
                avatar.enter(&ground, &body, &cam);
            }
            if let Some(hud) = &mut self.hud { hud.bars = Default::default(); }
        } else {
            if let Some(a) = &self.avatar { a.hide(gpu); }
            if let Some((b, visibility)) = self.parked.take() {
                for (id, visible) in visibility.into_iter().enumerate() { gpu.set_dynamic_visible(id, visible); }
                self.bandit = Some(b);
            } else if self.bandit.is_none() {
                self.bandit = Bandit::load(files.archives(), &ground, &body, &cam, &self.tune.value, false);
                if let Some(b) = &mut self.bandit { b.upload(gpu); }
            }
            if let Some(b) = &mut self.bandit {
                b.carry = Default::default();
                if let Some(p) = &mut b.player { p.reset(); }
                let eye = crate::to_local(b.rd.origin, body.eye(1.0));
                b.sword.teleport(&mut b.rd, sword::place(eye, sword::view_basis(cam.yaw, cam.pitch), guard()));
                b.rd.save_pose();
            } else if let Some(avatar) = &mut self.avatar {
                avatar.enter(&ground, &body, &cam);
            }
        }
        if let Some(magic) = &mut self.magic {
            magic.cast.enter_scene(body.feet(1.0));
            gpu.set_spell_frame(&crate::gpu::SpellFrame::default());
        }
        self.files = Some(files);
        gpu.reset_history();
        self.body = body;
        self.cam = cam;
        self.ground = ground;
        if let Some((r, tick)) = self.resident.as_mut().zip(tick) {
            r.restore(tick, next.place, self.body.feet(1.0));
        }
        self.hit_queued = None;
        self.jump_queued = false;
        self.reset_queued = false;
        self.slash_gesture = Default::default();
        self.swing = Swing::new();
        self.swing.tune = self.tune.value.swing;
        self.cut_aim = Default::default();
        self.last_pose = guard();
        self.landed = false;
        self.hitstop = 0.0;
        self.kick = (0.0, 0.0);
        self.kick_v = (0.0, 0.0);
        self.last = std::time::Instant::now();
        let visits = self.visits.as_mut().unwrap();
        visits.save = next;
        visits.meshes = meshes;
        visits.inventory_cursor = 0;
        Ok(())
    }
}
