//! The screen (virtio-gpu, 2D only) and touch input (virtio-input tablet). Both are
//! polled. Requires the kernel lock, or single-CPU boot.
use super::virtio::{self, BUFFERS, DEVICE_WRITES, NEXT, QSIZE, Queue};
use crate::mm::{self as memory, vmm};
use core::ptr::{read_volatile, write_volatile};
use nebula_core::error::{KernelError, Result};
use nebula_core::fdt::BootInfo;
use nebula_core::frame::PAGE;
use nebula_core::touch::{Queue as Touches, Touch, Tracker};

const GPU: u32 = 16;
const INPUT: u32 = 18;
const REQUEST: usize = 2048;
const RESPONSE: usize = 3072;
const MAX_SIDE: u32 = 1280;

const GET_DISPLAY_INFO: u32 = 0x100;
const RESOURCE_CREATE_2D: u32 = 0x101;
const SET_SCANOUT: u32 = 0x103;
const RESOURCE_FLUSH: u32 = 0x104;
const TRANSFER_TO_HOST_2D: u32 = 0x105;
const RESOURCE_ATTACH_BACKING: u32 = 0x106;
const OK_NODATA: u32 = 0x1100;
const OK_DISPLAY_INFO: u32 = 0x1101;
/// Bytes B, G, R, unused in memory: a `0x00RRGGBB` word on a little-endian CPU.
const FORMAT_B8G8R8X8: u32 = 2;

struct Screen {
    queue: Queue,
    width: u32,
    height: u32,
    pixels: usize,
    input: Option<(Queue, Tracker)>,
    touches: Touches,
}

static mut SCREEN: Option<Screen> = None;

fn screen() -> Option<&'static mut Screen> {
    // SAFETY: serialised by the caller as documented.
    unsafe { (*(&raw mut SCREEN)).as_mut() }
}

/// Send one command made of little-endian words and return the response type.
fn command(q: &mut Queue, words: &[u32]) -> Option<u32> {
    let (req, resp) = (q.page + REQUEST, q.page + RESPONSE);
    // SAFETY: both areas are inside the queue frame and the device is idle.
    unsafe {
        core::ptr::write_bytes(req as *mut u8, 0, 24);
        write_volatile(req as *mut u32, words[0]);
        for (i, &w) in words[1..].iter().enumerate() {
            write_volatile((req + 24 + i * 4) as *mut u32, w);
        }
        write_volatile(resp as *mut u32, 0);
    }
    q.describe(0, req, 24 + (words.len() as u32 - 1) * 4, NEXT, 1);
    q.describe(1, resp, 1024, DEVICE_WRITES, 0);
    q.offer(0);
    q.notify();
    for _ in 0..100_000_000u32 {
        if q.take().is_some() {
            // SAFETY: the device has handed the response back.
            return Some(unsafe { read_volatile(resp as *const u32) });
        }
        core::hint::spin_loop();
    }
    None
}

fn ok(q: &mut Queue, words: &[u32]) -> Option<()> {
    (command(q, words)? == OK_NODATA).then_some(())
}

fn start_screen(mut q: Queue) -> Option<Screen> {
    if command(&mut q, &[GET_DISPLAY_INFO])? != OK_DISPLAY_INFO {
        return None;
    }
    // Scanout 0: rectangle (x, y, width, height) straight after the header.
    // SAFETY: inside the response just received.
    let (w, h) = unsafe {
        (
            read_volatile((q.page + RESPONSE + 32) as *const u32),
            read_volatile((q.page + RESPONSE + 36) as *const u32),
        )
    };
    let side = |v: u32, or: u32| if (64..=MAX_SIDE).contains(&v) { v } else { or };
    let (width, height) = (side(w, 480), side(h, 800));
    let bytes = width as u64 * height as u64 * 4;
    let pixels = memory::frames().alloc_contig(bytes.div_ceil(PAGE) as usize)?;
    // SAFETY: frames just allocated for the framebuffer.
    unsafe { core::ptr::write_bytes(pixels as usize as *mut u8, 0, bytes as usize) };
    ok(
        &mut q,
        &[RESOURCE_CREATE_2D, 1, FORMAT_B8G8R8X8, width, height],
    )?;
    let (lo, hi) = (pixels as u32, (pixels >> 32) as u32);
    ok(
        &mut q,
        &[RESOURCE_ATTACH_BACKING, 1, 1, lo, hi, bytes as u32, 0],
    )?;
    ok(&mut q, &[SET_SCANOUT, 0, 0, width, height, 0, 1])?;
    Some(Screen {
        queue: q,
        width,
        height,
        pixels: pixels as usize,
        input: None,
        touches: Touches::new(),
    })
}

fn start_input(mut q: Queue, width: u32, height: u32) -> (Queue, Tracker) {
    for i in 0..QSIZE {
        let buffer = q.page + BUFFERS + i as usize * 8;
        q.describe(i, buffer, 8, DEVICE_WRITES, 0);
        q.offer(i);
    }
    q.notify();
    (q, Tracker::new(width, height))
}

fn find(info: &BootInfo, id: u32) -> Option<Queue> {
    let base = info.virtio[..info.virtio_count]
        .iter()
        .filter(|&&a| a < crate::arch::RAM_BASE)
        .map(|&a| a as usize)
        .find(|&a| virtio::device_id(a) == Some(id))?;
    Queue::start(base, memory::zeroed_frame()? as usize)
}

/// Returns the screen size if there is a display, and whether it has touch input.
pub fn init(info: &BootInfo) -> Option<(u32, u32, bool)> {
    let mut s = start_screen(find(info, GPU)?)?;
    s.input = find(info, INPUT).map(|q| start_input(q, s.width, s.height));
    let result = (s.width, s.height, s.input.is_some());
    // SAFETY: single-CPU boot.
    unsafe { *(&raw mut SCREEN) = Some(s) };
    Some(result)
}

/// `width << 16 | height`.
pub fn size() -> Option<usize> {
    screen().map(|s| (s.width << 16 | s.height) as usize)
}

/// Copy a rectangle of the caller's screen-sized pixel buffer at `source` to the screen.
pub fn blit(source: u64, x: u32, y: u32, w: u32, h: u32) -> Result<()> {
    let s = screen().ok_or(KernelError::Invalid)?;
    if w == 0 || h == 0 || x >= s.width || y >= s.height || w > s.width - x || h > s.height - y {
        return Err(KernelError::Invalid);
    }
    for row in y..y + h {
        let offset = (row as usize * s.width as usize + x as usize) * 4;
        // SAFETY: the rectangle was checked against the framebuffer size.
        let line = unsafe {
            core::slice::from_raw_parts_mut((s.pixels + offset) as *mut u8, w as usize * 4)
        };
        let from = source
            .checked_add(offset as u64)
            .ok_or(KernelError::Invalid)?;
        vmm::copy_in(from, line)?;
    }
    present(s, x, y, w, h).ok_or(KernelError::Io)
}

/// Copy a rectangle of the framebuffer to the host and show it.
fn present(s: &mut Screen, x: u32, y: u32, w: u32, h: u32) -> Option<()> {
    let offset = (y * s.width + x) * 4;
    ok(
        &mut s.queue,
        &[TRANSFER_TO_HOST_2D, x, y, w, h, offset, 0, 1, 0],
    )?;
    ok(&mut s.queue, &[RESOURCE_FLUSH, x, y, w, h, 1, 0])
}

/// The framebuffer itself, for the kernel's own messages: pixels, width, height.
pub fn surface() -> Option<(&'static mut [u32], usize, usize)> {
    let s = screen()?;
    let (w, h) = (s.width as usize, s.height as usize);
    // SAFETY: the framebuffer frames hold width * height pixels and stay allocated. The
    // kernel draws into them only while programs are not (boot, or after a fatal error).
    let pixels = unsafe { core::slice::from_raw_parts_mut(s.pixels as *mut u32, w * h) };
    Some((pixels, w, h))
}

pub fn flush_all() {
    if let Some(s) = screen() {
        let (w, h) = (s.width, s.height);
        // A screen that stopped answering cannot be reported on the screen.
        let _ = present(s, 0, 0, w, h);
    }
}

/// Move what the input device has reported into the touch queue.
fn pump(s: &mut Screen, now: u64) {
    let Some((q, tracker)) = s.input.as_mut() else {
        return;
    };
    // Bounded, so a device that never stops talking cannot hold the kernel.
    for _ in 0..QSIZE * 4 {
        let Some(i) = q.take() else {
            break;
        };
        let at = q.page + BUFFERS + i as usize * 8;
        // SAFETY: the device has handed this event buffer back.
        let (kind, code, value) = unsafe {
            (
                read_volatile(at as *const u16),
                read_volatile((at + 2) as *const u16),
                read_volatile((at + 4) as *const u32),
            )
        };
        q.offer(i);
        q.notify();
        if let Some(t) = tracker.event(kind, code, value) {
            s.touches.push(t, now);
        }
    }
}

/// The next touch, if one is waiting.
pub fn touch(now: u64) -> Option<Touch> {
    let s = screen()?;
    pump(s, now);
    s.touches.pop()
}

/// See `SYS_HELD`.
pub fn held(area: (u32, u32, u32, u32), now: u64) -> u64 {
    screen().map_or(0, |s| {
        pump(s, now);
        s.touches.held(area, now)
    })
}
