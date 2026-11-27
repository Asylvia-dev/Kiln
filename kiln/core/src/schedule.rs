//! Daily packages share the simulation's fixed tick. A route costs its walking distance at
//! the resident's real walking speed. Only linked doors change coordinate spaces.

use crate::m::V3;
use crate::TICK_HZ;

// Skyrim.esm GLOB 0000003A (TimeScale) is 20. Three 60 Hz ticks make one game second.
pub const MINUTE_TICKS: u64 = TICK_HZ as u64 * 60 / 20;
pub const DAILY_TICKS: u64 = 1440 * MINUTE_TICKS;

pub fn tick_at(hour: u8, minute: u8) -> Option<u64> {
    (hour < 24 && minute < 60).then(|| (hour as u64 * 60 + minute as u64) * MINUTE_TICKS)
}

pub fn clock_time(tick: u64) -> (u8, u8) {
    let minute = (tick % DAILY_TICKS) / MINUTE_TICKS;
    ((minute / 60) as u8, (minute % 60) as u8)
}

#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub package: u32,
    pub start: u16,
    pub duration: u16,
}

impl Window {
    fn active(&self, minute: u16) -> bool {
        (minute + 1440 - self.start) % 1440 < self.duration
    }
}

/// Changes of the winning package, in minute order. Inputs retain the actor's priority order.
/// A package that spans midnight is the same activity on both sides of the day boundary.
pub fn switches(windows: &[Window]) -> Result<Vec<(u16, u32)>, String> {
    if windows.iter().any(|w| w.start >= 1440 || w.duration > 1440) {
        return Err("package window outside daily clock".into());
    }
    let winner = |minute| windows.iter().find(|w| w.active(minute)).map(|w| w.package)
        .ok_or_else(|| format!("no daily package at minute {minute}"));
    let mut last = winner(1439)?;
    let mut changes = Vec::new();
    for minute in 0..1440 {
        let current = winner(minute)?;
        if last != current {
            changes.push((minute, current));
            last = current;
        }
    }
    if changes.is_empty() { changes.push((0, last)); }
    Ok(changes)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Waypoint {
    /// Coordinate space (interior CELL or exterior WRLD).
    pub place: u32,
    /// Navmesh coordinates in metres, Z up.
    pub pos: V3,
}

pub struct Stop {
    pub minute: u16,
    pub package: u32,
    /// From the preceding activity's destination to this one's, including both endpoints.
    pub route: Vec<Waypoint>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub package: u32,
    pub waypoint: Waypoint,
    pub travelling: bool,
    /// Unit direction of travel, retained on arrival. Zero for a stationary route.
    pub direction: V3,
    /// Index of the current path point. At rest this is the final point.
    pub leg: u32,
    /// Real simulation ticks since this package became active.
    pub elapsed: u32,
    /// Ticks at the destination. Zero in transit and on the first settled tick.
    pub settled_ticks: u32,
    /// Ticks until the next package begins, including this tick.
    pub until_switch: u32,
}

struct Activity {
    stop: Stop,
    /// Distance from the start to each point. A pair of door markers has equal entries.
    metres: Vec<f64>,
    arrival_direction: V3,
    arrival_tick: u32,
    duration_ticks: u32,
}

pub struct Schedule {
    activities: Vec<Activity>,
    metres_per_tick: f64,
}

impl Schedule {
    pub fn new(stops: Vec<Stop>, speed_mps: f32) -> Result<Self, String> {
        if stops.is_empty() || !speed_mps.is_finite() || speed_mps <= 0.0 {
            return Err("schedule needs an activity and a finite positive walk speed".into());
        }
        let metres_per_tick = f64::from(speed_mps) / f64::from(TICK_HZ);
        let mut previous = stops.last().unwrap().route.last().copied();
        let first_minute = stops[0].minute;
        let mut activities = Vec::with_capacity(stops.len());
        let mut stops = stops.into_iter().peekable();
        while let Some(stop) = stops.next() {
            let end_minute = stops.peek().map_or(first_minute as u32 + 1440, |s| s.minute as u32);
            if stop.minute >= 1440 || end_minute <= stop.minute as u32 {
                return Err("package switches must be distinct, chronological daily minutes".into());
            }
            if stop.route.is_empty() || stop.route.first().copied() != previous {
                return Err(format!("disconnected route for package {:08x}", stop.package));
            }
            if stop.route.iter().any(|p| !p.pos.is_finite()) {
                return Err("nonfinite waypoint".into());
            }
            let mut metres = vec![0.0];
            let mut arrival_direction = V3::ZERO;
            let mut distance = 0.0;
            for pair in stop.route.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if a.place != b.place {
                    arrival_direction = V3::ZERO;
                } else {
                    let delta = b.pos - a.pos;
                    let span = delta.len();
                    if span > 0.0 {
                        distance += f64::from(span);
                        arrival_direction = delta / span;
                    }
                }
                metres.push(distance);
            }
            let duration_ticks = (end_minute - u32::from(stop.minute)) * MINUTE_TICKS as u32;
            let arrival = libm::ceil(distance / metres_per_tick);
            if arrival > f64::from(duration_ticks) {
                return Err(format!("package {:08x} cannot reach its destination before the next activity", stop.package));
            }
            previous = stop.route.last().copied();
            activities.push(Activity { stop, metres, arrival_direction, arrival_tick: arrival as u32, duration_ticks });
        }
        Ok(Self { activities, metres_per_tick })
    }

    /// Sample from absolute game ticks, including during unloaded intervals. The save stores
    /// the time as an integer, so jumping ahead and replaying the individual ticks agree.
    pub fn sample(&self, tick: u64) -> Sample {
        let time = tick % DAILY_TICKS;
        let next = self.activities.partition_point(|a| u64::from(a.stop.minute) * MINUTE_TICKS <= time);
        let i = if next == 0 { self.activities.len() - 1 } else { next - 1 };
        let activity = &self.activities[i];
        let elapsed = ((time + DAILY_TICKS - u64::from(activity.stop.minute) * MINUTE_TICKS) % DAILY_TICKS) as u32;
        let travelled = f64::from(elapsed) * self.metres_per_tick;
        let next = activity.metres.partition_point(|&d| d / self.metres_per_tick <= f64::from(elapsed));
        let index = next - 1;
        let mut waypoint = activity.stop.route[index];
        let travelling = next < activity.metres.len();
        let mut direction = activity.arrival_direction;
        if travelling {
            let delta = activity.stop.route[next].pos - waypoint.pos;
            let span = activity.metres[next] - activity.metres[index];
            direction = delta / span as f32;
            waypoint.pos += delta * ((travelled - activity.metres[index]) / span) as f32;
        }
        Sample {
            package: activity.stop.package, waypoint, travelling, direction, leg: index as u32, elapsed,
            settled_ticks: elapsed.saturating_sub(activity.arrival_tick),
            until_switch: activity.duration_ticks - elapsed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m::v3;

    #[test]
    fn priority_wrap_fallback_and_open_minutes() {
        let w = |package, start, duration| Window { package, start, duration };
        // Early sleep masks the end of the midnight-spanning tavern package. The fallback
        // takes over if nobody has scheduled the three hours after the meal.
        let windows = [w(1, 0, 420), w(2, 420, 60), w(3, 660, 360), w(4, 1020, 480), w(5, 0, 1440)];
        assert_eq!(switches(&windows).unwrap(), [(0, 1), (420, 2), (480, 5), (660, 3), (1020, 4)]);
        assert!(switches(&windows[..4]).is_err());
        assert!(switches(&[w(1, 1440, 1)]).is_err());
        assert_eq!(switches(&[w(1, 1439, 2), w(2, 0, 1440)]).unwrap(), [(1, 2), (1439, 1)]);
        assert!(tick_at(24, 0).is_none() && tick_at(12, 60).is_none());
        assert_eq!(clock_time(tick_at(23, 59).unwrap() + MINUTE_TICKS), (0, 0));
    }

    #[test]
    fn real_time_walk_through_door_and_save_partway_across_midnight() {
        let a = Waypoint { place: 7, pos: v3(0.0, 0.0, 3.0) };
        let door = Waypoint { place: 7, pos: v3(3.0, 4.0, 3.0) };
        let threshold = Waypoint { place: 8, pos: v3(-90.0, 1.0, 0.0) };
        let bed = Waypoint { place: 8, pos: v3(-90.0, 1.0, 4.0) };
        let build = |speed| Schedule::new(vec![
            Stop { minute: 5, package: 10, route: vec![bed, threshold, door, a] },
            Stop { minute: 1439, package: 11, route: vec![a, door, threshold, bed] },
        ], speed).unwrap();
        let schedule = build(1.0);
        let start = tick_at(23, 59).unwrap();
        assert_eq!(schedule.sample(start).waypoint, a);
        assert_eq!(schedule.sample(start + 299).waypoint.place, 7);
        assert_eq!(schedule.sample(start + 300).waypoint, threshold);
        let saved_tick = start + 360;
        let after_load = build(1.0);
        assert_eq!(clock_time(saved_tick), (0, 1));
        assert_eq!(after_load.sample(saved_tick), schedule.sample(saved_tick));
        assert_eq!(after_load.sample(saved_tick).waypoint.pos.z, 1.0);
        let arrived = schedule.sample(start + 540);
        assert_eq!(arrived.waypoint, bed);
        assert!(!arrived.travelling);
        assert_eq!(arrived.direction, V3::Z);
        assert_eq!((arrived.settled_ticks, arrived.until_switch), (0, 540));
        assert_eq!(schedule.sample(saved_tick).settled_ticks, 0);
        let final_tick = schedule.sample(start + 1079);
        assert_eq!((final_tick.settled_ticks, final_tick.until_switch), (539, 1));
        let switched = schedule.sample(start + 1080);
        assert_eq!((switched.package, switched.settled_ticks, switched.until_switch), (10, 0, 258120));
        // Nine metres at seven m/s takes 77.14 ticks. Tick 78 begins the idle pose.
        let fast = build(7.0);
        assert!(fast.sample(start + 77).travelling);
        let first = fast.sample(start + 78);
        assert!(!first.travelling && first.settled_ticks == 0);
        assert_eq!(fast.sample(start + 79).settled_ticks, 1);
        let mut per_tick = saved_tick;
        for _ in 0..DAILY_TICKS { per_tick += 1; }
        assert_eq!(after_load.sample(saved_tick + DAILY_TICKS), schedule.sample(per_tick));
        assert_eq!(after_load.sample(u64::MAX), schedule.sample(u64::MAX % DAILY_TICKS));
    }
}
