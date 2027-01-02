//! Parts shared by the unix backends (macOS and Linux).

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::InstanceClaim;

pub fn become_host(path: &Path) -> std::io::Error {
    use std::os::unix::process::CommandExt as _;
    std::process::Command::new(path).exec()
}

pub fn physical_memory() -> Option<u64> {
    // SAFETY: sysconf only reads system configuration.
    let (pages, size) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    (pages > 0 && size > 0).then(|| pages as u64 * size as u64)
}

pub fn thread_cpu_time() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

pub fn process_cpu_time() -> Duration {
    // SAFETY: rusage is plain data, and `ru` is a valid out pointer.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let tv = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

// One running copy: an exclusive `flock` on `<name>.lock` is the claim, held until the process
// exits (the OS drops it even after a crash). The copy that holds it listens on `<name>.sock`;
// a later launch finds the lock taken and writes its message to the socket.

/// Longest socket path `sockaddr_un` holds on every unix (104 bytes on macOS, with the NUL).
const MAX_SOCKET_PATH: usize = 103;

pub fn claim_instance(
    name: &str,
    dir: &Path,
    message: &[u8],
    on_message: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) -> InstanceClaim {
    let Some(dir) = instance_dir(name, dir) else {
        return InstanceClaim::Unavailable("no folder with a short enough path".into());
    };
    let socket = dir.join(format!("{name}.sock"));
    let lock_path = dir.join(format!("{name}.lock"));
    let lock = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
    {
        Ok(f) => f,
        Err(e) => return InstanceClaim::Unavailable(format!("{}: {e}", lock_path.display())),
    };
    // SAFETY: flock on a descriptor this function owns.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::EWOULDBLOCK) {
            return InstanceClaim::Unavailable(format!("{}: {e}", lock_path.display()));
        }
        return match send(&socket, message) {
            Ok(()) => InstanceClaim::Forwarded,
            Err(e) => InstanceClaim::Unavailable(format!("{}: {e}", socket.display())),
        };
    }
    // The lock is ours, so a socket file left here is from a copy that has stopped.
    let _ = std::fs::remove_file(&socket);
    let listener = match UnixListener::bind(&socket) {
        Ok(l) => l,
        Err(e) => return InstanceClaim::Unavailable(format!("{}: {e}", socket.display())),
    };
    // Only this user can connect, also where the folder is readable by others.
    let _ = std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600));
    std::thread::Builder::new()
        .name("one-copy".into())
        .spawn(move || {
            // Holds the claim for as long as the process runs.
            let _lock = lock;
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                let mut msg = Vec::new();
                let max = super::MAX_INSTANCE_MESSAGE as u64;
                match (&mut stream).take(max).read_to_end(&mut msg) {
                    Ok(_) => on_message(msg),
                    Err(e) => log::warn!("one running copy: read a launch request: {e}"),
                }
            }
        })
        .map_or_else(
            |e| InstanceClaim::Unavailable(format!("listener thread: {e}")),
            |_| InstanceClaim::First,
        )
}

pub fn listen_control(
    name: &str,
    dir: &Path,
    on_client: std::sync::Arc<dyn Fn(super::ControlClient) + Send + Sync>,
) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind};
    let dir = instance_dir(name, dir)
        .ok_or_else(|| Error::other("no folder with a short enough path"))?;
    let socket = dir.join(format!("{name}.sock"));
    // A copy that runs answers; a socket file with nobody behind it is from one that stopped.
    if UnixStream::connect(&socket).is_ok() {
        return Err(ErrorKind::AddrInUse.into());
    }
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    // Only this user can connect, also where the folder is readable by others.
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    std::thread::Builder::new()
        .name("control".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok((read, write)) = stream.and_then(|s| Ok((s.try_clone()?, s))) else {
                    // Out of file descriptors, for example: do not spin on it.
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                };
                let (read, write) = (Box::new(read), Box::new(write));
                let on_client = on_client.clone();
                let client = std::thread::Builder::new().name("control-client".into());
                if let Err(e) =
                    client.spawn(move || on_client(super::ControlClient { read, write }))
                {
                    log::warn!("control: client thread: {e}");
                }
            }
        })?;
    Ok(socket.to_string_lossy().into_owned())
}

/// The folder for the lock and socket: the runtime folder (private to the user, emptied at
/// logout) when there is one, else `dir`, else a private folder in the temporary folder, the
/// first where the socket path fits in `sockaddr_un`.
fn instance_dir(name: &str, dir: &Path) -> Option<PathBuf> {
    let fits = |d: &Path| d.join(format!("{name}.sock")).as_os_str().len() <= MAX_SOCKET_PATH;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir());
    if let Some(d) = runtime
        .into_iter()
        .chain([dir.to_path_buf()])
        .find(|d| fits(d))
    {
        std::fs::create_dir_all(&d).ok()?;
        return Some(d);
    }
    // SAFETY: getuid has no failure mode.
    let uid = unsafe { libc::getuid() };
    let tmp = std::env::temp_dir().join(format!("flexdrum-{uid}"));
    if !fits(&tmp) {
        return None;
    }
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&tmp);
    // Another user could have made it first: use it only when it is ours and private.
    let meta = std::fs::symlink_metadata(&tmp).ok()?;
    (meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0).then_some(tmp)
}

/// Writes `message` to the running copy. The copy can hold the lock a moment before it listens,
/// so a refused connection is tried again for a few seconds.
fn send(socket: &Path, message: &[u8]) -> std::io::Result<()> {
    let mut tries = 0;
    let mut stream = loop {
        match UnixStream::connect(socket) {
            Ok(s) => break s,
            Err(e) if tries < 60 => {
                tries += 1;
                log::debug!("one running copy: connect: {e}; trying again");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    };
    stream.set_write_timeout(Some(std::time::Duration::from_secs(5)))?;
    stream.write_all(message)?;
    stream.shutdown(std::net::Shutdown::Write)
}

pub fn path_to_bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

pub fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    Some(PathBuf::from(OsStr::from_bytes(bytes)))
}

/// Installs `flexctl` from the latest release.
pub const INSTALL_FLEXCTL: &str =
    "curl -fsSL https://github.com/narrowstacks/flexdrum/releases/latest/download/install.sh | sh";

/// Where that puts it for one user, which not every shell has in its `PATH` when the app starts.
pub fn home_bin() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("HOME")?).join(".local/bin"))
}

/// Whether the person's shell finds `name`, with the `PATH` of a new terminal. Blocking: it starts
/// the shell, and stops one that takes too long.
pub fn shell_finds(name: &str) -> bool {
    use std::os::unix::process::CommandExt as _;
    let Some(shell) = std::env::var_os("SHELL") else {
        return false;
    };
    let mut cmd = std::process::Command::new(shell);
    let null = std::process::Stdio::null;
    cmd.args(["-l", "-i", "-c", &format!("command -v {name}")]);
    cmd.stdin(null()).stdout(null()).stderr(null());
    // SAFETY: setsid is safe between fork and exec. In a session of its own, an interactive shell
    // cannot take the terminal that the app was started from.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    };
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let until = std::time::Instant::now() + SHELL_TIME;
    while std::time::Instant::now() < until {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

/// How long a shell can take to start.
const SHELL_TIME: Duration = Duration::from_secs(5);
