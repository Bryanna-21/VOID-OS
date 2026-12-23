//! First-fit kernel heap with coalescing. The caller provides the backing region and
//! serialises access.
use core::alloc::Layout;
use core::ptr::null_mut;

#[repr(C)]
struct Block {
    size: usize,
    next: *mut Block,
}

/// Every block size and address is a multiple of this.
const UNIT: usize = 2 * size_of::<Block>();

pub struct Heap {
    head: *mut Block,
    free: usize,
}

// SAFETY: the raw pointers only refer to the heap's own region; users lock around it.
unsafe impl Send for Heap {}

fn round(n: usize, to: usize) -> Option<usize> {
    n.checked_add(to - 1).map(|v| v & !(to - 1))
}

impl Default for Heap {
    fn default() -> Self {
        Self::empty()
    }
}

impl Heap {
    pub const fn empty() -> Self {
        Heap {
            head: null_mut(),
            free: 0,
        }
    }

    /// # Safety
    /// `start..start+len` must be writable memory owned exclusively by this heap.
    pub unsafe fn init(&mut self, start: *mut u8, len: usize) {
        let pad = start.align_offset(UNIT);
        if len < pad + UNIT {
            return;
        }
        let size = (len - pad) & !(UNIT - 1);
        // SAFETY: aligned and inside the caller's region.
        unsafe {
            let b = start.add(pad) as *mut Block;
            b.write(Block {
                size,
                next: null_mut(),
            });
            self.head = b;
        }
        self.free = size;
    }

    pub fn free_bytes(&self) -> usize {
        self.free
    }

    pub fn alloc(&mut self, layout: Layout) -> *mut u8 {
        let align = layout.align().max(UNIT);
        let Some(need) = round(layout.size().max(1), UNIT) else {
            return null_mut();
        };
        let mut link: *mut *mut Block = &mut self.head;
        // SAFETY: the list only holds blocks inside the region, linked by this module.
        unsafe {
            while !(*link).is_null() {
                let b = *link;
                let (start, size, next) = (b as usize, (*b).size, (*b).next);
                let Some(at) = round(start, align) else { break };
                let front = at - start;
                if front.checked_add(need).is_some_and(|n| n <= size) {
                    let back = size - front - need;
                    let mut rest = next;
                    if back > 0 {
                        let t = (at + need) as *mut Block;
                        t.write(Block { size: back, next });
                        rest = t;
                    }
                    if front > 0 {
                        (*b).size = front;
                        (*b).next = rest;
                    } else {
                        *link = rest;
                    }
                    self.free -= need;
                    return at as *mut u8;
                }
                link = &mut (*b).next;
            }
        }
        null_mut()
    }

    /// # Safety
    /// `ptr` must come from `alloc` on this heap with the same `layout`, not yet freed.
    pub unsafe fn dealloc(&mut self, ptr: *mut u8, layout: Layout) {
        let size = round(layout.size().max(1), UNIT).unwrap_or(0);
        let new = ptr as *mut Block;
        // SAFETY: the list is address-ordered; `new` is a block we handed out.
        unsafe {
            let mut prev: *mut Block = null_mut();
            let mut next = self.head;
            while !next.is_null() && next < new {
                prev = next;
                next = (*next).next;
            }
            new.write(Block { size, next });
            if !next.is_null() && new as usize + size == next as usize {
                (*new).size += (*next).size;
                (*new).next = (*next).next;
            }
            if prev.is_null() {
                self.head = new;
            } else if prev as usize + (*prev).size == new as usize {
                (*prev).size += (*new).size;
                (*prev).next = (*new).next;
            } else {
                (*prev).next = new;
            }
        }
        self.free += size;
    }
}
