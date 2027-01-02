//! The protocol between two ends on localhost, without a scanner host.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

use flextight::frames::FRAMES_848;
use flextight::scanner::ScanRequest;

use crate::wire::{self, LinkError, ToClient, ToHost, WireEvent};
use crate::{LiveTarget, RemoteHost, ScanJob, Secret};

const SECRET: &str = "TEST1-SECRT-FOR22-THE33-HOST4";

fn secret() -> Secret {
    Secret::parse(SECRET).unwrap()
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

/// A real `ScanInfo`, from a simulator scan.
fn sim_info() -> flextight::scanner::ScanInfo {
    let mut sim = flextight::api::Session::open_sim(flextight::sim::SimConfig::default()).unwrap();
    let spec = flextight::api::ScanSpec {
        preview: true,
        ..flextight::api::ScanSpec::new("60x60", Default::default(), None, Default::default())
    };
    sim.scan(&spec, &mut ()).unwrap().info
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
            wake: None,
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
            wake: None,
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
    let t = thread::spawn(move || wire::host_handshake(&h, &secret(), &info()).map(|x| (x, h)));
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
        ToHost::identify(crate::ClientId::generate()),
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
            model: Some("848".into()),
        },
        WireEvent::Disconnected {
            reason: Some("gone".into()),
            watching: true,
            lost: None,
        },
        WireEvent::Progress {
            fraction: 0.1 + 0.2,
            message: "Scanning".into(),
        },
        WireEvent::HolderChanged {
            message: "m".into(),
            left: 2,
            mismatch: None,
        },
        WireEvent::HolderDetected {
            detection: flextight::holders::Detection::Code(0x4321),
            frame: Some(frame),
        },
        WireEvent::JobStarted { job: 3 },
        WireEvent::JobFailed {
            job: 3,
            error: wire::WireJobFailure::Scanner(wire::WireError::Io("e".into())),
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
        WireEvent::Error {
            during: crate::Step::HolderRead,
            error: wire::WireStepError::NoScanner {
                why: Some("x".into()),
                lost: None,
            },
        },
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
    let t = thread::spawn(move || wire::host_handshake(&h, &secret(), &info()).map(|x| (x, h)));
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

fn info() -> crate::compat::HostInfo {
    crate::compat::HostInfo {
        version: "0.1.0".into(),
        install: crate::compat::Install::Standalone,
    }
}

#[test]
fn another_major_version_is_refused_with_the_hosts_info() {
    let (mut c, h) = pair();
    let t = thread::spawn(move || wire::host_handshake(&h, &secret(), &info()).err());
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
    // Then the host's info, in one frame.
    let mut len = [0u8; 2];
    c.read_exact(&mut len).unwrap();
    let mut json = vec![0u8; usize::from(u16::from_be_bytes(len))];
    c.read_exact(&mut json).unwrap();
    assert_eq!(
        serde_json::from_slice::<crate::compat::HostInfo>(&json).unwrap(),
        info()
    );
    let err = t.join().unwrap().unwrap();
    assert!(matches!(err, LinkError::Incompatible(_)), "{err:?}");

    // A newer client against this host: the host is the one to update, with its command.
    let (c, h) = pair();
    let t = thread::spawn(move || wire::host_handshake(&h, &secret(), &info()).err());
    let err = wire::client_hello_as(&c, wire::Intent::Connect, None, wire::VERSION + 1).err();
    t.join().unwrap();
    let Some(LinkError::Incompatible(m)) = err else {
        panic!("{err:?}");
    };
    assert_eq!(m.host, Some(info()));
    assert_eq!(m.update(), crate::compat::Update::Host);
    assert_eq!(m.host_command(), Some("flexctl self-update"));

    // A host too old to send its info (version 5 and before): the client still says which
    // end to update.
    for (theirs, update) in [
        (wire::VERSION - 1, crate::compat::Update::Host),
        (wire::VERSION + 1, crate::compat::Update::App),
    ] {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let fake = thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut h = [0u8; 8];
            s.read_exact(&mut h).unwrap();
            let mut reply = *b"FXDR\0\0\0\x01";
            reply[4..6].copy_from_slice(&theirs.to_be_bytes());
            s.write_all(&reply).unwrap();
        });
        let c = TcpStream::connect(addr).unwrap();
        wire::prepare(&c).unwrap();
        let err = wire::client_handshake(&c, &secret()).err().unwrap();
        let LinkError::Incompatible(m) = &err else {
            panic!("{err:?}");
        };
        assert_eq!(
            (m.theirs, m.host.clone(), m.update()),
            (theirs, None, update)
        );
        fake.join().unwrap();
    }
}

#[test]
fn the_client_reserves_a_scan_from_its_first_band_or_refuses_it() {
    let band = |first, total, rows: usize| crate::RowBand {
        target: LiveTarget::Job(1),
        width: 8000,
        total,
        first,
        data: vec![7; rows * 8000 * 3],
    };
    let mut rows = wire::Assembly::default();
    rows.add(&band(0, 3, 2)).unwrap();
    rows.add(&band(2, 3, 1)).unwrap();
    let image = rows.finish(LiveTarget::Job(1), 8000, 3).unwrap();
    assert_eq!(image.data.capacity(), image.data.len());

    // An image too large to hold (206 TB, past any address space) fails its first band with the
    // reason; the rest are dropped without another error, and it never finishes.
    let err = rows.add(&band(0, u32::MAX, 1)).unwrap_err();
    assert!(err.contains("MB of memory"), "{err}");
    rows.add(&band(1, u32::MAX, 1)).unwrap();
    assert!(rows.finish(LiveTarget::Job(1), 8000, u32::MAX).is_none());
}
