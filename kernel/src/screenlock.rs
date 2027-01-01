//! Keeps the screen lock's PIN in `sys/lock`. No program can read or write that file; the
//! `LOCK_*` calls are the only way to it. Every call holds the kernel lock.
use crate::arch;
use crate::drivers::rtc;
use crate::fs::storage;
use core::sync::atomic::{AtomicU64, Ordering::SeqCst};
use nebula_core::abi::LOCK_FILE;
use nebula_core::error::{KernelError, Result};
use nebula_core::pinlock::{self, RECORD, Record};
use nebula_core::sha256;
use nebula_fs::FsError;

/// Ticks in a second.
const HZ: u64 = 100;
/// The tick before which no PIN is looked at; 0 while it has not been worked out. It is
/// not saved: after a restart the whole wait is served again.
static READY_AT: AtomicU64 = AtomicU64::new(0);

/// The saved record, or `None` if no PIN is set. An unreadable or damaged file is an
/// error, never "no PIN": the screen stays locked.
fn load() -> Result<Option<Record>> {
    let fs = storage::fs();
    let file = match fs.lookup(LOCK_FILE) {
        Ok(f) => f,
        Err(FsError::NotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if fs.size(file)? != RECORD as u64 {
        return Err(KernelError::Io);
    }
    let mut bytes = [0; RECORD];
    if fs.read(file, 0, &mut bytes)? != RECORD {
        return Err(KernelError::Io);
    }
    Record::parse(&bytes).map(Some).ok_or(KernelError::Io)
}

/// Overwrite the record in place, which never leaves the file shorter than a record.
fn store(path: &[u8], record: Record) -> Result<()> {
    let fs = storage::fs();
    let file = fs.create(path)?;
    if fs.write(file, 0, &record.to_bytes())? != RECORD {
        return Err(KernelError::NoSpace);
    }
    fs.flush()?;
    Ok(())
}

pub fn is_set() -> Result<bool> {
    load().map(|r| r.is_some())
}

/// Seconds still to wait before a PIN is looked at.
fn wait_of(record: &Record, now: u64) -> u64 {
    let owed = pinlock::wait_after(record.failures);
    if owed == 0 {
        return 0;
    }
    let mut at = READY_AT.load(SeqCst);
    if at == 0 {
        at = now + owed * HZ;
        READY_AT.store(at, SeqCst);
    }
    at.saturating_sub(now).div_ceil(HZ)
}

pub fn wait(now: u64) -> Result<u64> {
    Ok(load()?.map_or(0, |r| wait_of(&r, now)))
}

/// Succeeds if `pin` is right, or if none is set and `pin` is empty. A try is counted on
/// disk before it is judged, so that cutting the power gives no free guess.
pub fn check(pin: &[u8], now: u64) -> Result<()> {
    let Some(mut record) = load()? else {
        return if pin.is_empty() {
            Ok(())
        } else {
            Err(KernelError::Permission)
        };
    };
    if !pinlock::valid(pin) {
        return Err(KernelError::Invalid);
    }
    if wait_of(&record, now) != 0 {
        return Err(KernelError::Again);
    }
    record.failures = record.failures.saturating_add(1);
    store(LOCK_FILE, record)?;
    READY_AT.store(0, SeqCst);
    if !record.matches(pin) {
        // Start the wait now, not when somebody next asks.
        wait_of(&record, now);
        kprintln!("lock: wrong PIN, {} in a row", record.failures);
        return Err(KernelError::Permission);
    }
    record.failures = 0;
    store(LOCK_FILE, record)
}

/// Salt need not be secret, only different from one PIN to the next.
fn salt(now: u64) -> [u8; pinlock::SALT] {
    let mut seed = [0; 20];
    seed[..8].copy_from_slice(&arch::counter().to_le_bytes());
    seed[8..16].copy_from_slice(&now.to_le_bytes());
    seed[16..].copy_from_slice(&rtc::now().to_le_bytes());
    let mut out = [0; pinlock::SALT];
    out.copy_from_slice(&sha256::digest(&seed)[..pinlock::SALT]);
    out
}

/// Set, change or (with an empty `new`) remove the PIN. `old` is the present one, empty
/// if there is none.
pub fn set(old: &[u8], new: &[u8], now: u64) -> Result<()> {
    if !new.is_empty() && !pinlock::valid(new) {
        return Err(KernelError::Invalid);
    }
    let had = is_set()?;
    check(old, now)?;
    if new.is_empty() {
        if had {
            storage::fs().remove(LOCK_FILE)?;
            storage::fs().flush()?;
            kprintln!("lock: PIN removed");
        }
        return Ok(());
    }
    let record = Record::new(new, salt(now));
    if had {
        store(LOCK_FILE, record)?;
    } else {
        // Written whole beside it first: a half-made file would lock the screen.
        let new_path = b"sys/lock.new";
        store(new_path, record)?;
        storage::fs().rename(new_path, LOCK_FILE)?;
        storage::fs().flush()?;
    }
    kprintln!("lock: PIN set");
    Ok(())
}

/// Forget the PIN without knowing it: the way back in from the recovery console.
pub fn reset() -> Result<()> {
    match storage::fs().remove(LOCK_FILE) {
        Ok(()) | Err(FsError::NotFound) => {}
        Err(e) => return Err(e.into()),
    }
    storage::fs().flush()?;
    READY_AT.store(0, SeqCst);
    kprintln!("lock: PIN reset from the recovery console");
    Ok(())
}
