//! Network scanning with the simulator on both ends, over localhost.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use flexdrum_imaging::image::Image;
use flextight::firmware::Kit;
use flextight::frames::FRAMES_848;
use flextight::model::Model;
use flextight::scanner::ScanRequest;
use flextight::sim::SimSpeed;

/// What a job the network cut short fails with, and the jobs it never started.
const HOST_LOST: &str = "the connection to the scanner host was lost";
const NOT_SCANNED: &str = "not scanned: the connection to the scanner was lost";
use super::host::{HoldConfig, Host, HostConfig, HostSource};
use super::pairing::{self, PairingCode, PairingEnd, PairingStatus};
use super::wire::{self, LinkError};
use super::{RemoteHost, Secret};
use crate::spill::{MEMORY_BOUND, Spill};
use crate::{Command, Event, LiveTarget, ScanJob, Session, Source, Step, StepError};
use flextight::focus::FocusUse;

const SECRET: &str = "TEST1-SECRT-FOR22-THE33-HOST4";

fn secret() -> Secret {
    Secret::parse(SECRET).unwrap()
}

fn test_info() -> super::compat::HostInfo {
    super::compat::HostInfo {
        version: "0.1.0".into(),
        install: super::compat::Install::Standalone,
    }
}

fn host(speed: f32) -> Host {
    host_holding(speed, in_memory())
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
        info: test_info(),
        update: None,
        firmware: None,
        accept_firmware: false,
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
        ..HoldConfig::new(Spill::new(dir.to_path_buf(), 0))
    }
}

/// Holds scans as a host does by default: the test scans fit in memory.
fn in_memory() -> HoldConfig {
    let dir = std::env::temp_dir().join(format!("flexdrum-held-test-{}", std::process::id()));
    HoldConfig::new(Spill::new(dir, MEMORY_BOUND))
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
            Event::Error { during, error } => panic!("{}", error.describe(during)),
            _ => {}
        }
    }
    while !matches!(recv(events), Event::Usage(_)) {}
    (got, images)
}

fn remote(addr: SocketAddr, secret: &str) -> Source {
    Source::Remote(RemoteHost {
        wake: None,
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
            Event::Disconnected {
                reason, watching, ..
            } => got.push(format!("disconnected {reason:?} {watching}")),
            Event::Error { during, error } => got.push(format!("error {}", error.describe(during))),
            _ => {}
        }
    }
}

fn connect(session: &Session, events: &async_channel::Receiver<Event>, source: Source) {
    session.send(Command::Connect(source));
    loop {
        match recv(events) {
            Event::Connected { .. } => break,
            Event::Error { during, error } => panic!("{}", error.describe(during)),
            _ => {}
        }
    }
    while !matches!(recv(events), Event::Usage(_)) {}
}

/// What a local simulator delivers for the same work, to compare with.
fn local(work: impl FnOnce(&Session)) -> Vec<Image> {
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, Source::Simulator(Model::F848));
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

/// A crop of `job(1)` with autofocus on, the sweep reading a line with detail.
fn focus_job(id: u64) -> ScanJob {
    let mut j = job(id);
    let r = &mut j.request;
    (r.crop_left, r.crop_top, r.crop_width, r.crop_height) = (2.0, 2.0, 2.0, 0.5);
    r.autofocus = true;
    r.focus_line_cm = Some(2.1);
    j
}

/// What a session answers to a focus check, up to Idle: the sweep, or the error's text.
fn checked(events: &async_channel::Receiver<Event>) -> Result<flextight::focus::Sweep, String> {
    let mut got = Err("no answer".to_string());
    loop {
        match recv(events) {
            Event::FocusChecked(s) => got = Ok(s),
            Event::Error { during, error } => got = Err(error.describe(during)),
            Event::Idle => return got,
            _ => {}
        }
    }
}

/// The `ScanInfo` of each scan up to Idle.
fn scanned_infos(events: &async_channel::Receiver<Event>) -> Vec<flextight::scanner::ScanInfo> {
    let mut infos = Vec::new();
    loop {
        match recv(events) {
            Event::Scanned { info, .. } => infos.push(info),
            Event::Error { during, error } => panic!("{}", error.describe(during)),
            Event::Idle => return infos,
            _ => {}
        }
    }
}

#[test]
fn focus_check_and_autofocus_scans_work_over_the_network_as_locally() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    let (local_session, local_events) = Session::start_with(SimSpeed::new(0.0));
    connect(
        &local_session,
        &local_events,
        Source::Simulator(Model::F848),
    );

    // Check focus: the same sweep comes back from the host as from a local scanner.
    let req = focus_job(1).request;
    session.send(Command::CheckFocus(req.clone()));
    local_session.send(Command::CheckFocus(req));
    let (remote_sweep, local_sweep) = (checked(&events).unwrap(), checked(&local_events).unwrap());
    assert_eq!(
        (remote_sweep.range, remote_sweep.scores.len()),
        (20000, 400)
    );
    assert!(remote_sweep.offset.is_some_and(|by| by.abs() <= 25));
    // JSON carries the scores to within the last bit; the correction is the same.
    assert_eq!(
        (remote_sweep.offset, remote_sweep.range),
        (local_sweep.offset, local_sweep.range)
    );
    assert_eq!(remote_sweep.scores.len(), local_sweep.scores.len());
    for (r, l) in remote_sweep.scores.iter().zip(&local_sweep.scores) {
        assert!((r - l).abs() <= 1e-12 * l.abs().max(1.0), "{r} vs {l}");
    }

    // A batch with autofocus on: each scan says what autofocus did, as it would locally.
    let jobs = || vec![focus_job(2), job(3)];
    session.send(Command::Scan(jobs()));
    local_session.send(Command::Scan(jobs()));
    let (remote_infos, local_infos) = (scanned_infos(&events), scanned_infos(&local_events));
    let focus: Vec<_> = remote_infos.iter().map(|i| i.focus).collect();
    assert!(
        matches!(focus[0], FocusUse::Corrected(by) if by.abs() <= 25),
        "{focus:?}"
    );
    assert_eq!(focus[1], FocusUse::Off);
    assert_eq!(
        focus,
        local_infos.iter().map(|i| i.focus).collect::<Vec<_>>()
    );

    // A preview cannot be checked: the host says why, as a local session does.
    let mut preview_req = job(4).request;
    preview_req.preview = true;
    session.send(Command::CheckFocus(preview_req));
    let e = checked(&events).unwrap_err();
    assert!(e.starts_with("Cannot check the focus"), "{e}");
}

/// What a session answers to a detail scan, up to Idle: the image, or the error's text.
fn detailed(
    events: &async_channel::Receiver<Event>,
) -> Result<flexdrum_imaging::image::Image, String> {
    let mut got = Err("no answer".to_string());
    loop {
        match recv(events) {
            Event::Detail { image, .. } => got = Ok(image),
            Event::Error { during, error } => got = Err(error.describe(during)),
            Event::Idle => return got,
            _ => {}
        }
    }
}

#[test]
fn a_detail_scans_over_the_network_as_locally() {
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    let (local_session, local_events) = Session::start_with(SimSpeed::new(0.0));
    connect(
        &local_session,
        &local_events,
        Source::Simulator(Model::F848),
    );

    let mut req = job(1).request;
    (req.crop_left, req.crop_top, req.crop_width, req.crop_height) = (2.0, 2.0, 0.3, 0.2);
    session.send(Command::Detail(req.clone()));
    local_session.send(Command::Detail(req));
    let (remote, local) = (detailed(&events).unwrap(), detailed(&local_events).unwrap());
    assert!(remote.width > 0 && remote.height > 0);
    assert_eq!(
        (remote.width, remote.height, &remote.data),
        (local.width, local.height, &local.data)
    );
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
            Event::Error { during, error } => {
                let e = error.describe(during);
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
            Event::Error { during, error } => panic!("{}", error.describe(during)),
            Event::JobFailed { error, .. } => panic!("{error}"),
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
            watching: false,
            ..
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
    let (got, images) = until_idle(events);
    // The rows that arrived come back as a partial scan first, for the user to keep if the host
    // never comes back (#307): the first rows of the scan, as a whole scan has them.
    assert!(got[0].starts_with("partial 1: "), "{got:?}");
    let partial = &images[0];
    assert!(partial.height > 0, "{got:?}");
    let whole = local(|s| s.send(Command::Scan(vec![job(1)]))).remove(0);
    assert!(partial.height < whole.height);
    assert_eq!(partial.data[..], whole.data[..partial.data.len()]);
    assert!(
        got[1].starts_with(&format!("failed 1: {HOST_LOST}")),
        "{got:?}"
    );
    assert!(
        got[2].starts_with("disconnected Some(\"Lost the connection to the scanner host"),
        "{got:?}"
    );
    assert_eq!(
        got[3..],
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
    assert!(matches!(
        recv(&events),
        Event::Error { during: Step::Preview, error: StepError::NoScanner { why: Some(why), .. } }
            if why.contains("Lost the connection")
    ));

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
            Event::Error { during, error } => panic!("{}", error.describe(during)),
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
            Event::Error { during, error } => panic!("{}", error.describe(during)),
            Event::JobFailed { error, .. } => panic!("{error}"),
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

    // A file left by a host that was killed goes once it is stale.
    let (stale, young) = (
        dir.join("flexdrum-held-1-0.rows"),
        dir.join("flexdrum-held-1-1.rows"),
    );
    let other = dir.join("notes.txt");
    for f in [&stale, &young, &other] {
        std::fs::write(f, [0u8; 6]).unwrap();
    }
    let two_days_ago = std::time::SystemTime::now() - Duration::from_secs(2 * 24 * 3600);
    for f in [&stale, &other] {
        std::fs::File::options()
            .write(true)
            .open(f)
            .unwrap()
            .set_modified(two_days_ago)
            .unwrap();
    }
    let _host = host_holding(0.0, spilling(&dir, Duration::from_secs(600)));
    assert!(!stale.exists());
    assert!(young.exists(), "too young");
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
        matches!(
            failed,
            Some(crate::JobFailure::Scanner(flextight::Error::Disconnected(
                _
            )))
        ),
        "the scanner's failure, not the network's: {failed:?}"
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
    assert!(got[0].starts_with("partial 1: "), "{got:?}");
    assert!(
        got[1].starts_with(&format!("failed 1: {HOST_LOST}")),
        "{got:?}"
    );
    assert!(got[2].starts_with("disconnected Some("), "{got:?}");
    assert_eq!(got.len(), 6, "{got:?}");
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
    connect(
        &local_session,
        &local_events,
        Source::Simulator(Model::F848),
    );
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
        hold: in_memory(),
        info: test_info(),
        update: None,
        firmware: None,
        accept_firmware: false,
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
    assert!(err.to_string().contains("new pairing code"), "{err}");
    // The paired secret connects with the normal handshake.
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(
        &session,
        &events,
        Source::Remote(RemoteHost {
            wake: None,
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

/// Cancels once a scan's rows are arriving.
#[derive(Default)]
struct CancelWhenScanning {
    scanning: std::cell::Cell<bool>,
    phases: Vec<String>,
}

impl flextight::api::Observer for CancelWhenScanning {
    fn progress(&mut self, _: f32, message: &str) {
        if self.phases.last().is_none_or(|p| p != message) {
            self.phases.push(message.to_owned());
        }
        if message == flextight::api::phase::SCANNING {
            self.scanning.set(true);
        }
    }

    fn canceled(&self) -> bool {
        self.scanning.get()
    }
}

fn small_spec() -> flextight::api::ScanSpec {
    use flextight::api::{Film, ScanSpec, Window};
    let window = Window::Normalized {
        left: 0.2,
        top: 0.2,
        right: 0.6,
        bottom: 0.4,
    };
    ScanSpec::new("60x60", window, Some(800.0), Film::Negative)
}

#[test]
fn a_remote_session_scans_as_a_local_one_does() {
    use flextight_remote::RemoteSession;
    let host = host(0.0);
    let mut remote = RemoteSession::connect(&host.addr().to_string(), &secret()).unwrap();
    let mut local = flextight::api::Session::open_sim(flextight::sim::SimConfig {
        speed: SimSpeed::new(0.0),
        ..flextight::sim::SimConfig::from_env(SimSpeed::INSTANT, Some(crate::load_sim_image))
    })
    .unwrap();
    assert!(remote.simulated());
    assert_eq!(remote.capabilities(), &local.capabilities());
    assert_eq!(remote.serial(), local.serial());

    let found = remote.detect_holder(&mut ()).unwrap();
    assert_eq!(found, local.detect_holder(&mut ()).unwrap());

    let spec = small_spec();
    let (a, b) = (
        remote.scan(&spec, &mut ()).unwrap(),
        local.scan(&spec, &mut ()).unwrap(),
    );
    assert_eq!((a.width, a.height, a.dpi), (b.width, b.height, b.dpi));
    assert_eq!(
        (&a.model, &a.frame, a.white_level),
        (&b.model, &b.frame, b.white_level)
    );
    assert_eq!(a.data, b.data, "the same pixels");

    // No frame named: the holder's, read first, as a local session does.
    let whole = flextight::api::ScanSpec {
        preview: true,
        ..Default::default()
    };
    let (a, b) = (
        remote.scan(&whole, &mut ()).unwrap(),
        local.scan(&whole, &mut ()).unwrap(),
    );
    assert_eq!((a.frame, a.width, a.height), (b.frame, b.width, b.height));
    drop(remote);
    wait_until("the host lets its client go", || host.client().is_none());
}

#[test]
fn a_remote_scan_is_canceled_by_its_observer_and_the_session_scans_again() {
    use flextight_remote::RemoteSession;
    let host = host(1.0);
    let mut remote = RemoteSession::connect(&host.addr().to_string(), &secret()).unwrap();
    let mut obs = CancelWhenScanning::default();
    let err = remote.scan(&small_spec(), &mut obs).unwrap_err();
    // A remote cancel hands back no rows.
    assert!(err.partial.is_none());
    let err = err.error;
    assert!(err.is_canceled(), "{err:?}");
    assert!(!err.connection_lost() && !err.is_retryable());
    assert!(
        obs.phases
            .iter()
            .any(|p| p == flextight::api::phase::SCANNING)
    );
    host.session().sim_speed().set(0.0);
    let scan = remote.scan(&small_spec(), &mut ()).unwrap();
    assert!(scan.width > 0);
}

#[test]
fn a_remote_scan_whose_host_loses_its_scanner_hands_back_the_rows_read() {
    use flextight_remote::RemoteSession;
    let host = host(0.0);
    let mut remote = RemoteSession::connect(&host.addr().to_string(), &secret()).unwrap();
    let spec = small_spec();
    let whole = remote.scan(&spec, &mut ()).unwrap();
    host.session().sim_faults().unplug_after(3);
    let err = remote.scan(&spec, &mut ()).unwrap_err();
    assert!(err.error.connection_lost(), "{err:?}");
    let partial = err.partial.expect("the host sent the rows it read");
    let p = &partial.scan;
    assert!(p.height > 0 && p.height < whole.height, "{} rows", p.height);
    assert_eq!(partial.planned_rows, whole.height);
    assert_eq!(
        (p.width, p.dpi, &p.frame),
        (whole.width, whole.dpi, &whole.frame)
    );
    assert_eq!(p.data[..], whole.data[..p.data.len()], "the same rows");
}

#[test]
fn a_remote_session_with_a_wrong_secret_is_refused_clearly() {
    use flextight_remote::{Error, RemoteSession};
    let host = host(0.0);
    let wrong = Secret::parse("WRONG-SECRT-FOR22-THE33-HOST4").unwrap();
    let err = RemoteSession::connect(&host.addr().to_string(), &wrong)
        .err()
        .unwrap();
    assert!(matches!(err, Error::Refused(_)), "{err:?}");
    assert!(err.to_string().contains("refused the secret"), "{err}");
    assert!(!err.is_retryable());

    let nobody = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let err = RemoteSession::connect(&nobody.to_string(), &secret())
        .err()
        .unwrap();
    assert!(err.connection_lost(), "{err:?}");
}

#[test]
fn a_remote_session_whose_connection_dropped_between_calls_says_so() {
    use flextight_remote::RemoteSession;
    let host = host(0.0);
    let mut remote = RemoteSession::connect(&host.addr().to_string(), &secret()).unwrap();
    host.drop_client();
    wait_until("the host lets the client go", || host.client().is_none());
    let start = Instant::now();
    let err = remote.scan(&small_spec(), &mut ()).unwrap_err().error;
    assert!(err.connection_lost(), "{err:?}");
    assert!(start.elapsed() < Duration::from_secs(15), "no hang");
    let again = remote.detect_holder(&mut ()).unwrap_err();
    assert!(again.connection_lost(), "{again:?}");
}

fn remote_host(addr: SocketAddr, secret: &str) -> RemoteHost {
    RemoteHost {
        wake: None,
        address: addr.to_string(),
        secret: Secret::parse(secret).unwrap(),
    }
}

/// A host whose Update Host only counts: how often it updated and restarted.
fn updating_host(
    install: super::compat::Install,
    outcome: Result<String, String>,
) -> (Host, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let ran = Arc::new(AtomicUsize::new(0));
    let restarted = Arc::new(AtomicUsize::new(0));
    let (r, re) = (ran.clone(), restarted.clone());
    let host = Host::start(HostConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        secret: secret(),
        source: HostSource::Simulator,
        name: "test host".into(),
        sim_speed: SimSpeed::new(0.0),
        pairing: None,
        hold: in_memory(),
        info: super::compat::HostInfo {
            version: "0.1.0".into(),
            install,
        },
        update: Some(super::host::RemoteUpdate {
            run: Arc::new(move || {
                r.fetch_add(1, Ordering::SeqCst);
                outcome.clone()
            }),
            restart: Arc::new(move || {
                re.fetch_add(1, Ordering::SeqCst);
            }),
        }),
        firmware: None,
        accept_firmware: false,
    })
    .unwrap();
    (host, ran, restarted)
}

#[test]
fn update_host_runs_the_update_then_restarts() {
    use super::compat::Install;
    use super::update::{self, Refusal, UpdateError};
    let (host, ran, restarted) =
        updating_host(Install::Standalone, Ok("flexctl 0.1.0 -> 0.2.0".into()));
    let target = remote_host(host.addr(), SECRET);
    let said = timed(move || update::update_host(&target)).unwrap();
    assert_eq!(said, "flexctl 0.1.0 -> 0.2.0");
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    // The restart comes after the app has the outcome.
    let until = Instant::now() + Duration::from_secs(5);
    while restarted.load(Ordering::SeqCst) == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(restarted.load(Ordering::SeqCst), 1);

    // A wrong secret is refused before anything runs.
    let wrong = remote_host(host.addr(), "WRONG-SECRT-FOR22-THE33-HOST4");
    let err = timed(move || update::update_host(&wrong)).unwrap_err();
    assert!(
        matches!(err, UpdateError::Link(LinkError::Refused)),
        "{err:?}"
    );
    assert_eq!(ran.load(Ordering::SeqCst), 1);

    // A failed update says why and does not restart.
    let (host, _, restarted) = updating_host(Install::Standalone, Err("no network".into()));
    let target = remote_host(host.addr(), SECRET);
    let err = timed(move || update::update_host(&target)).unwrap_err();
    assert!(
        matches!(&err, UpdateError::Failed(m) if m == "no network"),
        "{err:?}"
    );
    assert_eq!(restarted.load(Ordering::SeqCst), 0);

    // A copy the app or a package manager owns is refused, with how it was installed.
    let (host, ran, _) = updating_host(Install::Homebrew, Ok(String::new()));
    let target = remote_host(host.addr(), SECRET);
    let err = timed(move || update::update_host(&target)).unwrap_err();
    let UpdateError::Refused(r) = err else {
        panic!("{err:?}");
    };
    assert_eq!(
        (r.why, r.host.install),
        (Refusal::Managed, Install::Homebrew)
    );
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn update_host_is_refused_when_off_or_busy() {
    use super::update::{self, Refusal, UpdateError};
    let off = host(0.0);
    let target = remote_host(off.addr(), SECRET);
    let err = timed(move || update::update_host(&target)).unwrap_err();
    assert!(
        matches!(&err, UpdateError::Refused(r) if r.why == Refusal::Off),
        "{err:?}"
    );

    let (host, ran, _) = updating_host(super::compat::Install::Standalone, Ok(String::new()));
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    connect(&session, &events, remote(host.addr(), SECRET));
    let target = remote_host(host.addr(), SECRET);
    let err = timed(move || update::update_host(&target)).unwrap_err();
    assert!(
        matches!(&err, UpdateError::Refused(r) if r.why == Refusal::Busy),
        "{err:?}"
    );
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

/// A host keeping its firmware in `root`, taking firmware from apps or not.
fn firmware_host(root: &std::path::Path, accept: bool) -> Host {
    Host::start(HostConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        secret: secret(),
        source: HostSource::Simulator,
        name: "test host".into(),
        sim_speed: SimSpeed::new(0.0),
        pairing: None,
        hold: in_memory(),
        info: test_info(),
        update: None,
        firmware: Some(root.to_path_buf()),
        accept_firmware: accept,
    })
    .unwrap()
}

/// The next firmware report, failing on an error.
fn host_firmware(events: &async_channel::Receiver<Event>) -> crate::HostFirmware {
    loop {
        match recv(events) {
            Event::HostFirmware(f) => return f,
            Event::Error { during, error } => panic!("{}", error.describe(during)),
            _ => {}
        }
    }
}

/// A checked synthetic set, as the app keeps it, and its files.
fn app_firmware(name: &str) -> (String, Vec<(flextight::firmware::import::Role, Vec<u8>)>) {
    use flextight::firmware::import;
    let src = scratch(&format!("{name}-src"));
    let root = scratch(&format!("{name}-app"));
    import::write_synthetic_848(&src, 185).unwrap();
    import::import(&src, &root, &[Model::F848], &mut |_: &str| {}).unwrap();
    let inst = import::installed(&root, Kit::P3).unwrap().unwrap();
    let files = import::installed_files(&inst).unwrap();
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(&root);
    (inst.manifest.source, files)
}

#[test]
fn an_app_sends_its_firmware_to_a_host_that_has_none() {
    let root = scratch("fw-host");
    let host = firmware_host(&root, true);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    session.send(Command::Connect(remote(host.addr(), SECRET)));
    // The Welcome says the host has none and takes a set.
    let first = host_firmware(&events);
    assert_eq!(first.installed, None);
    assert_eq!(first.error, None);
    assert!(first.accepts);
    let (source, files) = app_firmware("fw-send");
    assert!(session.send_firmware(&source, &files));
    let after = host_firmware(&events);
    assert_eq!(after.error, None);
    let m = after.installed.expect("the host keeps the set");
    assert_eq!(m.source, source);
    assert_eq!(m.status(), "Checked (not a known release)");
    // Stored on the host as a local import is.
    let stored = flextight::firmware::import::installed(&root, Kit::P3)
        .unwrap()
        .unwrap();
    assert_eq!(stored.manifest, m);
    // A broken set is refused and the stored one stays.
    let mut broken = files.clone();
    broken[1].1.truncate(10);
    assert!(session.send_firmware(&source, &broken));
    let refused = host_firmware(&events);
    assert!(refused.error.unwrap().contains("P3Main.bit"));
    assert_eq!(refused.installed, Some(m));
    session.send(Command::Disconnect);
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_host_keeps_the_firmware_of_each_scanner_family() {
    use flextight::firmware::import;
    let root = scratch("fw-kits");
    let host = firmware_host(&root, true);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    session.send(Command::Connect(remote(host.addr(), SECRET)));
    assert!(!host_firmware(&events).ready(Kit::Photo));
    let role = Kit::Photo.roles()[0];
    let files = [(role, import::synthetic_microcode(Kit::Photo))];
    assert!(session.send_firmware("Mac", &files));
    let after = host_firmware(&events);
    assert_eq!(after.error, None);
    assert!(after.ready(Kit::Photo) && !after.ready(Kit::P3));
    // Damage to one family's set is no answer to a good set for another.
    let kept = import::installed(&root, Kit::Photo).unwrap().unwrap();
    std::fs::write(kept.dir.join("manifest.json"), "damaged").unwrap();
    let (source, files) = app_firmware("fw-kits");
    assert!(session.send_firmware(&source, &files));
    let after = host_firmware(&events);
    assert_eq!(after.error, None);
    assert!(after.ready(Kit::P3) && !after.ready(Kit::Photo));
    session.send(Command::Disconnect);
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_host_can_refuse_firmware_from_apps() {
    let root = scratch("fw-refuse");
    let host = firmware_host(&root, false);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    session.send(Command::Connect(remote(host.addr(), SECRET)));
    assert!(!host_firmware(&events).accepts);
    let (source, files) = app_firmware("fw-refuse");
    assert!(session.send_firmware(&source, &files));
    let after = host_firmware(&events);
    assert_eq!(after.installed, None);
    assert!(after.error.unwrap().contains("does not take firmware"));
    assert!(
        flextight::firmware::import::installed(&root, Kit::P3)
            .unwrap()
            .is_none()
    );
    session.send(Command::Disconnect);
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_host_that_keeps_no_firmware_says_nothing() {
    // The test hosts keep no firmware, as a host older than the firmware feature: no report.
    let host = host(0.0);
    let (session, events) = Session::start_with(SimSpeed::new(0.0));
    session.send(Command::Connect(remote(host.addr(), SECRET)));
    loop {
        match recv(&events) {
            Event::HostFirmware(f) => panic!("unexpected {f:?}"),
            Event::Connected { .. } => break,
            _ => {}
        }
    }
    session.send(Command::Disconnect);
}
