use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[link(name = "kernel32")]
extern "system" {
    fn RtlCaptureStackBackTrace(skip: u32, capture: u32, frames: *mut usize, hash: *mut u32) -> u16;
    fn GetModuleHandleW(module: *const u16) -> usize;
}

const DEPTH: usize = 9;
struct Site { hash: AtomicUsize, count: AtomicUsize, baseline: AtomicUsize, pc: [AtomicUsize; DEPTH] }
static SITES: [Site; 255] = [const { Site { hash: AtomicUsize::new(0), count: AtomicUsize::new(0),
    baseline: AtomicUsize::new(0), pc: [const { AtomicUsize::new(0) }; DEPTH] } }; 255];
static SIZE: AtomicUsize = AtomicUsize::new(0);

pub(super) fn enable(size: usize) { SIZE.store(size, Relaxed); }

#[inline(never)]
pub(super) fn add(size: usize) -> u8 {
    if size == 0 || SIZE.load(Relaxed) != size { return 0; }
    let mut frames = [0usize; DEPTH];
    unsafe { RtlCaptureStackBackTrace(1, DEPTH as u32, frames.as_mut_ptr(), std::ptr::null_mut()); }
    let hash = frames.iter().fold(5381usize, |h, pc| h.wrapping_mul(33) ^ pc) | 1;
    for offset in 0..SITES.len() {
        let idx = (hash % SITES.len() + offset) % SITES.len();
        let site = &SITES[idx];
        if site.hash.compare_exchange(0, hash, Relaxed, Relaxed).is_ok() {
            for (dst, src) in site.pc.iter().zip(frames) { dst.store(src, Relaxed); }
        }
        if site.hash.load(Relaxed) == hash {
            site.count.fetch_add(1, Relaxed);
            return (idx + 1) as u8;
        }
    }
    0
}

pub(super) fn remove(tag: u8) {
    if tag > 0 { SITES[tag as usize - 1].count.fetch_sub(1, Relaxed); }
}

pub(super) fn report(sample: usize) {
    if SIZE.load(Relaxed) == 0 { return; }
    let base = unsafe { GetModuleHandleW(std::ptr::null()) };
    for (idx, site) in SITES.iter().enumerate() {
        if site.hash.load(Relaxed) == 0 { continue; }
        let count = site.count.load(Relaxed);
        if sample == 1 { site.baseline.store(count, Relaxed); }
        let delta = count as isize - site.baseline.load(Relaxed) as isize;
        if count != 0 || delta != 0 {
            let pc: [usize; DEPTH] = std::array::from_fn(|i| site.pc[i].load(Relaxed).wrapping_sub(base));
            println!("road stack: {idx} live {count} change {delta} {:x?}", pc);
        }
    }
}
