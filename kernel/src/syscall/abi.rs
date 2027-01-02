//! The system call ABI, shared by the kernel and user programs (`svc #0`).
//! Number in x8 (AArch64) / r7 (ARMv7), arguments in x0..x3 / r0..r3, result in x0 / r0.
//! Results are `isize`: negative values are the `E_*` errors.

pub const SYS_YIELD: usize = 1;
pub const SYS_SLEEP: usize = 2; // ticks
pub const SYS_EXIT: usize = 3; // code
pub const SYS_TICKS: usize = 4; // -> ticks since boot (low bits)
pub const SYS_WRITE: usize = 5; // ptr, len(1..=MAX_IO) -> len        (console)
pub const SYS_CONSOLE_READ: usize = 6; // ptr, len -> bytes read, may be 0
pub const SYS_SPAWN: usize = 7; // fs, name, namelen, (give_handle | arg << 16) -> pid
pub const SYS_WAIT: usize = 8; // pid, flags (WAIT_NOW) -> exit status (see STATUS_*)
pub const SYS_MAP: usize = 9; // pages -> address of new zeroed memory
pub const SYS_EP_CREATE: usize = 10; // -> handle with all rights
pub const SYS_SEND: usize = 11; // handle, ptr(MSG_BYTES), handle_to_transfer|NO_HANDLE, rights
pub const SYS_RECV: usize = 12; // handle, ptr(MSG_BYTES) -> transferred handle | NO_HANDLE
pub const SYS_CLOSE: usize = 13; // handle
pub const SYS_OPEN: usize = 14; // fs, name, namelen, flags -> file handle
pub const SYS_READ: usize = 15; // file, ptr, len -> bytes read
pub const SYS_FWRITE: usize = 16; // file, ptr, len -> bytes written
pub const SYS_SEEK: usize = 17; // file, offset
pub const SYS_REMOVE: usize = 18; // fs, name, namelen
pub const SYS_LIST: usize = 19; // fs, index, ptr(NAME_MAX) -> name length
pub const SYS_INFO: usize = 20; // INFO_* -> value
pub const SYS_SCREEN: usize = 21; // display -> width << 16 | height
/// display, buffer, x << 16 | y, w << 16 | h. The buffer holds the whole screen as
/// `0x00RRGGBB` words; only the rectangle is copied and shown. Needs RIGHT_WRITE.
pub const SYS_BLIT: usize = 22;
pub const SYS_TOUCH: usize = 23; // display -> packed touch, 0 if none. Needs RIGHT_READ
/// display, x << 16 | y, w << 16 | h -> ticks for which a finger that came down inside the
/// rectangle has stayed inside it, else 0. Touches stay queued. Needs RIGHT_CONTROL.
pub const SYS_HELD: usize = 24;
/// pid. Stops a child and everything it started; `wait` then reports STATUS_KILLED.
pub const SYS_KILL: usize = 25;
/// ptr(3 x u32): seconds since 1970 in UTC (0 if the machine has no clock), the time
/// zone in minutes east of UTC (an `i32`), and the hour style, 12 or 24.
pub const SYS_TIME: usize = 26;
/// display, zone, style, shift: how every program shows the time, and the seconds by which
/// the time set by hand differs from the machine's clock. Needs RIGHT_CONTROL.
pub const SYS_SET_CLOCK: usize = 27;
/// filesystem, name, length: make a directory (FAT32 and ext2 volumes).
pub const SYS_MKDIR: usize = 28;
/// filesystem, old name, length, new name, length: rename or move a file within a volume.
pub const SYS_RENAME: usize = 29;
/// handle, index, ptr(PROCESS_BYTES): describe the index-th running process (E_NOENT when
/// there are no more). Needs RIGHT_SYSTEM.
pub const SYS_PROCESS: usize = 30;
/// handle, POWER_*: turn the machine off or restart it. Needs RIGHT_SYSTEM.
pub const SYS_POWER: usize = 31;
pub const POWER_OFF: usize = 0;
pub const POWER_RESTART: usize = 1;
/// What SYS_PROCESS writes: five little-endian `u32` (pid, parent pid, pages of memory,
/// ticks of processor time, PROCESS_*) and a name padded with zeros.
pub const PROCESS_BYTES: usize = 20 + PROCESS_NAME;
pub const PROCESS_NAME: usize = 16;
pub const PROCESS_WAITING: u32 = 0;
pub const PROCESS_READY: u32 = 1;
pub const PROCESS_RUNNING: u32 = 2;
/// handle, path, len: install or update the package in that file. Needs RIGHT_SYSTEM.
pub const SYS_INSTALL: usize = 32;
/// handle, name, len: remove an installed package. Needs RIGHT_SYSTEM.
pub const SYS_UNINSTALL: usize = 33;
/// handle, ptr(NET_BYTES): the addresses in use; all zero while there are none yet. E_NOENT
/// without a network card. The network calls need RIGHT_NET (status: or RIGHT_SYSTEM).
pub const SYS_NET_STATUS: usize = 34;
/// Four little-endian `u32` (address, mask, router, name server), the six bytes of the
/// card's own address and two of zero.
pub const NET_BYTES: usize = 24;
/// handle, SOCKET_* -> socket number
pub const SYS_SOCKET: usize = 35;
pub const SOCKET_TCP: usize = 0;
pub const SOCKET_UDP: usize = 1;
/// handle, socket, address, port: 0 once connected, E_AGAIN until then (ask again).
pub const SYS_CONNECT: usize = 36;
/// handle, socket, ptr, len -> bytes taken
pub const SYS_SEND_NET: usize = 37;
/// handle, socket, ptr, len -> bytes; 0 once the other end has finished
pub const SYS_RECV_NET: usize = 38;
/// handle, socket
pub const SYS_SOCKET_CLOSE: usize = 39;
/// handle, name, len, ptr(u32): the address of a host; E_AGAIN while asking.
pub const SYS_RESOLVE: usize = 40;
/// handle, address -> round trip in ticks; E_AGAIN until the reply.
pub const SYS_PING: usize = 41;
/// handle, GUARD_*, name, len. Needs RIGHT_SYSTEM.
pub const SYS_GUARD: usize = 42;
/// capability, LOCK_*, ptr, len: the screen lock. Needs RIGHT_LOCK; LOCK_RESET needs it on
/// the filesystem. A wrong PIN is E_PERM, a try made too soon E_AGAIN, and a damaged
/// record E_IO.
pub const SYS_LOCK: usize = 43;
/// -> 1 if a PIN is set, 0 if not.
pub const LOCK_STATUS: usize = 0;
/// The PIN.
pub const LOCK_CHECK: usize = 1;
/// -> seconds to wait before a PIN is looked at.
pub const LOCK_WAIT: usize = 2;
/// "old\nnew": the present PIN (empty if none) and the new one (empty to remove it).
pub const LOCK_SET: usize = 3;
/// Forget the PIN without knowing it. For the recovery console.
pub const LOCK_RESET: usize = 4;
/// A PIN is this many digits.
pub const PIN_MIN: usize = 4;
pub const PIN_MAX: usize = 8;
/// Where the kernel keeps the PIN's hash. Programs may not even read it.
pub const LOCK_FILE: &[u8] = b"sys/lock";
/// capability, MODEM_*, ptr, len: the modem's byte stream. Needs RIGHT_PHONE.
pub const SYS_MODEM: usize = 44;
/// -> 1 if there is a modem, 0 if not.
pub const MODEM_PRESENT: usize = 0;
/// -> bytes that had arrived, up to len; may be 0.
pub const MODEM_READ: usize = 1;
/// -> len (at most MODEM_MAX)
pub const MODEM_WRITE: usize = 2;
pub const MODEM_MAX: usize = 256;
/// capability, SHIP_*, pin, len: erase everything, or install an update. Needs
/// RIGHT_LOCK.
pub const SYS_SHIP: usize = 45;
/// Erase at the next start and restart now. From a screen, the PIN if one is set.
pub const SHIP_ERASE: usize = 0;
/// Write the update file to the spare boot slot -> 0 for slot A, 1 for slot B.
pub const SHIP_UPDATE: usize = 1;
/// Its presence asks for everything to be erased at the next start.
pub const ERASE_MARK: &[u8] = b"sys/erase";
/// Check an installed package again.
pub const GUARD_VERIFY: usize = 0;
/// Keep the app of that name off the network, or let it back.
pub const GUARD_BLOCK: usize = 1;
pub const GUARD_ALLOW: usize = 2;
/// The names kept off the network, one to a line.
pub const GUARD_LIST: &[u8] = b"sys/guard";
/// The system's own programs live here. No program may change anything under it.
pub const SYSTEM_DIR: &[u8] = b"sys/";
/// The furthest time zones from UTC, in minutes.
pub const ZONE_MIN: i32 = -12 * 60;
pub const ZONE_MAX: i32 = 14 * 60;
/// SYS_WAIT flag: answer E_AGAIN at once if the child is still running.
pub const WAIT_NOW: usize = 1;

pub const E_INVAL: isize = -1; // bad argument or unknown call
pub const E_FAULT: isize = -2; // bad user pointer
pub const E_BADH: isize = -3; // no such handle, or wrong kind
pub const E_PERM: isize = -4; // handle lacks the right
pub const E_NOMEM: isize = -5;
pub const E_NOENT: isize = -6;
pub const E_NOSPC: isize = -7;
pub const E_AGAIN: isize = -8;
pub const E_EXEC: isize = -9; // not a loadable program
pub const E_PEER: isize = -10; // nobody can ever complete the operation
pub const E_IO: isize = -11;
pub const E_OUTDATED: isize = -12; // a newer version is installed

pub const RIGHT_READ: u32 = 1; // receive / read
pub const RIGHT_WRITE: u32 = 2; // send / write / remove
pub const RIGHT_GRANT: u32 = 4; // may be passed to another process
pub const RIGHT_CONTROL: u32 = 8; // display: close gesture, clock style
pub const RIGHT_SYSTEM: u32 = 16; // see all processes, restart, power off
pub const RIGHT_NET: u32 = 32; // use the network
pub const RIGHT_LOCK: u32 = 64; // check and change the screen lock's PIN
pub const RIGHT_PHONE: u32 = 128; // use the modem: calls and messages
pub const NO_HANDLE: usize = 0xffff;
/// Every program started with the filesystem (init, or a child given it) holds it here.
pub const BOOT_HANDLE: usize = 0;
/// The home screen holds the display here.
pub const DISPLAY_HANDLE: usize = 1;

pub const OPEN_CREATE: usize = 1;
pub const OPEN_WRITE: usize = 2;
pub const OPEN_TRUNC: usize = 4;

pub const MSG_BYTES: usize = 64;
pub const MAX_IO: usize = 4096;
pub const NAME_MAX: usize = 56;

/// Exit status: `STATUS_FAULT | kind` if the process was killed, else its exit code.
pub const STATUS_FAULT: usize = 1 << 24;
/// Exit status of a process stopped with SYS_KILL.
pub const STATUS_KILLED: usize = 1 << 25;

pub const INFO_PID: usize = 0;
pub const INFO_CPU: usize = 1;
pub const INFO_NCPU: usize = 2;
pub const INFO_FREE_PAGES: usize = 3;
pub const INFO_RAM_MIB: usize = 4;
/// 1 if this kernel only installs packages signed with its key.
pub const INFO_SIGNED_APPS: usize = 5;
