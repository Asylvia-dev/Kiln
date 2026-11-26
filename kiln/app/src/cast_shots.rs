//! Capture both views of the very same ticks used to prove the live encounter.
use crate::{casting::Casting, fight, gpu::{self, Camera, Gpu}, hud, live_magic, player_body, spellmaker::Spellmaker,
    sword, world::WorldData, Bandit, Body};
use kiln_core::{magic::Equipped, swing::CutAim};
use kiln_formats::{bsa::Archives, esm::Plugin, magic::MagicRecords};
use std::{error::Error, path::{Path, PathBuf}};

pub struct Recorder {
    gpu: Gpu,
    path: PathBuf,
    size: (u32,u32),
    done: [bool; 3],
}

impl Recorder {
    pub fn new(data: &Path, world: &WorldData, b: &mut Bandit, cast: &Casting, path: &Path, size: (u32,u32)) -> Result<Self, Box<dyn Error>> {
        let instance = wgpu::Instance::new(&Default::default());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default()
        })).ok_or("no GPU for cast captures")?;
        let mut gpu = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
        println!("kiln: spell captures on {}", adapter.get_info().name);
        gpu.upload(world);
        let plugin = Plugin::open(&data.join("Skyrim.esm"))?;
        let records = MagicRecords::read(&plugin)?;
        live_magic::load_art(&mut gpu, &plugin, &Archives::open_data_dir(data)?, &records, cast)?;
        b.fight.as_mut().ok_or("no bandit")?.upload(&mut gpu, &b.sword_mesh);
        b.sword_ids = b.sword_mesh.parts.iter().map(|(v,i,t,a,two)| gpu.add_dynamic(v,i,t,*a,*two)).collect();
        b.player.as_mut().ok_or("no player")?.upload(&mut gpu);
        Ok(Self { gpu, path: path.into(), size, done: [false; 3] })
    }

    pub fn tick(&mut self, ground: &crate::Collision, b: &Bandit, body: &Body, cut_aim: &CutAim, yaw: f32, pitch: f32, cast: &Casting) -> Result<(), Box<dyn Error>> {
        let charging = cast.caster.hands.iter().any(|h| matches!(h.equipped(), Equipped::Spell(s) if h.charge() == Some(s.charge_ticks())));
        let stage = if !self.done[0] && charging { 0 } else if !self.done[1] && cast.bolts.iter().any(|b| (b.body().x - cast.palms[0].palm).len() >= 1.1) { 1 }
            else if !self.done[2] && cast.bursts.iter().any(|b| b.age_ticks >= 2 && !b.impact.hits.is_empty()) { 2 } else { return Ok(()) };
        let name = ["charge", "release", "impact"][stage];
        let (w, h) = self.size;
        let alpha = 1.;
        let player = b.player.as_ref().ok_or("no player for cast capture")?;
        let drawn = fight::you_drawn(b, body, cut_aim, yaw, pitch, alpha, true).ok_or("no pose")?;
        b.fight.as_ref().ok_or("no bandit pose")?.draw(&b.rd, &self.gpu, &b.sword_mesh, alpha);
        let model = sword::mesh_model(b.rd.model(), drawn.sword.0, drawn.sword.1);
        for (part,id) in b.sword_mesh.parts.iter().zip(&b.sword_ids) {
            self.gpu.set_dynamic_visible(*id, cast.has_sword());
            self.gpu.update_dynamic(*id, &part.0, model);
        }
        live_magic::present(&self.gpu, cast, b, Some(&drawn), alpha);
        for (view, first) in [("first",true), ("third",false)] {
            let eye = body.eye(alpha);
            let mut cam = Camera { pos: eye, yaw, pitch, fov_y: 70f32.to_radians() };
            cam.pos = if first { player.clear_collar(player_body::first_eye(eye,yaw,pitch),yaw,&drawn.pose,drawn.feet,drawn.yaw) }
                else { live_magic::chase_eye(ground, eye, &cam, live_magic::shoulder_side(cast)) };
            player.draw(&self.gpu, &drawn.pose, drawn.feet, drawn.yaw, first, false);
            self.gpu.reset_history();
            let mut rgba = self.gpu.capture(&cam, w, h);
            let stem = self.path.file_stem().and_then(|s| s.to_str()).ok_or("invalid cast capture filename")?;
            let out = self.path.with_file_name(format!("{stem}-{view}-{name}.png"));
            gpu::write_png(&out,w,h,&rgba)?;
            println!("kiln: wrote {}",out.display());
            if first && stage == 0 {
                let mut panel = Spellmaker::new(cast)?;
                panel.show(cast);
                hud::stamp(&mut rgba,w,h,&panel.rects(w as f32,h as f32));
                gpu::write_png(&self.path,w,h,&rgba)?;
            }
            if first {
                if let Some(n) = std::env::var("KILN_BENCH").ok().and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 0) {
                    println!("kiln: identical {name} pose, effects on");
                    self.gpu.bench(&cam,w,h,n);
                    self.gpu.set_spell_frame(&gpu::SpellFrame::default());
                    println!("kiln: identical {name} pose, effects off");
                    self.gpu.bench(&cam,w,h,n);
                    live_magic::present(&self.gpu,cast,b,Some(&drawn),alpha);
                }
            }
        }
        self.done[stage] = true;
        Ok(())
    }

    pub fn finish(self) -> Result<(), Box<dyn Error>> {
        if !self.done.iter().all(|x| *x) { return Err(format!("missing cast frames {:?}",self.done).into()); }
        Ok(())
    }
}
