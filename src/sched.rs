//! Preemptive priority round-robin scheduler core for up to `MAX_CPUS` processors. Pure
//! state machine: the arch layer hands it the saved stack pointer of the thread being
//! stopped and gets back that of the thread to resume. Thread `n` (n < MAX_CPUS) is CPU
//! n's idle thread. The caller serialises access.

pub const MAX_THREADS: usize = 64;
pub const MAX_CPUS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Free,
    Ready,
    Running,
    Sleeping(u64),
    /// Waiting for an event; woken by `wake_blocked`, then retries its system call.
    Blocked,
    Dead,
}

#[derive(Clone, Copy, Debug)]
pub struct Thread {
    pub state: State,
    pub prio: u8,
    pub sp: usize,
    pub ran_ticks: u64,
    /// Bit n set: may run on CPU n.
    pub affinity: u8,
}

pub struct Scheduler {
    pub threads: [Thread; MAX_THREADS],
    pub current: [usize; MAX_CPUS],
    pub now: u64,
}

const EMPTY: Thread = Thread {
    state: State::Free,
    prio: 0,
    sp: 0,
    ran_ticks: 0,
    affinity: 0xff,
};

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler {
    pub const fn new() -> Self {
        let mut t = [EMPTY; MAX_THREADS];
        let mut current = [0; MAX_CPUS];
        let mut i = 0;
        while i < MAX_CPUS {
            t[i].state = State::Running;
            t[i].affinity = 1 << i;
            current[i] = i;
            i += 1;
        }
        Scheduler {
            threads: t,
            current,
            now: 0,
        }
    }

    /// Register a ready thread whose initial trap frame is at `sp`. Returns its id.
    pub fn spawn(&mut self, sp: usize, prio: u8, affinity: u8) -> Option<usize> {
        let id = (MAX_CPUS..MAX_THREADS)
            .find(|&i| matches!(self.threads[i].state, State::Free | State::Dead))?;
        self.threads[id] = Thread {
            state: State::Ready,
            prio: prio.max(1),
            sp,
            ran_ticks: 0,
            affinity,
        };
        Some(id)
    }

    fn set_current(&mut self, cpu: usize, s: State) {
        let c = self.current[cpu];
        if c >= MAX_CPUS {
            self.threads[c].state = s;
        }
    }
    pub fn sleep_current(&mut self, cpu: usize, ticks: u64) {
        self.set_current(cpu, State::Sleeping(self.now.saturating_add(ticks.max(1))));
    }
    pub fn block_current(&mut self, cpu: usize) {
        self.set_current(cpu, State::Blocked);
    }
    pub fn exit_current(&mut self, cpu: usize) {
        self.set_current(cpu, State::Dead);
    }
    pub fn wake_blocked(&mut self) {
        for t in self.threads.iter_mut() {
            if t.state == State::Blocked {
                t.state = State::Ready;
            }
        }
    }

    /// One timer tick on `cpu`. Only CPU 0 advances the clock.
    pub fn tick(&mut self, cpu: usize) {
        if cpu == 0 {
            self.now += 1;
        }
        self.threads[self.current[cpu]].ran_ticks += 1;
    }

    /// Save `sp` for the outgoing thread, choose the next, return its saved sp.
    pub fn switch(&mut self, cpu: usize, sp: usize) -> usize {
        let cur = self.current[cpu];
        self.threads[cur].sp = sp;
        if self.threads[cur].state == State::Running {
            self.threads[cur].state = State::Ready;
        }
        for t in self.threads.iter_mut() {
            if let State::Sleeping(d) = t.state
                && d <= self.now
            {
                t.state = State::Ready;
            }
        }
        let can = |t: &Thread| t.state == State::Ready && t.affinity & (1 << cpu) != 0;
        let best = self.threads[MAX_CPUS..]
            .iter()
            .filter(|t| can(t))
            .map(|t| t.prio)
            .max();
        let mut next = cpu;
        if let Some(p) = best {
            for off in 1..=MAX_THREADS {
                let i = (cur + off) % MAX_THREADS;
                if i >= MAX_CPUS && can(&self.threads[i]) && self.threads[i].prio == p {
                    next = i;
                    break;
                }
            }
        }
        self.threads[next].state = State::Running;
        self.current[cpu] = next;
        self.threads[next].sp
    }
}
