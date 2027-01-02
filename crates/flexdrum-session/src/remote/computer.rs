//! What a scanner host needs from the computer it runs on: its name, the hardware address of a
//! network adapter, and that it stays awake while an app uses the scanner.

use std::net::IpAddr;

use super::wake::Mac;

/// The name other computers show for this one.
pub fn name() -> String {
    imp::name()
        .map(|n| tidy(&n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Flexdrum scanner host".into())
}

/// A name without the local domain that macOS and some routers add to it.
fn tidy(name: &str) -> String {
    let name = name.trim();
    let end = name.len().saturating_sub(".local".len());
    match name.get(end..) {
        Some(tail) if tail.eq_ignore_ascii_case(".local") => name[..end].to_string(),
        _ => name.to_string(),
    }
}

/// The hardware address of the adapter that has address `ip` here; None for one without (the
/// loopback, a VPN).
pub fn mac_of(ip: IpAddr) -> Option<Mac> {
    // An IPv4 client of an IPv6 socket.
    let ip = ip.to_canonical();
    (!ip.is_loopback()).then(|| imp::mac_of(ip))?
}

/// Keeps the computer from going to sleep by itself until it is dropped. The screen can still
/// turn off, and the person can still put the computer to sleep. Drop it on the thread that made
/// it: Windows counts the request per thread.
pub struct KeepAwake {
    _hold: imp::Hold,
    _this_thread: std::marker::PhantomData<*const ()>,
}

impl KeepAwake {
    pub fn start() -> KeepAwake {
        KeepAwake {
            _hold: imp::Hold::start(),
            _this_thread: std::marker::PhantomData,
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::ffi::CStr;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::process::{Child, Command, Stdio};

    use super::Mac;

    pub fn name() -> Option<String> {
        #[cfg(target_os = "macos")]
        if let Ok(out) = Command::new("/usr/sbin/scutil")
            .args(["--get", "ComputerName"])
            .output()
            && out.status.success()
        {
            return String::from_utf8(out.stdout).ok();
        }
        let mut buf = [0u8; 256];
        // SAFETY: the buffer and its length; the last byte stays zero, so it ends in one.
        let r = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) };
        if r != 0 {
            return None;
        }
        CStr::from_bytes_until_nul(&buf)
            .ok()?
            .to_str()
            .ok()
            .map(String::from)
    }

    /// One entry of `getifaddrs`: the adapter's name with its IP or its hardware address.
    enum Entry {
        Ip(IpAddr),
        Mac(Mac),
    }

    pub fn mac_of(ip: IpAddr) -> Option<Mac> {
        let all = entries();
        let on = all
            .iter()
            .find(|(_, e)| matches!(e, Entry::Ip(i) if *i == ip))
            .map(|(name, _)| name)?;
        all.iter().find_map(|(name, e)| match e {
            Entry::Mac(m) if name == on => Some(*m),
            _ => None,
        })
    }

    fn entries() -> Vec<(Vec<u8>, Entry)> {
        let mut out = Vec::new();
        let mut list = std::mem::MaybeUninit::uninit();
        // SAFETY: writes the list's first entry to `list` when it succeeds.
        if unsafe { libc::getifaddrs(list.as_mut_ptr()) } != 0 {
            return out;
        }
        // SAFETY: it succeeded. The list stays valid until freeifaddrs below.
        let first = unsafe { list.assume_init() };
        let mut next = first;
        while !next.is_null() {
            // SAFETY: a live entry of the list; its name is a C string.
            let (i, name) = unsafe { (&*next, CStr::from_ptr((*next).ifa_name)) };
            next = i.ifa_next;
            if i.ifa_addr.is_null() {
                continue;
            }
            // SAFETY: a socket address of this entry, whose family says which struct it is.
            if let Some(e) = unsafe { entry(i.ifa_addr) } {
                out.push((name.to_bytes().to_vec(), e));
            }
        }
        // SAFETY: the list from getifaddrs, once; nothing above keeps a pointer into it.
        unsafe { libc::freeifaddrs(first) };
        out
    }

    /// SAFETY: `a` points at a whole socket address of the family it names.
    unsafe fn entry(a: *const libc::sockaddr) -> Option<Entry> {
        unsafe {
            match i32::from((*a).sa_family) {
                libc::AF_INET => {
                    let v4 = a.cast::<libc::sockaddr_in>().read_unaligned();
                    Some(Entry::Ip(
                        Ipv4Addr::from(u32::from_be(v4.sin_addr.s_addr)).into(),
                    ))
                }
                libc::AF_INET6 => {
                    let v6 = a.cast::<libc::sockaddr_in6>().read_unaligned();
                    Some(Entry::Ip(Ipv6Addr::from(v6.sin6_addr.s6_addr).into()))
                }
                #[cfg(target_os = "linux")]
                libc::AF_PACKET => {
                    let ll = a.cast::<libc::sockaddr_ll>().read_unaligned();
                    let bytes = ll.sll_addr.get(..6)?.try_into().ok()?;
                    (ll.sll_halen == 6)
                        .then(|| Mac::new(bytes))?
                        .map(Entry::Mac)
                }
                #[cfg(target_os = "macos")]
                libc::AF_LINK => {
                    let dl = a.cast::<libc::sockaddr_dl>();
                    if (*dl).sdl_alen != 6 {
                        return None;
                    }
                    // The address follows the adapter's name, which can be longer than the
                    // struct's own array.
                    let at = std::mem::offset_of!(libc::sockaddr_dl, sdl_data)
                        + usize::from((*dl).sdl_nlen);
                    let bytes = a.cast::<u8>().add(at).cast::<[u8; 6]>().read_unaligned();
                    Mac::new(bytes).map(Entry::Mac)
                }
                _ => None,
            }
        }
    }

    /// Programs of the system that keep it awake while they run. Each ends by itself when this
    /// process is gone, so a crash leaves nothing behind.
    pub struct Hold(Vec<Child>);

    impl Hold {
        pub fn start() -> Hold {
            Hold(commands().iter().filter_map(|c| spawn(c)).collect())
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            for c in &mut self.0 {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    fn spawn(command: &[String]) -> Option<Child> {
        Command::new(&command[0])
            .args(&command[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .inspect_err(|e| log::warn!("cannot keep this computer awake: {}: {e}", command[0]))
            .ok()
    }

    #[cfg(target_os = "macos")]
    fn commands() -> Vec<Vec<String>> {
        let pid = std::process::id().to_string();
        vec![
            ["/usr/bin/caffeinate", "-i", "-w", &pid]
                .map(String::from)
                .into(),
        ]
    }

    /// One for each lock: systemd can refuse the one on sleep to a user who is not at the
    /// computer, and the one on idle then still works.
    #[cfg(not(target_os = "macos"))]
    fn commands() -> Vec<Vec<String>> {
        let pid = format!("--pid={}", std::process::id());
        ["sleep", "idle"]
            .map(|what| {
                [
                    "systemd-inhibit",
                    &format!("--what={what}"),
                    "--who=Flexdrum",
                    "--why=Another computer uses the scanner",
                    "--mode=block",
                    "tail",
                    &pid,
                    "-f",
                    "/dev/null",
                ]
                .map(String::from)
                .into()
            })
            .into()
    }
}

#[cfg(windows)]
mod imp {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
    };
    use windows_sys::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };

    use super::Mac;

    pub fn name() -> Option<String> {
        std::env::var("COMPUTERNAME").ok()
    }

    pub fn mac_of(ip: IpAddr) -> Option<Mac> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size = 16 * 1024u32;
        // The list can grow between two calls.
        for _ in 0..4 {
            // u64s, so the structs in it are aligned.
            let mut buf = vec![0u64; size.div_ceil(8) as usize];
            let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            // SAFETY: the buffer holds `size` bytes; the call says when that is too few.
            let r = unsafe {
                GetAdaptersAddresses(
                    u32::from(AF_UNSPEC),
                    flags,
                    std::ptr::null(),
                    first,
                    &mut size,
                )
            };
            const ERROR_BUFFER_OVERFLOW: u32 = 111;
            match r {
                0 => {
                    // SAFETY: the list the call wrote in `buf`, which outlives this.
                    return unsafe { find(first, ip) };
                }
                ERROR_BUFFER_OVERFLOW => {}
                _ => return None,
            }
        }
        None
    }

    /// SAFETY: `next` is the list GetAdaptersAddresses wrote, or null.
    unsafe fn find(mut next: *const IP_ADAPTER_ADDRESSES_LH, ip: IpAddr) -> Option<Mac> {
        unsafe {
            while let Some(a) = next.as_ref() {
                let mut unicast = a.FirstUnicastAddress;
                while let Some(u) = unicast.as_ref() {
                    if address(&u.Address) == Some(ip) {
                        let bytes = a.PhysicalAddress.get(..6)?.try_into().ok()?;
                        return (a.PhysicalAddressLength == 6).then(|| Mac::new(bytes))?;
                    }
                    unicast = u.Next;
                }
                next = a.Next;
            }
        }
        None
    }

    /// SAFETY: `a` holds a whole socket address of the family it names, or null.
    unsafe fn address(a: &SOCKET_ADDRESS) -> Option<IpAddr> {
        unsafe {
            match a.lpSockaddr.as_ref()?.sa_family {
                AF_INET => {
                    let v4 = a.lpSockaddr.cast::<SOCKADDR_IN>().read_unaligned();
                    Some(Ipv4Addr::from(u32::from_be(v4.sin_addr.S_un.S_addr)).into())
                }
                AF_INET6 => {
                    let v6 = a.lpSockaddr.cast::<SOCKADDR_IN6>().read_unaligned();
                    Some(Ipv6Addr::from(v6.sin6_addr.u.Byte).into())
                }
                _ => None,
            }
        }
    }

    pub struct Hold;

    impl Hold {
        pub fn start() -> Hold {
            // SAFETY: a plain call with valid flags; it holds for this thread until the next one.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
            Hold
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            // SAFETY: as above; this ends the request.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_has_no_local_domain() {
        assert_eq!(tidy("Studio-iMac.local\n"), "Studio-iMac");
        assert_eq!(tidy("Studio iMac"), "Studio iMac");
        assert_eq!(tidy("pc"), "pc");
        assert_eq!(tidy("Büro"), "Büro");
        assert!(!name().is_empty());
    }

    #[test]
    fn the_loopback_has_no_hardware_address() {
        assert_eq!(mac_of("127.0.0.1".parse().unwrap()), None);
        assert_eq!(mac_of("::1".parse().unwrap()), None);
        // An address this computer does not have.
        assert_eq!(mac_of("192.0.2.1".parse().unwrap()), None);
    }

    #[test]
    fn the_adapters_read_without_a_fault() {
        for i in if_addrs::get_if_addrs().unwrap() {
            // Containers and VPNs can have none; that is no error.
            println!("{} {} {:?}", i.name, i.ip(), mac_of(i.ip()));
        }
    }

    #[test]
    fn keeping_awake_starts_and_ends() {
        drop(KeepAwake::start());
    }
}
