//! Network scanning with the simulator on both ends, over localhost.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use flexdrum_imaging::image::Image;
use flextight::frames::FRAMES_848;
use flextight::scanner::ScanRequest;
use flextight::sim::SimSpeed;

use super::client::HOST_LOST;
use super::host::{HoldConfig, Host, HostConfig, HostSource};
use super::pairing::{self, PairingCode, PairingEnd, PairingStatus};
use super::wire::{self, LinkError, ToClient, ToHost, WireEvent};
use super::{RemoteHost, Secret};
use crate::{Command, Event, LiveTarget, NOT_SCANNED, ScanJob, Session, Source};

const SECRET: &str = "TEST1-SECRT-FOR22-THE33-HOST4";

fn secret() -> Secret {
    Secret::parse(SECRET).unwrap()
}

fn host(speed: f32) -> Host {
    host_holding(speed, HoldConfig::default())
}

fn host_holding(speed: f32, hold: HoldConfig) -> Host {
    Host::start(HostConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        secret: secret(),
        source: HostSource::Simulator,
        name: "test host".into(),
        sim_speed: SimSpeed::new(speed),
        pairing: None,
        hold,
    })
    .unwrap()
}

/// An empty folder of the test's own for spill files.
fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("flexdrum-held-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Spills every held scan to a file in `dir`, kept for `keep_for`.
fn spilling(dir: &std::path::Path, keep_for: Duration) -> HoldConfig {
    HoldConfig {
        keep_for,
        memory: 0,
        dir: dir.to_path_buf(),
    }
}

/// Waits up to 20 s for `f`, failing the test with `what` otherwise.
fn wait_until(what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(20), "never {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Reconnects and names what arrives up to `Connected` (and the usage read after it); collected
/// scans' images too.
fn reconnect(
    session: &Session,
    events: &async_channel::Receiver<Event>,
) -> (Vec<String>, Vec<Image>) {
    session.send(Command::Reconnect);
    let mut got = Vec::new();
    let mut images = Vec::new();
    loop {
        match recv(events) {
            Event::Connected { reconnected, .. } => {
                assert!(reconnected);
                got.push("connected".into());
                break;
            }
            Event::Scanned { job, image, .. } => {
                got.push(format!("scanned {job}"));
                images.push(image);
            }
            Event::Partial {
                job, image, rows, ..
            } => {
                got.push(format!("partial {job}: {rows} rows"));
                images.push(image);
            }
            Event::JobFailed { job, error } => got.push(format!("failed {job}: {error}")),
            Event::Progress { message, .. } if message.contains("finishing") => {
                if got.last().is_none_or(|g| g != "finishing") {
                    got.push("finishing".into());
                }
            }
            Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    while !matches!(recv(events), Event::Usage(_)) {}
    (got, images)
}

fn remote(addr: SocketAddr, secret: &str) -> Source {
    Source::Remote(RemoteHost {
        address: addr.to_string(),
        secret: Secret::parse(secret).unwrap(),
    })
}

fn job(id: u64) -> ScanJob {
    let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
    let mut request = ScanRequest::whole_frame(frame);
    request.dpi = Some(800.0);
    request.crop_height = 1.0;
    request.white_target = 16000.0;
    ScanJob {
        id,
        name: format!("job {id}"),
        request,
        holder: None,
        check_holder: false,
    }
}

/// The next event, failing the test if none comes within 20 s.
fn recv(events: &async_channel::Receiver<Event>) -> Event {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match events.try_recv() {
            Ok(e) => return e,
            Err(async_channel::TryRecvError::Closed) => panic!("the session is gone"),
            Err(async_channel::TryRecvError::Empty) if Instant::now() >= deadline => {
                panic!("no event within 20 s")
            }
            Err(async_channel::TryRecvError::Empty) => thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// Events up to and including Idle, named; rows are counted, not named.
fn until_idle(events: &async_channel::Receiver<Event>) -> (Vec<String>, Vec<Image>) {
    let mut got = Vec::new();
    let mut images = Vec::new();
    loop {
        let e = recv(events);
        match e {
            Event::Rows(_) | Event::Progress { .. } => continue,
            Event::Idle => {
                got.push("idle".into());
                return (got, images);
            }
            Event::JobStarted { job } => got.push(format!("started {job}")),
            Event::JobFailed { job, error } => got.push(format!("failed {job}: {error}")),
            Event::Scanned { job, image, .. } => {
                got.push(format!("scanned {job}"));
                images.push(image);
            }
            Event::Preview { image, .. } => {
                got.push("preview".into());
                images.push(image);
            }
            Event::Partial {
                job, image, rows, ..
            } => {
                got.push(format!("partial {job}: {rows} rows"));
                images.push(image);
            }
            Event::Disconnected { reason, watching } => {
                got.push(format!("disconnected {reason:?} {watching}"))
            }
            Event::Error(e) => got.push(format!("error {e}")),
            _ => {}
        }
    }
}

fn connect(session: &Session, events: &async_channel::Receiver<Event>, source: Source) {
    session.send(Command::Connect(source));
    loop {
        match recv(events) {
            Event::Connected { .. } => break,
            Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    while !matches!(recv(events), Event::Usage(_)) {}
}

/// What a local simulator delivers for the same work, to compare with.
fn local(work: impl FnOnce(&Session)) -> Vec<Image> {
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, Source::Simulator);
    work(&session);
    until_idle(&events).1
}

fn preview(session: &Session) {
    let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
    session.send(Command::Preview {
        frame,
        detect: None,
    });
}

#[test]
fn secrets_ignore_dashes_and_case_and_must_be_long() {
    let s = Secret::generate();
    assert_eq!(s.display().len(), 29);
    assert_eq!(Secret::parse(&s.display().to_lowercase()), Some(s.clone()));
    assert_ne!(Secret::generate(), s);
    assert!(Secret::parse("short-secret").is_none());
    assert_eq!(format!("{s:?}"), "Secret(..)");
    let h = RemoteHost {
        address: "scanpc".into(),
        secret: s,
    };
    assert_eq!(format!("{h:?}"), "RemoteHost(scanpc)", "never the secret");
    assert_eq!(h.socket_address(), "scanpc:48848");
    for (a, want) in [
        ("10.0.0.5:9000", "10.0.0.5:9000"),
        ("::1", "[::1]:48848"),
        ("[::1]:9000", "[::1]:9000"),
    ] {
        let h = RemoteHost {
            address: a.into(),
            secret: secret(),
        };
        assert_eq!(h.socket_address(), want);
    }
}

/// A connected pair of sockets, client end first.
fn pair() -> (TcpStream, TcpStream) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    let (h, _) = l.accept().unwrap();
    wire::prepare(&c).unwrap();
    wire::prepare(&h).unwrap();
    (c, h)
}

#[test]
fn every_message_survives_the_trip() {
    let (c, h) = pair();
    let t = thread::spawn(move || wire::host_handshake(&h, &secret()).map(|x| (x, h)));
    let (mut tx, mut rx) = wire::client_handshake(&c, &secret()).unwrap();
    let ((mut htx, mut hrx), _h) = t.join().unwrap().unwrap();
    let frame = FRAMES_848[3];
    let custom = flextight::frames::Frame {
        name: "My holder",
        ..frame
    };
    let requests = vec![
        ToHost::Connect,
        ToHost::Reconnect,
        ToHost::Disconnect,
        ToHost::Preview {
            frame,
            detect: Some(vec![(0x1234, custom)]),
        },
        ToHost::Scan(vec![job(1), job(2)]),
        ToHost::SetCalPolicy(Default::default()),
        ToHost::ReadUsage,
        ToHost::Cancel,
        ToHost::Skip(7),
        ToHost::Reorder(vec![3, 1]),
        ToHost::Ping,
        ToHost::Identify(super::ClientId::generate()),
        ToHost::Received(5),
    ];
    for r in &requests {
        tx.send(r, &[]).unwrap();
        let (back, payload) = hrx.recv::<ToHost>().unwrap();
        assert!(payload.is_empty());
        assert_eq!(format!("{back:?}"), format!("{r:?}"));
    }
    // A custom holder's name comes back as the same text.
    if let (
        ToHost::Preview {
            detect: Some(d), ..
        },
        _,
    ) = {
        tx.send(&requests[3], &[]).unwrap();
        hrx.recv::<ToHost>().unwrap()
    } {
        assert_eq!(d[0].1.name, "My holder");
        assert_eq!(d[0].1, custom);
    }
    let events = vec![
        WireEvent::Connected {
            name: "Flextight 848".into(),
            serial: "SIM0000848".into(),
            firmware: "R185".into(),
            simulated: true,
            reconnected: false,
        },
        WireEvent::Disconnected {
            reason: Some("gone".into()),
            watching: true,
        },
        WireEvent::Progress {
            fraction: 0.1 + 0.2,
            message: "Scanning".into(),
        },
        WireEvent::HolderChanged {
            message: "m".into(),
            left: 2,
        },
        WireEvent::HolderDetected {
            detection: flextight::holders::Detection::Code(0x4321),
            frame: Some(frame),
        },
        WireEvent::JobStarted { job: 3 },
        WireEvent::JobFailed {
            job: 3,
            error: "e".into(),
        },
        WireEvent::Partial {
            job: 3,
            name: "job 3".into(),
            width: 10,
            height: 4,
            info: sim_info(),
            rows: 4,
        },
        WireEvent::Usage(Err("no log".into())),
        WireEvent::Idle,
        WireEvent::Error("x".into()),
    ];
    for e in events {
        let want = format!("{e:?}");
        htx.send(&ToClient::Event(e), &[]).unwrap();
        let (back, _) = rx.recv::<ToClient>().unwrap();
        assert_eq!(format!("{back:?}"), format!("Event({want})"));
    }
    // Row data bigger than one frame, as raw bytes.
    let samples: Vec<u16> = (0..200_000u32).map(|i| (i * 7 % 16384) as u16).collect();
    let header = ToClient::Rows {
        target: LiveTarget::Job(4),
        width: 1000,
        total: 100,
        first: 0,
        live: true,
    };
    htx.send(&header, &wire::sample_bytes(&samples)).unwrap();
    let (_, payload) = rx.recv::<ToClient>().unwrap();
    assert_eq!(wire::samples(&payload), samples);
}

#[test]
fn messages_over_the_limit_are_refused_both_ways() {
    let (c, h) = pair();
    let t = thread::spawn(move || wire::host_handshake(&h, &secret()).map(|x| (x, h)));
    let (mut tx, _rx) = wire::client_handshake(&c, &secret()).unwrap();
    let ((_htx, mut hrx), _h) = t.join().unwrap().unwrap();
    let big = vec![0u8; wire::MAX_MESSAGE];
    assert!(matches!(
        tx.send(&ToHost::Ping, &big),
        Err(LinkError::Protocol(_))
    ));
    // A message that says it is bigger than the limit ends the connection unread.
    tx.send_claiming(wire::MAX_MESSAGE as u32 + 1).unwrap();
    assert!(matches!(
        hrx.recv::<ToHost>(),
        Err(LinkError::Protocol(m)) if m.contains("bytes")
    ));
}

#[test]
fn another_protocol_version_is_refused_with_both_versions() {
    let (mut c, h) = pair();
    let t = thread::spawn(move || wire::host_handshake(&h, &secret()).err());
    let mut hello = *b"FXDR\0\0\0\0";
    hello[4..6].copy_from_slice(&(wire::VERSION + 1).to_be_bytes());
    c.write_all(&hello).unwrap();
    let mut reply = [0u8; 8];
    c.read_exact(&mut reply).unwrap();
    assert_eq!(&reply[..4], b"FXDR");
    assert_eq!(
        u16::from_be_bytes([reply[6], reply[7]]),
        1,
        "version status"
    );
    let err = t.join().unwrap().unwrap();
    assert!(matches!(err, LinkError::Version { .. }), "{err:?}");
    assert!(err.to_string().contains("same Flexdrum version"));

    // And the client says why when the host speaks another version.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let fake = thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut h = [0u8; 8];
        s.read_exact(&mut h).unwrap();
        let mut reply = *b"FXDR\0\0\0\x01";
        reply[4..6].copy_from_slice(&(wire::VERSION + 1).to_be_bytes());
        s.write_all(&reply).unwrap();
    });
    let c = TcpStream::connect(addr).unwrap();
    wire::prepare(&c).unwrap();
    let err = wire::client_handshake(&c, &secret()).err().unwrap();
    assert!(
        matches!(err, LinkError::Version { theirs, .. } if theirs == wire::VERSION + 1),
        "{err:?}"
    );
    fake.join().unwrap();
}

#[test]
fn a_wrong_secret_is_refused_and_says_so() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    session.send(Command::Connect(remote(
        host.addr(),
        "WRONG-SECRT-FOR22-THE33-HOST4",
    )));
    loop {
        match recv(&events) {
            Event::Error(e) => {
                assert!(e.contains("refused the secret"), "{e}");
                break;
            }
            Event::Connected { .. } => panic!("connected with a wrong secret"),
            _ => {}
        }
    }
    assert!(!session.is_remote(), "back to local scanners");
    assert!(host.client().is_none());
    // Something that is not Flexdrum at all gets nowhere either.
    let mut s = TcpStream::connect(host.addr()).unwrap();
    s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut buf = [0u8; 64];
    assert!(matches!(s.read(&mut buf), Ok(0) | Err(_)));
}

#[test]
fn preview_and_batch_over_the_network_match_a_local_scanner_byte_for_byte() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    assert!(session.is_remote());
    assert!(host.client().is_some());

    preview(&session);
    let (got, previews) = until_idle(&events);
    assert_eq!(got, ["preview", "idle"]);
    assert_eq!(previews, local(preview));

    // A batch streams its rows live, in order, and each image arrives whole.
    session.send(Command::Scan(vec![job(1), job(2)]));
    let mut next = [0u32; 3];
    let mut got = Vec::new();
    let mut scans = Vec::new();
    loop {
        match recv(&events) {
            Event::Rows(b) => {
                let LiveTarget::Job(j) = b.target else {
                    panic!("{:?}", b.target)
                };
                assert_eq!(b.first, next[j as usize], "rows in order, once");
                next[j as usize] += b.rows();
            }
            Event::Scanned { job, image, .. } => {
                assert_eq!(
                    image.height as u32, next[job as usize],
                    "all rows shown live"
                );
                got.push(job);
                scans.push(image);
            }
            Event::Idle => break,
            Event::Error(e) | Event::JobFailed { error: e, .. } => panic!("{e}"),
            _ => {}
        }
    }
    assert_eq!(got, [1, 2]);
    assert_eq!(
        scans,
        local(|s| s.send(Command::Scan(vec![job(1), job(2)])))
    );

    session.send(Command::Disconnect);
    assert!(matches!(
        recv(&events),
        Event::Disconnected {
            reason: None,
            watching: false
        }
    ));
    let start = Instant::now();
    while session.is_remote() || host.client().is_some() {
        assert!(start.elapsed() < Duration::from_secs(10), "never let go");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Holds the host's scan after its first band of job 1 and waits until it holds.
fn hold_mid_scan(host: &Host, session: &Session, events: &async_channel::Receiver<Event>) {
    host.session().hold().arm();
    session.send(Command::Scan(vec![job(1), job(2), job(3)]));
    loop {
        if let Event::Rows(_) = recv(events) {
            break;
        }
    }
    let start = Instant::now();
    while host.session().hold().state() != crate::HoldState::Holding {
        assert!(start.elapsed() < Duration::from_secs(10), "never held");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Cuts the connection while the host holds job 1 of three mid-scan; checks the client ends
/// the batch like a lost scanner.
fn drop_mid_scan(host: &Host, session: &Session, events: &async_channel::Receiver<Event>) {
    hold_mid_scan(host, session, events);
    session.sever_remote();
    let (got, _) = until_idle(events);
    assert!(
        got[0].starts_with(&format!("failed 1: {HOST_LOST}")),
        "{got:?}"
    );
    assert!(
        got[1].starts_with("disconnected Some(\"Lost the connection to the scanner host"),
        "{got:?}"
    );
    assert_eq!(
        got[2..],
        [
            format!("failed 2: {NOT_SCANNED}"),
            format!("failed 3: {NOT_SCANNED}"),
            "idle".into()
        ]
    );
}

#[test]
fn a_dropped_connection_mid_scan_fails_the_batch_then_reconnecting_collects_the_scan() {
    let dir = scratch("collect");
    let host = host_holding(0.0, spilling(&dir, Duration::from_secs(600)));
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    drop_mid_scan(&host, &session, &events);
    // Asking again without a connection says why.
    preview(&session);
    assert!(matches!(recv(&events), Event::Error(e) if e.contains("Lost the connection")));

    // The host finishes job 1 (not the queued ones), keeps it in a file and frees the scanner.
    host.session().hold().release();
    wait_until("held job 1", || {
        host.held().len() == 1 && host.client().is_none()
    });
    let (held, file) = host.held().remove(0);
    assert_eq!(held, 1);
    let file = file.expect("spilled past the memory bound");
    assert!(file.starts_with(&dir) && file.exists());

    // Reconnecting collects it, byte for byte what an uninterrupted scan gives, and the host
    // lets go of it.
    let (got, scans) = reconnect(&session, &events);
    assert_eq!(got, ["scanned 1", "connected"]);
    let whole = local(|s| s.send(Command::Scan(vec![job(1)])));
    assert_eq!(scans, whole);
    wait_until("let go", || host.held().is_empty() && !file.exists());

    // Scanning goes on as usual, and a later connection collects nothing again.
    session.send(Command::Scan(vec![job(4)]));
    let (got, scans) = until_idle(&events);
    assert_eq!(got, ["started 4", "scanned 4", "idle"]);
    assert_eq!(scans, local(|s| s.send(Command::Scan(vec![job(4)]))));
    assert!(host.held().is_empty(), "a confirmed scan is not kept");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reconnecting_while_the_host_finishes_waits_with_progress_then_collects() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    drop_mid_scan(&host, &session, &events);
    assert_eq!(host.session().hold().state(), crate::HoldState::Holding);
    session.send(Command::Reconnect);
    loop {
        match recv(&events) {
            Event::Progress { message, .. } if message.contains("Scan 1 is finishing") => break,
            Event::Connected { .. } => panic!("connected before the scan finished"),
            Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    host.session().hold().release();
    let mut scans = Vec::new();
    loop {
        match recv(&events) {
            Event::Scanned { job, image, .. } => {
                assert_eq!(job, 1);
                scans.push(image);
            }
            Event::Connected { reconnected, .. } => {
                assert!(reconnected);
                break;
            }
            Event::Error(e) | Event::JobFailed { error: e, .. } => panic!("{e}"),
            _ => {}
        }
    }
    assert_eq!(scans, local(|s| s.send(Command::Scan(vec![job(1)]))));
    wait_until("let go", || host.held().is_empty());
}

#[test]
fn held_scans_expire_and_their_files_are_deleted() {
    let dir = scratch("expire");
    let host = host_holding(0.0, spilling(&dir, Duration::from_millis(300)));
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    drop_mid_scan(&host, &session, &events);
    host.session().hold().release();
    wait_until("held job 1", || host.held().len() == 1);
    let file = host.held()[0].1.clone().unwrap();
    wait_until("expired", || host.held().is_empty() && !file.exists());
    // The app comes back too late: nothing to collect.
    let (got, _) = reconnect(&session, &events);
    assert_eq!(got, ["connected"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_host_that_ends_deletes_its_spill_files_and_one_that_starts_deletes_stale_ones() {
    let dir = scratch("end");
    let host = host_holding(0.0, spilling(&dir, Duration::from_secs(600)));
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    drop_mid_scan(&host, &session, &events);
    host.session().hold().release();
    wait_until("held job 1", || host.held().len() == 1);
    let file = host.held()[0].1.clone().unwrap();
    drop(host);
    assert!(!file.exists());

    // A file left by a host that was killed goes once it is older than the keeping time.
    let stale = dir.join("flexdrum-held-1-0.rows");
    std::fs::write(&stale, [0u8; 6]).unwrap();
    let other = dir.join("notes.txt");
    std::fs::write(&other, "mine").unwrap();
    let host = host_holding(0.0, spilling(&dir, Duration::from_secs(600)));
    assert!(stale.exists(), "too young");
    drop(host);
    let _host = host_holding(0.0, spilling(&dir, Duration::ZERO));
    assert!(!stale.exists());
    assert!(other.exists(), "not a spill file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_scanner_lost_on_the_host_after_the_network_dropped_offers_its_partial_scan() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    drop_mid_scan(&host, &session, &events);
    host.session().sim_faults().unplug_after(2);
    host.session().hold().release();
    wait_until("held job 1", || host.held().len() == 1);
    assert_eq!(host.held()[0].1, None, "under the memory bound: no file");
    session.send(Command::Reconnect);
    let (mut partial, mut failed) = (None, None);
    while failed.is_none() {
        match recv(&events) {
            Event::Partial {
                job, image, rows, ..
            } => {
                assert_eq!((job, rows as usize), (1, image.height));
                partial = Some(image);
            }
            Event::JobFailed { job, error } => {
                assert_eq!(job, 1);
                failed = Some(error);
            }
            Event::Scanned { .. } => panic!("a whole scan"),
            _ => {}
        }
    }
    assert!(
        failed.unwrap().contains("the scanner disconnected"),
        "the scanner's failure, not the network's"
    );
    // Its rows are the first rows of an uninterrupted scan.
    let partial = partial.expect("the partial scan first");
    let whole = local(|s| s.send(Command::Scan(vec![job(1)]))).remove(0);
    assert!(partial.height > 0 && partial.height < whole.height);
    assert_eq!(partial.data[..], whole.data[..partial.data.len()]);
    wait_until("let go", || host.held().is_empty());
}

#[test]
fn the_host_dropping_the_client_mid_scan_is_seen_the_same_way() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    hold_mid_scan(&host, &session, &events);
    host.drop_client();
    let (got, _) = until_idle(&events);
    assert!(
        got[0].starts_with(&format!("failed 1: {HOST_LOST}")),
        "{got:?}"
    );
    assert!(got[1].starts_with("disconnected Some("), "{got:?}");
    assert_eq!(got.len(), 5, "{got:?}");
}

/// Forwards bytes both ways with a delay per read and a bandwidth cap, like a slow network.
fn slow_proxy(to: SocketAddr, delay: Duration, bytes_per_s: usize) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    thread::spawn(move || {
        for c in l.incoming() {
            let Ok(c) = c else { continue };
            let Ok(h) = TcpStream::connect(to) else {
                continue;
            };
            for (mut a, mut b) in [(c.try_clone().unwrap(), h.try_clone().unwrap()), (h, c)] {
                thread::spawn(move || {
                    let mut buf = [0u8; 16 << 10];
                    while let Ok(n) = a.read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        thread::sleep(
                            delay + Duration::from_secs_f64(n as f64 / bytes_per_s as f64),
                        );
                        if b.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = b.shutdown(std::net::Shutdown::Both);
                });
            }
        }
    });
    addr
}

#[test]
fn a_slow_network_delivers_the_same_scan() {
    let host = host(0.0);
    let addr = slow_proxy(host.addr(), Duration::from_millis(5), 8 << 20);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(addr, SECRET));
    session.send(Command::Scan(vec![job(1)]));
    let (got, scans) = until_idle(&events);
    assert_eq!(got, ["started 1", "scanned 1", "idle"]);
    assert_eq!(scans, local(|s| s.send(Command::Scan(vec![job(1)]))));
}

#[test]
fn canceling_over_the_network_stops_the_hosts_scan() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    hold_mid_scan(&host, &session, &events);
    session.cancel();
    let (got, _) = until_idle(&events);
    assert_eq!(got[0], "failed 1: canceled", "{got:?}");
    assert!(
        got[1..got.len() - 1]
            .iter()
            .all(|g| g.ends_with("canceled"))
    );
    assert!(host.client().is_some(), "still connected");
}

/// A real `ScanInfo`, from a local simulator scan.
fn sim_info() -> flextight::scanner::ScanInfo {
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, Source::Simulator);
    session.send(Command::Scan(vec![job(1)]));
    loop {
        if let Event::Scanned { info, .. } = recv(&events) {
            return info;
        }
    }
}

#[test]
fn a_scanner_lost_on_the_host_hands_its_partial_rows_to_the_app() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    host.session().sim_faults().unplug_after(2);
    session.send(Command::Scan(vec![job(1), job(2)]));
    let (got, partials) = until_idle(&events);
    assert_eq!(got[0], "started 1");
    assert!(got[1].starts_with("partial 1: "), "{got:?}");
    assert!(
        got[2].starts_with("failed 1: the scanner disconnected"),
        "{got:?}"
    );
    assert!(got[3].starts_with("disconnected Some("), "{got:?}");
    assert_eq!(got[4], format!("failed 2: {NOT_SCANNED}"));
    assert!(session.is_remote(), "the network link stays up");

    // The same rows a local scanner lost at the same point hands over, byte for byte.
    let (local_session, local_events) = Session::start_with(SimSpeed::new(0.0));
    connect(&local_session, &local_events, Source::Simulator);
    local_session.sim_faults().unplug_after(2);
    local_session.send(Command::Scan(vec![job(1), job(2)]));
    let (local_got, local_partials) = until_idle(&local_events);
    assert_eq!(got[1], local_got[1]);
    assert_eq!(partials, local_partials);
    assert!(partials[0].height > 0);
}

/// Runs `f`, failing the test if it takes more than 20 s (a hung handshake).
fn timed<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(20))
        .expect("no answer within 20 s")
}

fn pairing_host(code: &str) -> Host {
    Host::start(HostConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        secret: secret(),
        source: HostSource::Simulator,
        name: "test host".into(),
        sim_speed: SimSpeed::new(0.0),
        pairing: Some(PairingCode::parse(code).unwrap()),
        hold: HoldConfig::default(),
    })
    .unwrap()
}

fn try_pair(host: &Host, code: &str) -> Result<pairing::Paired, LinkError> {
    let address = host.addr().to_string();
    let code = PairingCode::parse(code).unwrap();
    timed(move || pairing::pair(&address, &code))
}

#[test]
fn pairing_by_code_hands_over_the_secret_and_then_connects() {
    let host = pairing_host("1234 5678");
    assert_eq!(host.pairing(), PairingStatus::Open { failures: 0 });
    let paired = try_pair(&host, "12345678").unwrap();
    assert_eq!(paired.host, "test host");
    assert_eq!(paired.secret, secret());
    assert!(matches!(
        host.pairing(),
        PairingStatus::Ended(PairingEnd::Paired(_))
    ));
    // One code pairs once.
    let err = try_pair(&host, "12345678").unwrap_err();
    assert!(matches!(err, LinkError::NotPairing), "{err:?}");
    assert!(err.to_string().contains("--pair"), "{err}");
    // The paired secret connects with the normal handshake.
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(
        &session,
        &events,
        Source::Remote(RemoteHost {
            address: host.addr().to_string(),
            secret: paired.secret,
        }),
    );
    assert!(session.is_remote());
}

#[test]
fn wrong_codes_are_refused_and_end_pairing_mode() {
    let host = pairing_host("1234 5678");
    for n in 1..=pairing::MAX_FAILURES {
        let t = Instant::now();
        let err = try_pair(&host, "8765 4321").unwrap_err();
        assert!(matches!(err, LinkError::WrongCode), "{err:?}");
        assert!(err.to_string().contains("does not match"), "{err}");
        assert!(
            t.elapsed() >= Duration::from_millis(500),
            "refused after a pause"
        );
        if n < pairing::MAX_FAILURES {
            assert_eq!(host.pairing(), PairingStatus::Open { failures: n });
        }
    }
    assert_eq!(host.pairing(), PairingStatus::Ended(PairingEnd::WrongCodes));
    // Even the right code is too late now.
    let err = try_pair(&host, "1234 5678").unwrap_err();
    assert!(matches!(err, LinkError::NotPairing), "{err:?}");
    // Normal connections are unaffected.
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
}

#[test]
fn leaving_after_the_hosts_pairing_message_still_counts_as_a_try() {
    use spake2::{Ed25519Group, Identity, Password, Spake2};
    let host = pairing_host("1234 5678");
    let addr = host.addr();
    timed(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        let mut hello = *b"FXDR\0\0\0\x02";
        hello[4..6].copy_from_slice(&wire::VERSION.to_be_bytes());
        s.write_all(&hello).unwrap();
        let mut reply = [0u8; 8];
        s.read_exact(&mut reply).unwrap();
        assert_eq!(&reply[6..], &[0, 0], "the host goes on");
        let (_, msg) = Spake2::<Ed25519Group>::start_a(
            &Password::new(b"00000000"),
            &Identity::new(b"flexdrum app"),
            &Identity::new(b"flexdrum scanner host"),
        );
        s.write_all(&(msg.len() as u16).to_be_bytes()).unwrap();
        s.write_all(&msg).unwrap();
        let mut theirs = [0u8; 35];
        s.read_exact(&mut theirs).unwrap();
        // Gone without trying the key: no offline test is possible, and the try is spent.
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.pairing() != (PairingStatus::Open { failures: 1 }) {
        assert!(Instant::now() < deadline, "{:?}", host.pairing());
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn pairing_with_a_host_that_is_not_pairing_says_so() {
    let host = host(0.0);
    let address = host.addr().to_string();
    let err = timed(move || pairing::pair(&address, &PairingCode::generate())).unwrap_err();
    assert!(matches!(err, LinkError::NotPairing), "{err:?}");
    assert_eq!(host.pairing(), PairingStatus::Off);
}

#[test]
fn a_recorded_pairing_shows_neither_the_code_nor_the_secret() {
    let host = pairing_host("2468 1357");
    let (proxy, log) = recording_proxy(host.addr());
    let address = proxy.to_string();
    let code = PairingCode::parse("2468 1357").unwrap();
    let paired = timed(move || pairing::pair(&address, &code)).unwrap();
    assert_eq!(paired.secret, secret());
    let seen = log.lock().unwrap().clone();
    assert!(seen.len() > 100, "{} bytes recorded", seen.len());
    let has = |needle: &[u8]| seen.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"24681357"));
    assert!(!has(SECRET.as_bytes()) && !has(b"TEST1"));
}

/// A proxy that keeps a copy of every byte both ways.
fn recording_proxy(to: SocketAddr) -> (SocketAddr, std::sync::Arc<std::sync::Mutex<Vec<u8>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keep = log.clone();
    thread::spawn(move || {
        let (a, _) = l.accept().unwrap();
        let b = TcpStream::connect(to).unwrap();
        let pipe = |mut from: TcpStream,
                    mut to: TcpStream,
                    log: std::sync::Arc<std::sync::Mutex<Vec<u8>>>| {
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = from.read(&mut buf) {
                    if n == 0 || to.write_all(&buf[..n]).is_err() {
                        break;
                    }
                    log.lock().unwrap().extend_from_slice(&buf[..n]);
                }
                let _ = to.shutdown(std::net::Shutdown::Both);
            })
        };
        pipe(a.try_clone().unwrap(), b.try_clone().unwrap(), keep.clone());
        pipe(b, a, keep);
    });
    (addr, log)
}
