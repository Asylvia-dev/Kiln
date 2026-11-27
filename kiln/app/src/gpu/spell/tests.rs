use super::*;

#[test]
#[ignore = "checks installed Fireball and Ice Spike art and requires a GPU"]
fn installed_spell_depth_and_light() {
    let data = crate::world::find_data_dir(None).unwrap();
    let session = crate::world::SkyrimFiles::open(&data).unwrap();
    let index = &session.index;
    let archives = &session.assets;
    let records = MagicRecords::read_merged(&index).unwrap();
    let fire = crate::magic_data::ingredient(&records, "Fireball", "FireDamageFFAimedArea").unwrap();
    let frost = crate::magic_data::ingredient(&records, "IceSpike", "FrostDamageFFAimed").unwrap();
    let effects = [fire.effect, frost.effect];
    let instance = wgpu::Instance::new(&Default::default());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let mut gpu = Gpu::new(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb);
    for projectile in [fire.missile.form, frost.missile.form] {
        gpu.load_spell_art(&index, &archives, &records, &effects, projectile).unwrap();
        assert!(!gpu.spells.art[&Art::Projectile(projectile)].is_empty());
    }
    for e in effects { assert!(!gpu.spells.art[&Art::Cast(e.id)].is_empty()); }
    assert!(!gpu.spells.art[&Art::Explosion(fire.effect.id)].is_empty());

    let wall = [[-4., -4., -2.], [4., -4., -2.], [4., 4., -2.], [-4., 4., -2.]]
        .map(|pos| Vertex { pos, normal: [0., 0., 1.], uv: [0.; 2], color: [255; 4] });
    let grey = TexData { width: 1, height: 1, format: Format::Rgba8, levels: vec![vec![110, 110, 110, 255]] };
    gpu.add_dynamic(&wall, &[0,1,2,0,2,3], &grey, None, true);
    let camera = Camera { pos: Vec3::ZERO, yaw: 0.0, pitch: 0.0, fov_y: 1.0 };
    let capture = |frame: &SpellFrame| {
        gpu.set_spell_frame(frame);
        gpu.frame.set(0);
        gpu.capture(&camera, 160, 120)
    };
    let baseline = capture(&SpellFrame::default());
    let changed = |pixels: &[u8]| baseline.chunks_exact(4).zip(pixels.chunks_exact(4))
        .filter(|(a,b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 4)).count();
    let missile = |depth, velocity: Vec3| {
        let mut frame = SpellFrame::default();
        let center = Vec3::new(0., 0., depth);
        frame.flight(center - velocity * 0.1, center, 1., 0.16, fire.missile.form, &effects, 177);
        frame.lights.clear();
        frame.sprites.clear(); // Isolate the installed NIF and its DDS from all procedural art.
        frame
    };
    let side_view = capture(&missile(-1.4, -Vec3::X));
    let front = changed(&side_view);
    let behind = changed(&capture(&missile(-3.0, -Vec3::X)));
    assert!(front > 20 && behind == 0, "model-only pixels in front {front}, behind wall {behind}");

    let footprint = |pixels: &[u8]| {
        let (mut lo, mut hi) = (glam::IVec2::new(160,120), glam::IVec2::ZERO);
        for (i, (a,b)) in baseline.chunks_exact(4).zip(pixels.chunks_exact(4)).enumerate() {
            if (0..3).any(|k| a[k].abs_diff(b[k]) > 16) {
                let xy = glam::IVec2::new(i as i32 % 160, i as i32 / 160);
                lo = lo.min(xy);
                hi = hi.max(xy);
            }
        }
        (hi-lo+glam::IVec2::ONE).max(glam::IVec2::ZERO)
    };
    let side = footprint(&side_view);
    let end = footprint(&capture(&missile(-1.4, -Vec3::Z)));
    let oblique = footprint(&capture(&missile(-1.4, Vec3::new(-0.8,0.,-0.6))));
    assert!(side.x > side.y*2 && oblique.x > oblique.y*2, "level missile side {side}, oblique {oblique}");
    assert!(end.x >= 4 && end.y >= 4 && end.y < end.x*2 && end.x < end.y*2, "end-on head {end}");
    println!("installed projectile footprint: end {end}, side {side}, oblique {oblique} px");

    let mut impact = SpellFrame::default();
    impact.impact(Vec3::new(0., 0., -2.), -Vec3::Z, 0.05, &effects, 177);
    impact.models.clear();
    impact.sprites.clear();
    let lit = changed(&capture(&impact));
    assert!(lit > 100, "impact light alone changed {lit} wall pixels");
    println!("spell proof: installed model {front} visible pixels, {behind} occluded, {lit} pixels lit by impact alone");
}
