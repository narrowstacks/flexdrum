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
use super::host::{Host, HostConfig, HostSource};
use super::wire::{self, LinkError, ToClient, ToHost, WireEvent};
use super::{RemoteHost, Secret};
use crate::{Command, Event, LiveTarget, NOT_SCANNED, ScanJob, Session, Source};

const SECRET: &str = "TEST1-SECRT-FOR22-THE33-HOST4";

fn secret() -> Secret {
    Secret::parse(SECRET).unwrap()
}

fn host(speed: f32) -> Host {
    Host::start(HostConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        secret: secret(),
        source: HostSource::Simulator,
        name: "test host".into(),
        sim_speed: SimSpeed::new(speed),
    })
    .unwrap()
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

#[test]
fn a_dropped_connection_mid_scan_fails_the_batch_like_a_lost_scanner_and_reconnects() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    hold_mid_scan(&host, &session, &events);
    session.sever_remote();
    let (got, _) = until_idle(&events);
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
    // Asking again without a connection says why.
    preview(&session);
    assert!(matches!(recv(&events), Event::Error(e) if e.contains("Lost the connection")));

    // The host stopped the scan (the hold let go) and took the scanner back.
    let start = Instant::now();
    while host.client().is_some() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "host never settled"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(host.session().hold().state(), crate::HoldState::Off);

    session.send(Command::Reconnect);
    loop {
        match recv(&events) {
            Event::Connected { reconnected, .. } => {
                assert!(reconnected);
                break;
            }
            Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    session.send(Command::Scan(vec![job(4)]));
    let (got, scans) = until_idle(&events);
    assert_eq!(got, ["started 4", "scanned 4", "idle"]);
    assert_eq!(scans, local(|s| s.send(Command::Scan(vec![job(4)]))));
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
