//! System call numbers to handlers.
use super::Out;
use super::handlers::*;
use super::net::*;
use nebula_core::abi::*;
use nebula_core::error::Result;

pub type Handler = fn([usize; 5]) -> Result<Out>;

#[derive(Clone, Copy)]
pub struct Entry {
    pub handler: Handler,
    /// Kernel threads may not use it.
    pub user_only: bool,
}

const COUNT: usize = SYS_SHIP + 1;

static TABLE: [Option<Entry>; COUNT] = {
    const fn any(handler: Handler) -> Option<Entry> {
        Some(Entry {
            handler,
            user_only: false,
        })
    }
    const fn user(handler: Handler) -> Option<Entry> {
        Some(Entry {
            handler,
            user_only: true,
        })
    }
    let mut t = [None; COUNT];
    t[SYS_YIELD] = any(sys_yield);
    t[SYS_SLEEP] = any(sys_sleep);
    t[SYS_EXIT] = any(sys_exit);
    t[SYS_TICKS] = any(sys_ticks);
    t[SYS_INFO] = any(sys_info);
    t[SYS_WRITE] = user(sys_write);
    t[SYS_CONSOLE_READ] = user(sys_console_read);
    t[SYS_SPAWN] = user(sys_spawn);
    t[SYS_WAIT] = user(sys_wait);
    t[SYS_MAP] = user(sys_map);
    t[SYS_EP_CREATE] = user(sys_ep_create);
    t[SYS_SEND] = user(sys_send);
    t[SYS_RECV] = user(sys_recv);
    t[SYS_CLOSE] = user(sys_close);
    t[SYS_OPEN] = user(sys_open);
    t[SYS_READ] = user(sys_read);
    t[SYS_FWRITE] = user(sys_fwrite);
    t[SYS_SEEK] = user(sys_seek);
    t[SYS_REMOVE] = user(sys_remove);
    t[SYS_LIST] = user(sys_list);
    t[SYS_SCREEN] = user(sys_screen);
    t[SYS_BLIT] = user(sys_blit);
    t[SYS_TOUCH] = user(sys_touch);
    t[SYS_HELD] = user(sys_held);
    t[SYS_KILL] = user(sys_kill);
    t[SYS_TIME] = user(sys_time);
    t[SYS_SET_CLOCK] = user(sys_set_clock);
    t[SYS_MKDIR] = user(sys_mkdir);
    t[SYS_RENAME] = user(sys_rename);
    t[SYS_PROCESS] = user(sys_process);
    t[SYS_POWER] = user(sys_power);
    t[SYS_INSTALL] = user(sys_install);
    t[SYS_UNINSTALL] = user(sys_uninstall);
    t[SYS_NET_STATUS] = user(sys_net_status);
    t[SYS_SOCKET] = user(sys_socket);
    t[SYS_CONNECT] = user(sys_connect);
    t[SYS_SEND_NET] = user(sys_send_net);
    t[SYS_RECV_NET] = user(sys_recv_net);
    t[SYS_SOCKET_CLOSE] = user(sys_socket_close);
    t[SYS_RESOLVE] = user(sys_resolve);
    t[SYS_PING] = user(sys_ping);
    t[SYS_GUARD] = user(sys_guard);
    t[SYS_LOCK] = user(sys_lock);
    t[SYS_MODEM] = user(sys_modem);
    t[SYS_SHIP] = user(sys_ship);
    t
};

pub fn lookup(n: usize) -> Option<&'static Entry> {
    TABLE.get(n)?.as_ref()
}
