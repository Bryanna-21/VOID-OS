//! The one error type of the kernel. Kernel code returns it instead of panicking; at the
//! system call boundary it becomes one of the negative `E_*` numbers of the ABI.
use crate::abi::*;
use core::fmt;
use nebula_fs::FsError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KernelError {
    /// Bad argument or unknown call.
    Invalid,
    /// Bad user pointer.
    Fault,
    /// No such handle, or one of the wrong kind.
    BadHandle,
    /// The handle lacks the right.
    Permission,
    NoMemory,
    NotFound,
    NoSpace,
    /// Cannot be done now.
    Again,
    /// Not a loadable program.
    NotExecutable,
    /// Nobody can ever complete the operation.
    Peer,
    Io,
    /// A newer version is already installed.
    Outdated,
    /// A device or boot step failed; the text says which.
    Device(&'static str),
}

pub type Result<T> = core::result::Result<T, KernelError>;

impl KernelError {
    /// The value a system call returns for this error.
    pub fn code(self) -> isize {
        match self {
            KernelError::Invalid => E_INVAL,
            KernelError::Fault => E_FAULT,
            KernelError::BadHandle => E_BADH,
            KernelError::Permission => E_PERM,
            KernelError::NoMemory => E_NOMEM,
            KernelError::NotFound => E_NOENT,
            KernelError::NoSpace => E_NOSPC,
            KernelError::Again => E_AGAIN,
            KernelError::NotExecutable => E_EXEC,
            KernelError::Peer => E_PEER,
            KernelError::Io | KernelError::Device(_) => E_IO,
            KernelError::Outdated => E_OUTDATED,
        }
    }
}

impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            KernelError::Invalid => "invalid argument",
            KernelError::Fault => "bad user pointer",
            KernelError::BadHandle => "bad handle",
            KernelError::Permission => "permission denied",
            KernelError::NoMemory => "out of memory",
            KernelError::NotFound => "not found",
            KernelError::NoSpace => "no space",
            KernelError::Again => "try again",
            KernelError::NotExecutable => "not a program",
            KernelError::Peer => "no peer",
            KernelError::Io => "input/output error",
            KernelError::Outdated => "a newer version is installed",
            KernelError::Device(what) => what,
        })
    }
}

impl From<FsError> for KernelError {
    fn from(e: FsError) -> Self {
        match e {
            FsError::NotFound => KernelError::NotFound,
            FsError::NoSpace | FsError::TooBig => KernelError::NoSpace,
            FsError::BadName
            | FsError::NotDirectory
            | FsError::IsDirectory
            | FsError::NotEmpty
            | FsError::Exists
            | FsError::Unsupported => KernelError::Invalid,
            FsError::ReadOnly => KernelError::Permission,
            FsError::Io | FsError::NotFormatted | FsError::Corrupt => KernelError::Io,
        }
    }
}
