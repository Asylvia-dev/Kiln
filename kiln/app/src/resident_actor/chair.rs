//! Furniture-local pose and extracted motion. Schedule time drives the complete cycle,
//! including an arrival or departure first observed from another cell.
use super::Activity;
use glam::{Vec2, Vec3};
use kiln_formats::{bsa::Archives, UNIT_M};

struct Bindings {
    generators: String,
    offsets: String,
}

impl Bindings {
    fn load(arch: &Archives, female: bool) -> Result<Self, String> {
        let actor = if female { "defaultfemale" } else { "defaultmale" };
        let text = |path: String| -> Result<String, String> {
            let bytes = arch.read(&path).map_err(|e| e.to_string())?.ok_or_else(|| format!("missing {path}"))?;
            String::from_utf8(bytes).map(|s| s.replace('\r', "")).map_err(|e| format!("{path}: {e}"))
        };
        Ok(Self {
            generators: text(format!(r"meshes\animationdata\{actor}.txt"))?,
            offsets: text(format!(r"meshes\animationdata\boundanims\anims_{actor}.txt"))?,
        })
    }

    fn generator(&self, name: &str) -> Result<std::str::Lines<'_>, String> {
        let mut lines = self.generators.lines();
        lines.find(|n| n.eq_ignore_ascii_case(name)).ok_or_else(|| format!("missing {name} generator"))?;
        Ok(lines)
    }

    fn record(&self, name: &str) -> Result<std::str::Lines<'_>, String> {
        let id = self.generator(name)?.next().ok_or("missing animation binding")?;
        self.offsets
            .split("\n\n")
            .map(str::lines)
            .find_map(|mut r| (r.next() == Some(id)).then_some(r))
            .ok_or_else(|| format!("missing {name} root motion"))
    }
}

struct Root {
    seconds: f32,
    positions: Vec<(f32, Vec2)>,
    turns: Vec<(f32, f32)>,
}

impl Root {
    fn load(bindings: &Bindings, name: &str) -> Result<Self, String> {
        let mut r = bindings.record(name)?;
        let seconds: f32 = r.next().and_then(|v| v.parse().ok()).ok_or("invalid root duration")?;
        fn keys<const N: usize>(lines: &mut std::str::Lines<'_>) -> Result<Vec<[f32; N]>, String> {
            let count: usize = lines.next().and_then(|s| s.parse().ok()).ok_or("missing root keys")?;
            if count == 0 || count > 4096 {
                return Err("invalid root key count".into());
            }
            let mut keys = Vec::with_capacity(count);
            for _ in 0..count {
                let mut fields = lines.next().ok_or("missing root key")?.split_whitespace();
                let mut row = [0.0; N];
                for x in &mut row {
                    *x = fields
                        .next()
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| v.is_finite())
                        .ok_or("bad root key")?;
                }
                if fields.next().is_some() {
                    return Err("extra root key fields".into());
                }
                keys.push(row);
            }
            if keys.windows(2).any(|w| w[0][0] >= w[1][0]) {
                return Err("unordered root keys".into());
            }
            Ok(keys)
        }
        let positions: Vec<_> =
            keys::<4>(&mut r)?.into_iter().map(|[t, x, y, _]| (t, Vec2::new(x, y) * UNIT_M)).collect();
        let turns: Vec<_> = keys::<5>(&mut r)?.into_iter().map(|[t, _, _, z, w]| (t, 2. * z.atan2(w))).collect();
        if !(seconds > 0. && seconds.is_finite()) || (positions.last().unwrap().0 - seconds).abs() > 0.001 {
            return Err(format!("invalid {name} motion duration"));
        }
        Ok(Self { seconds, positions, turns })
    }

    fn pos(&self, t: f32) -> Vec2 {
        sample(&self.positions, t, Vec2::ZERO, Vec2::lerp)
    }
    fn yaw(&self, t: f32) -> f32 {
        sample(&self.turns, t, 0., |a, b, u| a + (b - a) * u)
    }
}

fn sample<T: Copy>(keys: &[(f32, T)], time: f32, zero: T, mix: impl Fn(T, T, f32) -> T) -> T {
    let i = keys.partition_point(|&(t, _)| t <= time);
    let (start, a) = if i == 0 { (0., zero) } else { keys[i - 1] };
    let Some(&(end, b)) = keys.get(i) else { return a };
    mix(a, b, ((time - start) / (end - start)).clamp(0., 1.))
}

pub(crate) fn walk_cycle(arch: &Archives, female: bool) -> Result<(f32, f32), String> {
    let root = Root::load(&Bindings::load(arch, female)?, "MT_WalkForward")?;
    let metres = root.pos(root.seconds).length();
    if metres <= 0. {
        return Err("walk clip has no stride".into());
    }
    Ok((metres, root.seconds))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChairTake {
    Enter,
    Exit,
    Eat,
    Rest,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChairFrame {
    pub(super) take: ChairTake,
    pub(super) seconds: f32,
    /// Backless bench with no authored behind-entry take. Blend the standing and
    /// sitting poses on its permitted rear approach (the behavior has an instant sit).
    pub(super) upright: f32,
    /// At the front chair's seated boundary the two authored takes have different
    /// arm poses. This crossfade depends only on schedule time, including after load.
    pub(super) other: Option<(ChairTake, f32, f32)>,
    pub(super) bite: bool,
}

pub(crate) struct ChairMotion {
    enter: Root,
    exit: Root,
    meal_ticks: u32,
    bite_tick: u32,
}

impl ChairMotion {
    pub(crate) fn load(arch: &Archives, female: bool) -> Result<Self, String> {
        let bindings = Bindings::load(arch, female)?;
        let meal = "ChairEatingIdleVar1";
        let seconds = Root::load(&bindings, meal)?.seconds;
        let bite: f32 = bindings
            .generator(meal)?
            .take_while(|line| !line.is_empty())
            .find_map(|line| line.strip_prefix("SoundPlay:")?.parse().ok())
            .ok_or("missing seated bite event")?;
        let enter = Root::load(&bindings, "Chair_FrontEnterVar1")?;
        let exit = Root::load(&bindings, "Chair_FrontExit")?;
        let meal_ticks = (seconds * 60.).round() as u32;
        if meal_ticks == 0
            || !(0.0..seconds).contains(&bite)
            || [&enter, &exit].iter().any(|c| c.pos(c.seconds).y <= 0.)
        {
            return Err("invalid chair animation bindings".into());
        }
        Ok(Self { enter, exit, meal_ticks, bite_tick: (bite * 60.).round() as u32 })
    }

    pub(crate) fn pose_at(
        &self,
        approach: Vec3,
        seat: Vec3,
        seat_yaw: f32,
        approach_yaw: f32,
        elapsed: u32,
        ticks_left: u32,
        meal: bool,
    ) -> (Vec3, f32, Activity) {
        // These HKX clips place the soles on the ground and the hips directly over
        // the furniture marker. Its Z marks the seating surface, not the model root.
        let anchor = seat.with_y(approach.y);
        let entering = elapsed as f32 / 60.;
        let left = ticks_left as f32 / 60.;
        let rear = (seat_yaw - approach_yaw).cos() > 0.;
        let base = if meal { ChairTake::Eat } else { ChairTake::Rest };
        if entering >= self.enter.seconds && left >= self.exit.seconds {
            let seconds = entering - self.enter.seconds;
            let other =
                (!rear && seconds < 0.18).then_some((ChairTake::Enter, self.enter.seconds, 1. - seconds / 0.18));
            let bite = meal && ((seconds * 60.).round() as u32) % self.meal_ticks == self.bite_tick;
            return (anchor, seat_yaw, Activity::Chair(ChairFrame { take: base, seconds, upright: 0., other, bite }));
        }
        let exit = left < self.exit.seconds;
        let (curve, from, to, start_yaw, t, take) = if exit {
            (&self.exit, anchor, approach, seat_yaw, self.exit.seconds - left, ChairTake::Exit)
        } else {
            (&self.enter, approach, anchor, approach_yaw, entering, ChairTake::Enter)
        };
        let p = curve.pos(t);
        let end = curve.pos(curve.seconds);
        let u = (p.y / end.y).clamp(0., 1.);
        let mut origin = from.lerp(to, u);
        let mut yaw = start_yaw;
        let frame = if rear {
            let w = (t / curve.seconds).clamp(0., 1.);
            let s = w * w * (3. - 2. * w);
            ChairFrame {
                take: base,
                seconds: if exit { entering - self.enter.seconds } else { 0. },
                upright: if exit { s } else { 1. - s },
                other: None,
                bite: false,
            }
        } else {
            // The authored forward root distance is fitted to the actual NAVM approach.
            // Preserve its lateral step and its yaw curve; endpoints meet both markers.
            origin += Vec3::new(yaw.cos(), 0., -yaw.sin()) * (p.x - u * end.x);
            yaw += curve.yaw(t);
            let other = (exit && t < 0.18).then_some((base, entering - self.enter.seconds, 1. - t / 0.18));
            ChairFrame { take, seconds: t, upright: 0., other, bite: false }
        };
        (origin, yaw, Activity::Chair(frame))
    }
}
