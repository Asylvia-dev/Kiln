//! How the simulation names a reference for the length of a session: a character, a
//! container, a door, anything the records place in the world or the game makes while playing.
//!
//! An id comes from what the reference is, never from when it was loaded. A placed
//! reference keeps the number its records give it. One made while playing takes the next
//! serial from a counter that is part of the saved simulation. Order, tie-breaks and each
//! reference's random numbers follow the id, so the same inputs give the same bits
//! whichever cell streamed in first. Two machines agree on ids when they run the same
//! load order. Nothing here reaches a file: the app turns an id into the owning plugin
//! and local number at the save boundary.

const MADE: u64 = 1 << 63;

/// Sorts placed references first, by space and then number, then made ones by serial.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RefId(u64);

impl RefId {
    /// A reference the records place. `space` says whose numbering `number` belongs to:
    /// the app gives each source of records one space.
    pub const fn placed(space: u8, number: u32) -> Self {
        Self((space as u64) << 32 | number as u64)
    }

    /// The space and number of a placed reference.
    pub const fn as_placed(self) -> Option<(u8, u32)> {
        if self.0 & MADE != 0 { None } else { Some(((self.0 >> 32) as u8, self.0 as u32)) }
    }

    /// The serial of a reference made while playing.
    pub const fn serial(self) -> Option<u64> {
        if self.0 & MADE != 0 { Some(self.0 & !MADE) } else { None }
    }

    /// The start of a random stream that belongs to this reference alone, for one purpose.
    /// `game` is the seed a new game picks and every save of it keeps. Seeding from the id
    /// keeps an actor's choices the same whatever loaded around it. Changing this function
    /// changes simulation results.
    pub const fn seed(self, game: u32, purpose: Purpose) -> u32 {
        let z = mix(mix(self.0) ^ ((game as u64) << 32 | purpose as u64));
        (z ^ (z >> 32)) as u32
    }
}

/// What a reference's random stream is for. Two callers that share a purpose share a
/// stream, so every use is named here. Add new ones at the end and never renumber: the
/// numbers are part of simulation results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A fighter's decisions.
    Combat = 1,
    /// A caster's spell variation.
    Casting = 2,
    /// Which entry of a leveled list this reference becomes, and what it carries.
    Leveled = 3,
}

// The splitmix64 finalizer: integer operations only, the same bits everywhere.
const fn mix(z: u64) -> u64 {
    let z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Hands out ids for references made while playing. It is simulation state: advance it
/// only on a tick, in an order the simulation decides, and save `next` with the game.
/// A serial is never handed out twice, so an old id can't come to mean something new.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Made {
    next: u64,
}

impl Made {
    /// Continue from a saved counter. A value no counter could have reached is refused.
    pub const fn resume(next: u64) -> Option<Self> {
        if next & MADE != 0 { None } else { Some(Self { next }) }
    }

    /// What a save stores.
    pub const fn next(&self) -> u64 {
        self.next
    }

    /// The id of a restored reference, if this counter handed out its serial.
    pub const fn restore(&self, serial: u64) -> Option<RefId> {
        if serial < self.next { Some(RefId(MADE | serial)) } else { None }
    }

    /// A new id, or nothing once every serial is spent.
    pub fn make(&mut self) -> Option<RefId> {
        if self.next & MADE != 0 { return None; }
        let id = RefId(MADE | self.next);
        self.next += 1;
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_follows_identity_not_arrival() {
        let mut made = Made::default();
        let (first, second) = (made.make().unwrap(), made.make().unwrap());
        let mut ids = [second, RefId::placed(1, 2), first, RefId::placed(0, 0xff00_0001), RefId::placed(0, 0x14)];
        ids.sort();
        assert_eq!(ids, [RefId::placed(0, 0x14), RefId::placed(0, 0xff00_0001), RefId::placed(1, 2), first, second]);
    }

    #[test]
    fn placed_and_made_ids_never_meet() {
        for (space, number) in [(0, 0), (0, u32::MAX), (u8::MAX, u32::MAX)] {
            let id = RefId::placed(space, number);
            assert_eq!((id.as_placed(), id.serial()), (Some((space, number)), None));
        }
        let mut made = Made::resume(7).unwrap();
        let id = made.make().unwrap();
        assert_eq!((id.as_placed(), id.serial(), made.next()), (None, Some(7), 8));
        assert_eq!(made.restore(7), Some(id));
        assert_eq!(made.restore(8), None);
    }

    #[test]
    fn a_counter_never_repeats_or_wraps() {
        assert!(Made::resume(MADE).is_none());
        let mut made = Made::resume(MADE - 1).unwrap();
        assert_eq!(made.make().unwrap().serial(), Some(MADE - 1));
        assert_eq!(made.make(), None);
        assert_eq!(made.make(), None);
    }

    #[test]
    fn each_reference_session_and_purpose_has_its_own_stream() {
        let embry = RefId::placed(0, 0x3550c);
        let seeds = [
            embry.seed(1, Purpose::Combat),
            embry.seed(1, Purpose::Casting),
            embry.seed(2, Purpose::Combat),
            RefId::placed(1, 0x3550c).seed(0, Purpose::Combat),
            RefId::placed(0, 0x3550c).seed(0, Purpose::Combat),
            Made::default().make().unwrap().seed(1, Purpose::Combat),
        ];
        for (i, a) in seeds.iter().enumerate() {
            assert!(seeds[i + 1..].iter().all(|b| a != b), "{seeds:x?}");
        }
        // Simulation results depend on these bits. A change here is a change to every replay.
        assert_eq!(embry.seed(1, Purpose::Combat), 0xc0b6_0e1d);
    }
}
