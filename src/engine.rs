use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::io;
use std::net::IpAddr;
use std::time::{Duration, Instant};

pub use crate::signals::Signals;

/// A reply from the network. ARP replies carry no sequence number.
#[derive(Debug, Clone)]
pub struct Reply {
    pub from: IpAddr,
    pub seq: Option<u16>,
    pub bytes: usize,
    pub mac: Option<[u8; 6]>,
    pub at: Instant,
    /// Set when this is an ICMP error about the ping sent to `from` with
    /// `seq`, instead of an answer.
    pub icmp_error: Option<IcmpError>,
}

/// An ICMP error about one of our echo requests, such as host unreachable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcmpError {
    /// The router or host that sent it.
    pub from: IpAddr,
    /// What it says, as fping words it: "ICMP Host Unreachable".
    pub message: String,
    pub v6: bool,
}

const BURST: usize = 32;

pub trait Transport {
    fn send(&mut self, addr: IpAddr, scope: u32, seq: u16) -> io::Result<()>;
    /// Waits up to `timeout` and returns whatever replies arrived.
    fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>>;
}

/// Waits for one of `fds` to be readable, or a signal to be caught.
pub fn poll(fds: &mut [libc::pollfd], timeout: Duration) -> io::Result<()> {
    let wake = crate::signals::wake_fd();
    let mut all = fds.to_vec();
    if let Some(fd) = wake {
        all.push(libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
    }
    // SAFETY: all is a valid slice of pollfd for the duration of the call.
    let rc = unsafe {
        libc::poll(
            all.as_mut_ptr(),
            all.len() as libc::nfds_t,
            poll_ms(timeout),
        )
    };
    if rc < 0 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
    for (fd, polled) in fds.iter_mut().zip(&all) {
        fd.revents = polled.revents;
    }
    if let (Some(fd), Some(last)) = (wake, all.last())
        && last.revents != 0
    {
        crate::signals::drain(fd);
    }
    Ok(())
}

/// poll(2) timeout in ms, rounded up so we don't spin on sub-millisecond
/// waits, and capped instead of wrapping for very long ones.
fn poll_ms(timeout: Duration) -> libc::c_int {
    timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Pings per target. None means stop at the first reply (alive check).
    pub count: Option<u32>,
    pub period: Duration,
    pub timeout: Duration,
    pub retries: u32,
    pub backoff: f64,
    pub interval: Duration,
    /// Keep each ping's round trip time in `Host::rtts` (for -C).
    pub record_pings: bool,
    /// Call `on_snapshot` this often (for -Q), as SIGQUIT does.
    pub report_every: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct Host {
    pub name: String,
    pub addr: IpAddr,
    pub scope: u32,
    pub sent: u32,
    pub received: u32,
    pub min: Option<Duration>,
    pub max: Option<Duration>,
    pub sum: Duration,
    /// Pings that timed out.
    pub lost: u32,
    pub mac: Option<[u8; 6]>,
    pub error: Option<String>,
    /// Round trip time of each ping sent, None if unanswered, when
    /// `Config::record_pings` is set.
    pub rtts: Vec<Option<Duration>>,
    /// Counts since the last SIGQUIT snapshot.
    pub split: Split,
    done: bool,
    next_send: Option<Instant>,
    next_ping: u32,
    attempt: u32,
    cur_timeout: Duration,
    pending: Vec<u16>,
}

impl Host {
    pub fn new(name: String, addr: IpAddr, scope: u32) -> Self {
        Host {
            name,
            addr,
            scope,
            sent: 0,
            received: 0,
            min: None,
            max: None,
            sum: Duration::ZERO,
            lost: 0,
            mac: None,
            error: None,
            rtts: Vec::new(),
            split: Split::default(),
            done: false,
            next_send: None,
            next_ping: 0,
            attempt: 0,
            cur_timeout: Duration::ZERO,
            pending: Vec::new(),
        }
    }

    pub fn alive(&self) -> bool {
        self.received > 0
    }

    /// Counts a reply with this round trip time.
    pub fn record(&mut self, rtt: Duration) {
        self.received += 1;
        self.sum += rtt;
        self.min = Some(self.min.map_or(rtt, |m| m.min(rtt)));
        self.max = Some(self.max.map_or(rtt, |m| m.max(rtt)));
        self.split.record(rtt);
    }

    pub fn avg(&self) -> Option<Duration> {
        (self.received > 0).then(|| self.sum / self.received)
    }

    pub fn loss_pct(&self) -> u32 {
        if self.sent == 0 {
            return 0;
        }
        let lost = (self.sent - self.received.min(self.sent)) as u64;
        (lost * 100 / self.sent as u64) as u32
    }

    /// Loss so far for the per-ping lines: answered and timed out pings
    /// only, so one still in flight doesn't count as lost.
    pub fn running_loss_pct(&self) -> u32 {
        let done = self.received as u64 + self.lost as u64;
        if done == 0 {
            return 0;
        }
        (self.lost as u64 * 100 / done) as u32
    }
}

/// Pings answered or given up on since the last interim report, and the
/// replies among them. Like fping, a ping still in flight isn't counted.
#[derive(Debug, Default, Clone)]
pub struct Split {
    pub sent: u32,
    pub received: u32,
    pub min: Option<Duration>,
    pub max: Option<Duration>,
    pub sum: Duration,
}

impl Split {
    fn record(&mut self, rtt: Duration) {
        self.sent += 1;
        self.received += 1;
        self.sum += rtt;
        self.min = Some(self.min.map_or(rtt, |m| m.min(rtt)));
        self.max = Some(self.max.map_or(rtt, |m| m.max(rtt)));
    }

    pub fn avg(&self) -> Option<Duration> {
        (self.received > 0).then(|| self.sum / self.received)
    }
}

#[derive(Debug)]
pub enum Event {
    /// First reply in alive-check mode.
    Alive {
        rtt: Duration,
    },
    /// All retries timed out in alive-check mode.
    Unreachable,
    /// A reply in count mode.
    Reply {
        ping: u32,
        bytes: usize,
        rtt: Duration,
    },
    /// A ping went unanswered in count mode.
    Timeout {
        ping: u32,
    },
    SendError {
        error: String,
    },
    /// An ICMP error came back for a ping. The ping still times out.
    IcmpError(IcmpError),
    /// Another reply to a ping that was already answered.
    Duplicate {
        ping: u32,
        bytes: usize,
        rtt: Duration,
    },
}

#[derive(Debug, Default, Clone)]
pub struct Totals {
    pub sent: u64,
    pub received: u64,
    pub timeouts: u64,
    /// ICMP errors about our pings.
    pub other_icmp: u64,
    /// Replies to pings that were already answered. Not in `received`.
    pub duplicates: u64,
    /// Replies that came after their ping was given up on. Not in `received`.
    pub late: u64,
    pub min: Option<Duration>,
    pub max: Option<Duration>,
    pub sum: Duration,
    pub elapsed: Duration,
}

impl Totals {
    /// Counts a reply with this round trip time.
    pub fn record(&mut self, rtt: Duration) {
        self.received += 1;
        self.sum += rtt;
        self.min = Some(self.min.map_or(rtt, |m| m.min(rtt)));
        self.max = Some(self.max.map_or(rtt, |m| m.max(rtt)));
    }

    pub fn avg(&self) -> Option<Duration> {
        (self.received > 0)
            .then(|| Duration::from_nanos((self.sum.as_nanos() / self.received as u128) as u64))
    }
}

struct Probe {
    host: usize,
    ping: u32,
    sent: Instant,
    deadline: Instant,
}

/// A ping that got its reply or was given up on, kept to spot duplicate
/// and late replies.
struct Finished {
    host: usize,
    ping: u32,
    sent: Instant,
    answered: bool,
}

/// Like fping, a reply more than this long after its ping isn't matched to it.
const MATCH_WINDOW: Duration = Duration::from_secs(10);

/// Pings the hosts until each is done, or until `signals` asks to stop.
/// `on_snapshot` is called when `signals` asks for interim statistics, with
/// true, or when a -Q report is due, with false. After it each host's split
/// counts start over.
pub fn run<T: Transport>(
    transport: &mut T,
    hosts: &mut [Host],
    cfg: &Config,
    signals: &Signals,
    mut on_event: impl FnMut(&Host, Event),
    mut on_snapshot: impl FnMut(&[Host], bool),
) -> io::Result<Totals> {
    let start = Instant::now();
    let mut totals = Totals::default();
    let mut sends: BinaryHeap<Reverse<(Instant, usize)>> = BinaryHeap::new();
    let mut deadlines: BinaryHeap<Reverse<(Instant, u16)>> = BinaryHeap::new();
    let mut probes: HashMap<u16, Probe> = HashMap::new();
    let mut finished: HashMap<u16, Finished> = HashMap::new();
    let mut by_addr: HashMap<IpAddr, Vec<usize>> = HashMap::new();
    let mut next_seq: u16 = 0;
    let mut last_send: Option<Instant> = None;
    let mut remaining = hosts.len();
    let mut next_report = cfg.report_every.map(|every| start + every);

    for (i, h) in hosts.iter_mut().enumerate() {
        h.next_send = Some(start);
        h.cur_timeout = cfg.timeout;
        sends.push(Reverse((start, i)));
        by_addr.entry(h.addr).or_default().push(i);
    }

    while remaining > 0 {
        let report_due = match (next_report, cfg.report_every) {
            (Some(at), Some(every)) if Instant::now() >= at => {
                // Keep to the schedule, but after a long stall (a stopped
                // process, a suspended machine) start over instead of
                // making up for every missed report at once.
                let now = Instant::now();
                next_report = Some(if at + every > now {
                    at + every
                } else {
                    now + every
                });
                true
            }
            _ => false,
        };
        // Both, if a SIGQUIT comes along at the same time, make one report.
        let quit = signals.take_snapshot();
        if quit || report_due {
            on_snapshot(hosts, quit);
            for h in hosts.iter_mut() {
                h.split = Split::default();
            }
        }
        // Like fping, stopping early gives up on the hosts still being
        // retried, and in count mode leaves the pings in flight out of the
        // counts, as if they were never sent.
        if signals.stop_requested() {
            for h in hosts.iter_mut().filter(|h| !h.done) {
                h.done = true;
                h.next_send = None;
                if cfg.count.is_none() {
                    on_event(h, Event::Unreachable);
                    continue;
                }
                let mut in_flight: Vec<u32> = h
                    .pending
                    .iter()
                    .filter_map(|seq| probes.get(seq).map(|p| p.ping))
                    .collect();
                h.sent -= in_flight.len() as u32;
                // -C lists the pings in order: drop the ones at the end.
                in_flight.sort_unstable();
                while !h.rtts.is_empty() && in_flight.last() == Some(&(h.rtts.len() as u32 - 1)) {
                    h.rtts.pop();
                    in_flight.pop();
                }
            }
            break;
        }

        let now = Instant::now();

        // Expire probes that ran past their deadline.
        while let Some(&Reverse((deadline, seq))) = deadlines.peek() {
            if deadline > now {
                break;
            }
            deadlines.pop();
            let Some(p) = probes.get(&seq) else { continue };
            if p.deadline != deadline {
                continue;
            }
            let p = probes.remove(&seq).unwrap();
            finished.insert(
                seq,
                Finished {
                    host: p.host,
                    ping: p.ping,
                    sent: p.sent,
                    answered: false,
                },
            );
            let h = &mut hosts[p.host];
            h.pending.retain(|&s| s != seq);
            totals.timeouts += 1;
            h.split.sent += 1;
            match cfg.count {
                Some(count) => {
                    h.lost += 1;
                    on_event(h, Event::Timeout { ping: p.ping });
                    if h.next_ping >= count && h.pending.is_empty() {
                        h.done = true;
                        remaining -= 1;
                    }
                }
                None if h.attempt < cfg.retries => {
                    h.attempt += 1;
                    h.cur_timeout = h.cur_timeout.mul_f64(cfg.backoff);
                    h.next_send = Some(now);
                    sends.push(Reverse((now, p.host)));
                }
                None => {
                    h.done = true;
                    remaining -= 1;
                    on_event(h, Event::Unreachable);
                }
            }
        }

        // Send whatever is due, keeping at least `interval` between packets.
        // Stop after a burst so replies get read before the socket buffer fills,
        // or when every sequence number is in flight.
        let mut seqs_full = false;
        for _ in 0..BURST {
            while let Some(&Reverse((at, i))) = sends.peek() {
                if hosts[i].done || hosts[i].next_send != Some(at) {
                    sends.pop();
                } else {
                    break;
                }
            }
            let Some(&Reverse((at, i))) = sends.peek() else {
                break;
            };
            let now = Instant::now();
            if at > now || last_send.is_some_and(|l| now < l + cfg.interval) {
                break;
            }
            if probes.len() > u16::MAX as usize {
                seqs_full = true;
                break;
            }
            sends.pop();
            while probes.contains_key(&next_seq) {
                next_seq = next_seq.wrapping_add(1);
            }
            let seq = next_seq;
            next_seq = next_seq.wrapping_add(1);
            finished.remove(&seq);

            let h = &mut hosts[i];
            h.next_send = None;
            // A full send buffer is worth waiting out like a lost packet. Any
            // other send error means no reply can come, so like fping the
            // ping isn't waited for: the host is given up on, or in count
            // mode the ping counts as sent and lost but not as a timeout.
            let mut failed = false;
            if let Err(e) = transport.send(h.addr, h.scope, seq) {
                failed = !matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) && e.raw_os_error() != Some(libc::ENOBUFS);
                let error = e.to_string();
                if h.error.is_none() {
                    h.error = Some(error.clone());
                    on_event(h, Event::SendError { error });
                }
            }
            let sent = Instant::now();
            last_send = Some(sent);
            h.sent += 1;
            totals.sent += 1;
            let ping = h.next_ping;
            if cfg.record_pings {
                h.rtts.push(None);
            }
            let timeout = match cfg.count {
                Some(count) => {
                    h.next_ping += 1;
                    if h.next_ping < count {
                        let next = at + cfg.period;
                        h.next_send = Some(next);
                        sends.push(Reverse((next, i)));
                    }
                    cfg.timeout
                }
                None => h.cur_timeout,
            };
            if failed {
                h.split.sent += 1;
                let finished = match cfg.count {
                    Some(count) => h.next_ping >= count && h.pending.is_empty(),
                    None => true,
                };
                if finished {
                    h.next_send = None;
                    h.done = true;
                    remaining -= 1;
                    if cfg.count.is_none() {
                        on_event(h, Event::Unreachable);
                    }
                }
                continue;
            }
            let deadline = sent + timeout;
            h.pending.push(seq);
            probes.insert(
                seq,
                Probe {
                    host: i,
                    ping,
                    sent,
                    deadline,
                },
            );
            deadlines.push(Reverse((deadline, seq)));
        }

        if remaining == 0 {
            break;
        }

        // Sleep until the next send or deadline, unless replies arrive first.
        let now = Instant::now();
        let mut wake = deadlines.peek().map(|r| r.0.0);
        if let Some(at) = next_report {
            wake = Some(wake.map_or(at, |w| w.min(at)));
        }
        if let Some(&Reverse((at, _))) = sends.peek().filter(|_| !seqs_full) {
            let at = match last_send {
                Some(l) => at.max(l + cfg.interval),
                None => at,
            };
            wake = Some(wake.map_or(at, |w| w.min(at)));
        }
        let wait = wake.map_or(Duration::from_millis(10), |w| {
            w.saturating_duration_since(now)
        });

        for reply in transport.wait(wait)? {
            // Like fping, an ICMP error is reported and counted, and the
            // ping it is about still waits for its timeout.
            if let Some(error) = reply.icmp_error {
                let Some(p) = reply.seq.and_then(|seq| probes.get(&seq)) else {
                    continue;
                };
                let h = &hosts[p.host];
                if same_addr(h.addr, reply.from) {
                    totals.other_icmp += 1;
                    on_event(h, Event::IcmpError(error));
                }
                continue;
            }
            let seq = match reply.seq {
                Some(seq) => seq,
                None => {
                    // Match by address to the oldest outstanding probe.
                    let found = by_addr.get(&reply.from).and_then(|list| {
                        list.iter().find_map(|&i| hosts[i].pending.first().copied())
                    });
                    match found {
                        Some(seq) => seq,
                        None => continue,
                    }
                }
            };
            let Some(p) = probes.get(&seq) else {
                // Like fping, a duplicate reply is reported, and it and a
                // reply that came too late are counted apart from the
                // replies.
                let Some(f) = finished.get(&seq) else {
                    continue;
                };
                let rtt = reply.at.saturating_duration_since(f.sent);
                let h = &hosts[f.host];
                if !same_addr(h.addr, reply.from) || rtt >= MATCH_WINDOW {
                    continue;
                }
                if !f.answered {
                    totals.late += 1;
                } else {
                    totals.duplicates += 1;
                    on_event(
                        h,
                        Event::Duplicate {
                            ping: f.ping,
                            bytes: reply.bytes,
                            rtt,
                        },
                    );
                }
                continue;
            };
            if !same_addr(hosts[p.host].addr, reply.from) {
                continue;
            }
            let p = probes.remove(&seq).unwrap();
            finished.insert(
                seq,
                Finished {
                    host: p.host,
                    ping: p.ping,
                    sent: p.sent,
                    answered: true,
                },
            );
            let rtt = reply.at.saturating_duration_since(p.sent);
            let h = &mut hosts[p.host];
            h.pending.retain(|&s| s != seq);
            h.record(rtt);
            if let Some(slot) = h.rtts.get_mut(p.ping as usize) {
                *slot = Some(rtt);
            }
            if reply.mac.is_some() {
                h.mac = reply.mac;
            }
            totals.record(rtt);
            match cfg.count {
                Some(count) => {
                    on_event(
                        h,
                        Event::Reply {
                            ping: p.ping,
                            bytes: reply.bytes,
                            rtt,
                        },
                    );
                    if h.next_ping >= count && h.pending.is_empty() {
                        h.done = true;
                        remaining -= 1;
                    }
                }
                None => {
                    for s in h.pending.drain(..) {
                        if let Some(p) = probes.remove(&s) {
                            finished.insert(
                                s,
                                Finished {
                                    host: p.host,
                                    ping: p.ping,
                                    sent: p.sent,
                                    answered: false,
                                },
                            );
                        }
                    }
                    h.next_send = None;
                    h.done = true;
                    remaining -= 1;
                    on_event(h, Event::Alive { rtt });
                }
            }
        }
    }

    totals.elapsed = start.elapsed();
    Ok(totals)
}

// A reply to an IPv4 target can come back from the same address only, but
// replies to ::ffff:a.b.c.d style targets show up as plain IPv4.
fn same_addr(a: IpAddr, b: IpAddr) -> bool {
    a == b || a.to_canonical() == b.to_canonical()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashSet, VecDeque};

    /// Answers instantly for addresses in `alive`, after `drop_first` sends are lost.
    struct Fake {
        alive: HashSet<IpAddr>,
        drop_first: u32,
        use_seq: bool,
        queue: VecDeque<Reply>,
        sends: Vec<(IpAddr, u16, Instant)>,
        fail: HashSet<IpAddr>,
        /// Answer these with an ICMP error from 10.0.0.254 instead.
        icmp_errors: HashSet<IpAddr>,
        /// Extra copies of each reply.
        duplicates: usize,
        /// How long each reply takes to come back.
        delay: Duration,
    }

    impl Fake {
        fn new(alive: &[&str]) -> Self {
            Fake {
                alive: alive.iter().map(|s| s.parse().unwrap()).collect(),
                drop_first: 0,
                use_seq: true,
                queue: VecDeque::new(),
                sends: Vec::new(),
                fail: HashSet::new(),
                icmp_errors: HashSet::new(),
                duplicates: 0,
                delay: Duration::ZERO,
            }
        }
    }

    impl Transport for Fake {
        fn send(&mut self, addr: IpAddr, _scope: u32, seq: u16) -> io::Result<()> {
            self.sends.push((addr, seq, Instant::now()));
            if self.fail.contains(&addr) {
                return Err(io::Error::other("network is unreachable"));
            }
            if self.drop_first > 0 {
                self.drop_first -= 1;
                return Ok(());
            }
            if self.icmp_errors.contains(&addr) {
                let error = |from: IpAddr, seq: u16| Reply {
                    from,
                    seq: Some(seq),
                    bytes: 0,
                    mac: None,
                    at: Instant::now(),
                    icmp_error: Some(IcmpError {
                        from: "10.0.0.254".parse().unwrap(),
                        message: "ICMP Host Unreachable".into(),
                        v6: false,
                    }),
                };
                self.queue.push_back(error(addr, seq));
                // Errors about pings we never sent, or sent elsewhere, don't count.
                self.queue.push_back(error(addr, seq.wrapping_add(1000)));
                self.queue
                    .push_back(error("10.9.9.9".parse().unwrap(), seq));
            }
            if self.alive.contains(&addr) {
                let reply = Reply {
                    from: addr,
                    seq: self.use_seq.then_some(seq),
                    bytes: 64,
                    mac: (!self.use_seq).then_some([2, 0, 0, 0, 0, 1]),
                    at: Instant::now() + self.delay,
                    icmp_error: None,
                };
                self.queue.push_back(reply.clone());
                for _ in 0..self.duplicates {
                    self.queue.push_back(reply.clone());
                }
                // A copy from elsewhere is no duplicate.
                if self.duplicates > 0 {
                    self.queue.push_back(Reply {
                        from: "10.9.9.9".parse().unwrap(),
                        ..reply
                    });
                }
            }
            Ok(())
        }

        fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
            let now = Instant::now();
            let (ready, later): (VecDeque<Reply>, VecDeque<Reply>) =
                self.queue.drain(..).partition(|r| r.at <= now);
            self.queue = later;
            if ready.is_empty() {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
            }
            Ok(ready.into())
        }
    }

    fn hosts(addrs: &[&str]) -> Vec<Host> {
        addrs
            .iter()
            .map(|a| Host::new(a.to_string(), a.parse().unwrap(), 0))
            .collect()
    }

    fn cfg(count: Option<u32>) -> Config {
        Config {
            count,
            period: Duration::from_millis(20),
            timeout: Duration::from_millis(30),
            retries: 2,
            backoff: 1.5,
            interval: Duration::from_millis(1),
            record_pings: false,
            report_every: None,
        }
    }

    fn names(events: &[(String, String)], kind: &str) -> Vec<String> {
        events
            .iter()
            .filter(|(_, k)| k == kind)
            .map(|(n, _)| n.clone())
            .collect()
    }

    fn collect(fake: &mut Fake, hs: &mut [Host], c: &Config) -> (Totals, Vec<(String, String)>) {
        let mut events = Vec::new();
        let totals = run(
            fake,
            hs,
            c,
            &Signals::new(),
            |h, e| {
                let kind = match e {
                    Event::Alive { .. } => "alive",
                    Event::Unreachable => "unreachable",
                    Event::Reply { .. } => "reply",
                    Event::Timeout { .. } => "timeout",
                    Event::SendError { .. } => "senderror",
                    Event::IcmpError(_) => "icmperror",
                    Event::Duplicate { .. } => "duplicate",
                };
                events.push((h.name.clone(), kind.to_string()));
            },
            |_, _| {},
        )
        .unwrap();
        (totals, events)
    }

    /// An ICMP error is reported for each ping it is about, and the ping
    /// still times out, like fping.
    #[test]
    fn icmp_errors_reported_and_waited_out() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        fake.icmp_errors.insert("10.0.0.2".parse().unwrap());
        let mut hs = hosts(&["10.0.0.1", "10.0.0.2"]);
        let (totals, events) = collect(&mut fake, &mut hs, &cfg(None));
        assert_eq!(names(&events, "icmperror"), vec!["10.0.0.2"; 3]);
        assert_eq!(names(&events, "unreachable"), vec!["10.0.0.2"]);
        assert_eq!(totals.other_icmp, 3);
        assert_eq!(totals.timeouts, 3);

        let mut fake = Fake::new(&[]);
        fake.icmp_errors.insert("10.0.0.2".parse().unwrap());
        let mut hs = hosts(&["10.0.0.2"]);
        let (totals, events) = collect(&mut fake, &mut hs, &cfg(Some(2)));
        assert_eq!(names(&events, "icmperror").len(), 2);
        assert_eq!(names(&events, "timeout").len(), 2);
        assert_eq!((totals.other_icmp, hs[0].lost), (2, 2));
    }

    /// Like fping, extra replies to a ping are reported as duplicates and
    /// counted apart from the replies.
    #[test]
    fn duplicates_reported_and_counted_apart() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        fake.duplicates = 2;
        let mut hs = hosts(&["10.0.0.1"]);
        let (totals, events) = collect(&mut fake, &mut hs, &cfg(None));
        assert_eq!(names(&events, "alive"), vec!["10.0.0.1"]);
        assert_eq!(names(&events, "duplicate"), vec!["10.0.0.1"; 2]);
        assert_eq!((totals.received, totals.duplicates), (1, 2));
        assert_eq!(hs[0].received, 1);

        let mut fake = Fake::new(&["10.0.0.1"]);
        fake.duplicates = 1;
        let mut hs = hosts(&["10.0.0.1"]);
        let mut seen = Vec::new();
        let totals = run(
            &mut fake,
            &mut hs,
            &cfg(Some(3)),
            &Signals::new(),
            |_, e| {
                if let Event::Duplicate { ping, bytes, .. } = e {
                    seen.push((ping, bytes));
                }
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(seen, vec![(0, 64), (1, 64), (2, 64)]);
        assert_eq!((totals.received, totals.duplicates), (3, 3));
        assert_eq!((hs[0].sent, hs[0].received, hs[0].loss_pct()), (3, 3, 0));
    }

    /// Like fping, a reply that comes after its ping timed out is counted
    /// apart from the replies, for -s.
    #[test]
    fn late_replies_counted_apart() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        fake.delay = Duration::from_millis(40);
        let mut hs = hosts(&["10.0.0.1"]);
        let mut c = cfg(Some(2));
        c.period = Duration::from_millis(60);
        c.timeout = Duration::from_millis(20);
        // The first reply comes 20 ms late, the second after the run.
        let (totals, events) = collect(&mut fake, &mut hs, &c);
        assert_eq!(names(&events, "timeout").len(), 2);
        assert!(names(&events, "duplicate").is_empty());
        assert_eq!((totals.received, totals.late, totals.duplicates), (0, 1, 0));
        assert_eq!((hs[0].received, hs[0].lost), (0, 2));

        // In the default mode too, also for a retry the host was answered
        // before.
        let mut fake = Fake::new(&["10.0.0.1"]);
        fake.delay = Duration::from_millis(40);
        let mut hs = hosts(&["10.0.0.1"]);
        let mut c = cfg(None);
        c.timeout = Duration::from_millis(30);
        c.backoff = 2.0;
        let (totals, events) = collect(&mut fake, &mut hs, &c);
        assert_eq!(names(&events, "alive"), vec!["10.0.0.1"]);
        assert_eq!((totals.received, totals.late), (1, 1));
    }

    #[test]
    fn alive_and_unreachable() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        let mut hs = hosts(&["10.0.0.1", "10.0.0.2"]);
        let (totals, events) = collect(&mut fake, &mut hs, &cfg(None));
        assert_eq!(names(&events, "alive"), vec!["10.0.0.1"]);
        assert_eq!(names(&events, "unreachable"), vec!["10.0.0.2"]);
        // One send for the live host, 1 + 2 retries for the dead one.
        assert_eq!(hs[0].sent, 1);
        assert_eq!(hs[1].sent, 3);
        assert_eq!(totals.sent, 4);
        assert_eq!(totals.received, 1);
        assert_eq!(totals.timeouts, 3);
    }

    #[test]
    fn retries_back_off() {
        let mut fake = Fake::new(&[]);
        let mut hs = hosts(&["10.0.0.9"]);
        collect(&mut fake, &mut hs, &cfg(None));
        let t: Vec<Instant> = fake.sends.iter().map(|s| s.2).collect();
        assert_eq!(t.len(), 3);
        let gap1 = t[1] - t[0];
        let gap2 = t[2] - t[1];
        assert!(gap1 >= Duration::from_millis(30), "{gap1:?}");
        assert!(gap2 >= Duration::from_millis(45), "{gap2:?}");
    }

    #[test]
    fn retry_succeeds() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        fake.drop_first = 1;
        let mut hs = hosts(&["10.0.0.1"]);
        let (_, events) = collect(&mut fake, &mut hs, &cfg(None));
        assert_eq!(names(&events, "alive"), vec!["10.0.0.1"]);
        assert_eq!(hs[0].sent, 2);
        assert_eq!(hs[0].received, 1);
    }

    #[test]
    fn count_mode() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        let mut hs = hosts(&["10.0.0.1", "10.0.0.2"]);
        let (totals, events) = collect(&mut fake, &mut hs, &cfg(Some(3)));
        assert_eq!(names(&events, "reply").len(), 3);
        assert_eq!(names(&events, "timeout").len(), 3);
        assert_eq!((hs[0].sent, hs[0].received, hs[0].loss_pct()), (3, 3, 0));
        assert_eq!((hs[1].sent, hs[1].received, hs[1].loss_pct()), (3, 0, 100));
        assert!(hs[0].min.unwrap() <= hs[0].avg().unwrap());
        assert!(hs[0].avg().unwrap() <= hs[0].max.unwrap());
        assert_eq!(totals.sent, 6);
    }

    #[test]
    fn count_mode_records_each_ping() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        fake.drop_first = 1;
        let mut hs = hosts(&["10.0.0.1"]);
        let mut c = cfg(Some(3));
        c.record_pings = true;
        collect(&mut fake, &mut hs, &c);
        assert_eq!(hs[0].rtts.len(), 3);
        assert!(hs[0].rtts[0].is_none());
        assert!(hs[0].rtts[1].is_some() && hs[0].rtts[2].is_some());

        // Not kept unless asked for.
        let mut hs = hosts(&["10.0.0.1"]);
        collect(&mut Fake::new(&["10.0.0.1"]), &mut hs, &cfg(Some(3)));
        assert!(hs[0].rtts.is_empty());
    }

    #[test]
    fn count_mode_respects_period() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        let mut hs = hosts(&["10.0.0.1"]);
        collect(&mut fake, &mut hs, &cfg(Some(3)));
        let t: Vec<Instant> = fake.sends.iter().map(|s| s.2).collect();
        // Sends are scheduled from the start time, so allow for a late first send.
        assert!(t[1] - t[0] >= Duration::from_millis(15));
        assert!(t[2] - t[0] >= Duration::from_millis(39));
    }

    #[test]
    fn interval_between_sends() {
        let mut fake = Fake::new(&["10.0.0.1", "10.0.0.2", "10.0.0.3"]);
        let mut hs = hosts(&["10.0.0.1", "10.0.0.2", "10.0.0.3"]);
        let mut c = cfg(None);
        c.interval = Duration::from_millis(15);
        collect(&mut fake, &mut hs, &c);
        let t: Vec<Instant> = fake.sends.iter().map(|s| s.2).collect();
        assert!(t[1] - t[0] >= Duration::from_millis(14));
        assert!(t[2] - t[1] >= Duration::from_millis(14));
    }

    #[test]
    fn replies_without_seq_match_by_address() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        fake.use_seq = false;
        let mut hs = hosts(&["10.0.0.1", "10.0.0.2"]);
        let (_, events) = collect(&mut fake, &mut hs, &cfg(Some(2)));
        assert_eq!(names(&events, "reply").len(), 2);
        assert_eq!(hs[0].mac, Some([2, 0, 0, 0, 0, 1]));
        assert_eq!(hs[1].received, 0);
    }

    /// An ARP reply nobody asked for (no probe pending for that address)
    /// must not mark anything alive.
    #[test]
    fn unsolicited_reply_without_seq_is_ignored() {
        struct Chatty(Vec<Reply>);
        impl Transport for Chatty {
            fn send(&mut self, _addr: IpAddr, _scope: u32, _seq: u16) -> io::Result<()> {
                self.0.push(Reply {
                    from: "10.0.0.99".parse().unwrap(),
                    seq: None,
                    bytes: 28,
                    mac: Some([2, 0, 0, 0, 0, 9]),
                    at: Instant::now(),
                    icmp_error: None,
                });
                Ok(())
            }
            fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                Ok(std::mem::take(&mut self.0))
            }
        }
        let mut hs = hosts(&["10.0.0.1"]);
        let mut c = cfg(Some(2));
        c.timeout = Duration::from_millis(10);
        let mut replies = 0;
        let totals = run(
            &mut Chatty(Vec::new()),
            &mut hs,
            &c,
            &Signals::new(),
            |_, e| replies += matches!(e, Event::Reply { .. }) as u32,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(replies, 0);
        assert_eq!((hs[0].received, hs[0].mac), (0, None));
        assert_eq!(totals.timeouts, 2);
    }

    #[test]
    fn reply_from_wrong_address_is_ignored() {
        struct Liar(Vec<Reply>);
        impl Transport for Liar {
            fn send(&mut self, _addr: IpAddr, _scope: u32, seq: u16) -> io::Result<()> {
                self.0.push(Reply {
                    from: "10.9.9.9".parse().unwrap(),
                    seq: Some(seq),
                    bytes: 64,
                    mac: None,
                    at: Instant::now(),
                    icmp_error: None,
                });
                Ok(())
            }
            fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                Ok(std::mem::take(&mut self.0))
            }
        }
        let mut hs = hosts(&["10.0.0.1"]);
        let mut c = cfg(None);
        c.retries = 0;
        let mut alive = false;
        run(
            &mut Liar(Vec::new()),
            &mut hs,
            &c,
            &Signals::new(),
            |_, e| alive |= matches!(e, Event::Alive { .. }),
            |_, _| {},
        )
        .unwrap();
        assert!(!alive);
        assert_eq!(hs[0].received, 0);
    }

    #[test]
    fn send_error_is_reported_once() {
        let mut fake = Fake::new(&[]);
        fake.fail.insert("10.0.0.3".parse().unwrap());
        let mut hs = hosts(&["10.0.0.3"]);
        let (_, events) = collect(&mut fake, &mut hs, &cfg(None));
        assert_eq!(names(&events, "senderror").len(), 1);
        assert_eq!(names(&events, "unreachable").len(), 1);
        assert!(hs[0].error.as_deref().unwrap().contains("unreachable"));
    }

    /// A full send buffer is waited out like a lost packet: the error is
    /// shown once, and the host is retried instead of given up on.
    #[test]
    fn full_send_buffer_is_retried() {
        struct Full(u32, Vec<Reply>);
        impl Transport for Full {
            fn send(&mut self, addr: IpAddr, _scope: u32, seq: u16) -> io::Result<()> {
                self.0 += 1;
                match self.0 {
                    1 => Err(io::Error::from(io::ErrorKind::WouldBlock)),
                    2 => Err(io::Error::from_raw_os_error(libc::ENOBUFS)),
                    _ => {
                        self.1.push(Reply {
                            from: addr,
                            seq: Some(seq),
                            bytes: 64,
                            mac: None,
                            at: Instant::now(),
                            icmp_error: None,
                        });
                        Ok(())
                    }
                }
            }
            fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                Ok(std::mem::take(&mut self.1))
            }
        }
        let mut hs = hosts(&["10.0.0.1"]);
        let mut errors = Vec::new();
        let mut alive = 0;
        let totals = run(
            &mut Full(0, Vec::new()),
            &mut hs,
            &cfg(None),
            &Signals::new(),
            |_, e| match e {
                Event::SendError { error } => errors.push(error),
                Event::Alive { .. } => alive += 1,
                _ => {}
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(alive, 1);
        assert_eq!((hs[0].sent, hs[0].received), (3, 1));
        assert_eq!((totals.sent, totals.timeouts), (3, 2));
    }

    /// In count mode a failed last send doesn't end the host while earlier
    /// pings are still waiting for replies.
    #[test]
    fn count_mode_send_error_between_replies() {
        struct Flaky(u32, Vec<Reply>);
        impl Transport for Flaky {
            fn send(&mut self, addr: IpAddr, _scope: u32, seq: u16) -> io::Result<()> {
                self.0 += 1;
                if self.0 == 3 {
                    return Err(io::Error::from_raw_os_error(libc::ENETUNREACH));
                }
                self.1.push(Reply {
                    from: addr,
                    seq: Some(seq),
                    bytes: 64,
                    mac: None,
                    // Late enough that the next ping is sent first.
                    at: Instant::now() + Duration::from_millis(60),
                    icmp_error: None,
                });
                Ok(())
            }
            fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                let now = Instant::now();
                let (due, later) = std::mem::take(&mut self.1)
                    .into_iter()
                    .partition(|r| r.at <= now);
                self.1 = later;
                Ok(due)
            }
        }
        let mut hs = hosts(&["10.0.0.1"]);
        let mut c = cfg(Some(3));
        c.period = Duration::from_millis(10);
        c.timeout = Duration::from_millis(200);
        let mut pings = Vec::new();
        let totals = run(
            &mut Flaky(0, Vec::new()),
            &mut hs,
            &c,
            &Signals::new(),
            |_, e| match e {
                Event::Reply { ping, .. } => pings.push(ping),
                Event::SendError { .. } => pings.push(99),
                _ => {}
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(pings, vec![99, 0, 1]);
        assert_eq!((hs[0].sent, hs[0].received, hs[0].lost), (3, 2, 0));
        assert_eq!(hs[0].loss_pct(), 33);
        assert_eq!((totals.sent, totals.received, totals.timeouts), (3, 2, 0));
    }

    /// Asks for a stop or a snapshot once `after` pings have been sent.
    struct Signaller<'a> {
        fake: Fake,
        signals: &'a Signals,
        after: usize,
        stop: bool,
    }

    impl Transport for Signaller<'_> {
        fn send(&mut self, addr: IpAddr, scope: u32, seq: u16) -> io::Result<()> {
            let r = self.fake.send(addr, scope, seq);
            if self.fake.sends.len() == self.after {
                if self.stop {
                    self.signals.request_stop();
                } else {
                    self.signals.request_snapshot();
                }
            }
            r
        }
        fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
            self.fake.wait(timeout)
        }
    }

    /// Like fping on SIGINT: hosts still being retried are given up on at
    /// once and reported unreachable.
    #[test]
    fn stop_gives_up_on_hosts_being_retried() {
        let signals = Signals::new();
        let mut t = Signaller {
            fake: Fake::new(&["10.0.0.1"]),
            signals: &signals,
            after: 2,
            stop: true,
        };
        let mut hs = hosts(&["10.0.0.1", "10.0.0.2", "10.0.0.3"]);
        let mut c = cfg(None);
        c.timeout = Duration::from_secs(5);
        let start = Instant::now();
        let mut events = Vec::new();
        let totals = run(
            &mut t,
            &mut hs,
            &c,
            &signals,
            |h, e| events.push(format!("{} {e:?}", h.name)),
            |_, _| {},
        )
        .unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(events[0].starts_with("10.0.0.1 Alive"), "{events:?}");
        assert_eq!(
            events[1..],
            ["10.0.0.2 Unreachable", "10.0.0.3 Unreachable"],
            "{events:?}"
        );
        assert_eq!((totals.sent, totals.received, totals.timeouts), (2, 1, 0));
        assert_eq!(hs[2].sent, 0);
    }

    /// In count mode a stop prints no timeout for the pings still in flight.
    #[test]
    fn stop_in_count_mode_leaves_pings_in_flight() {
        let signals = Signals::new();
        let mut t = Signaller {
            fake: Fake::new(&["10.0.0.1"]),
            signals: &signals,
            after: 4,
            stop: true,
        };
        let mut hs = hosts(&["10.0.0.1", "10.0.0.2"]);
        let mut c = cfg(Some(1000));
        c.timeout = Duration::from_secs(5);
        c.record_pings = true;
        let mut timeouts = 0;
        let totals = run(
            &mut t,
            &mut hs,
            &c,
            &signals,
            |_, e| timeouts += matches!(e, Event::Timeout { .. }) as u32,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(timeouts, 0);
        // Like fping, the pings still in flight aren't counted.
        assert_eq!((hs[1].sent, hs[1].received, hs[1].lost), (0, 0, 0));
        assert_eq!(hs[1].loss_pct(), 0);
        assert!(hs[1].rtts.is_empty(), "{:?}", hs[1].rtts);
        assert_eq!((hs[0].sent, hs[0].received), (2, 2));
        assert_eq!(hs[0].rtts.len(), 2);
        // The -s totals still count every echo request sent.
        assert_eq!(totals.sent, 4);
        assert!(totals.elapsed < Duration::from_secs(1));
    }

    /// A snapshot shows the counts since the last one, which then start over.
    /// Like fping, pings still waiting for a reply are left out.
    /// A transport whose first wait stalls far past several report times.
    struct Stall {
        inner: Fake,
        stalled: bool,
    }

    impl Transport for Stall {
        fn send(&mut self, addr: IpAddr, scope: u32, seq: u16) -> io::Result<()> {
            self.inner.send(addr, scope, seq)
        }
        fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
            if !self.stalled {
                self.stalled = true;
                std::thread::sleep(Duration::from_millis(100));
            }
            self.inner.wait(timeout)
        }
    }

    #[test]
    fn missed_reports_are_not_made_up() {
        let mut t = Stall {
            inner: Fake::new(&["10.0.0.1"]),
            stalled: false,
        };
        let mut hs = hosts(&["10.0.0.1"]);
        let mut c = cfg(Some(3));
        c.period = Duration::from_millis(80);
        c.report_every = Some(Duration::from_millis(10));
        let mut reports = Vec::new();
        let start = Instant::now();
        run(
            &mut t,
            &mut hs,
            &c,
            &Signals::new(),
            |_, _| {},
            |_, _| reports.push(start.elapsed()),
        )
        .unwrap();
        // The 100 ms stall missed about ten reports; only one is made for
        // them, and the next comes a full interval later.
        assert!(reports.len() >= 2, "{reports:?}");
        assert!(
            reports[1] - reports[0] >= Duration::from_millis(9),
            "{reports:?}"
        );
    }

    #[test]
    fn periodic_reports() {
        let mut fake = Fake::new(&["10.0.0.1"]);
        let mut hs = hosts(&["10.0.0.1"]);
        let mut c = cfg(Some(6));
        c.period = Duration::from_millis(30);
        c.report_every = Some(Duration::from_millis(50));
        let mut reports = Vec::new();
        let start = Instant::now();
        run(
            &mut fake,
            &mut hs,
            &c,
            &Signals::new(),
            |_, _| {},
            |hs, quit| reports.push((start.elapsed(), hs[0].split.sent, quit)),
        )
        .unwrap();
        // -Q reports, not SIGQUIT ones.
        assert!(reports.iter().all(|r| !r.2), "{reports:?}");
        // About 150 ms of pinging: reports near 50 and 100 ms, maybe 150.
        assert!((2..=3).contains(&reports.len()), "{reports:?}");
        assert!(reports[0].0 >= Duration::from_millis(50), "{reports:?}");
        assert!(reports[1].0 >= Duration::from_millis(100), "{reports:?}");
        // Each report counts only the pings since the one before.
        let total: u32 = reports.iter().map(|r| r.1).sum();
        assert!(
            total <= 6 && reports.iter().all(|r| r.1 <= 3),
            "{reports:?}"
        );
    }

    #[test]
    fn snapshot_shows_counts_since_the_last_one() {
        let signals = Signals::new();
        let mut t = Signaller {
            fake: Fake::new(&["10.0.0.1"]),
            signals: &signals,
            after: 4,
            stop: false,
        };
        let mut hs = hosts(&["10.0.0.1", "10.0.0.2"]);
        let mut c = cfg(Some(4));
        c.timeout = Duration::from_millis(500);
        let mut seen = Vec::new();
        run(
            &mut t,
            &mut hs,
            &c,
            &signals,
            |_, _| {},
            |hosts, quit| {
                assert!(quit);
                seen.push(
                    hosts
                        .iter()
                        .map(|h| (h.split.sent, h.split.received, h.split.min.is_some()))
                        .collect::<Vec<_>>(),
                )
            },
        )
        .unwrap();
        assert_eq!(seen, vec![vec![(2, 2, true), (0, 0, false)]]);
        let after: Vec<_> = hs
            .iter()
            .map(|h| (h.split.sent, h.split.received))
            .collect();
        assert_eq!(after, vec![(2, 2), (4, 0)]);
        assert_eq!((hs[0].sent, hs[0].received), (4, 4));
    }

    /// More probes in flight than there are sequence numbers must not hang.
    #[test]
    fn more_probes_than_sequence_numbers() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut fake = Fake::new(&[]);
            let mut hs: Vec<Host> = (0..70_000u32)
                .map(|i| {
                    let a = IpAddr::from(std::net::Ipv4Addr::from(0x0a00_0000 + i));
                    Host::new(a.to_string(), a, 0)
                })
                .collect();
            let mut c = cfg(None);
            c.retries = 0;
            c.interval = Duration::ZERO;
            c.timeout = Duration::from_secs(3);
            let (totals, events) = collect(&mut fake, &mut hs, &c);
            let mut live: HashMap<u16, Instant> = HashMap::new();
            let mut reused_early = 0;
            for &(_, seq, at) in &fake.sends {
                if live.get(&seq).is_some_and(|&t| at < t + c.timeout) {
                    reused_early += 1;
                }
                live.insert(seq, at);
            }
            tx.send((
                totals.sent,
                names(&events, "unreachable").len(),
                reused_early,
            ))
            .unwrap();
        });
        let (sent, unreachable, reused_early) = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("engine hung with all sequence numbers in use");
        assert_eq!(sent, 70_000);
        assert_eq!(unreachable, 70_000);
        assert_eq!(reused_early, 0);
    }

    /// Running loss counts answered and timed out pings only, like fping, so a
    /// ping still in flight is not reported as lost.
    #[test]
    fn running_loss_ignores_pings_in_flight() {
        let mut h = Host::new("a".into(), "10.0.0.1".parse().unwrap(), 0);
        h.sent = 1;
        assert_eq!(h.running_loss_pct(), 0);
        h.sent = 2;
        h.received = 1;
        assert_eq!(h.running_loss_pct(), 0);
        h.lost = 1;
        assert_eq!(h.running_loss_pct(), 50);
        h.sent = 3;
        h.lost = 2;
        assert_eq!(h.running_loss_pct(), 66);
    }

    /// Long count mode runs send more pings than fit in a u32 times 100.
    #[test]
    fn loss_does_not_overflow_on_long_runs() {
        let mut h = Host::new("a".into(), "10.0.0.1".parse().unwrap(), 0);
        h.sent = 50_000_000;
        h.received = 10_000_000;
        h.lost = 40_000_000;
        assert_eq!(h.loss_pct(), 80);
        assert_eq!(h.running_loss_pct(), 80);
        h.sent = u32::MAX;
        h.received = 0;
        h.lost = u32::MAX;
        assert_eq!(h.loss_pct(), 100);
        assert_eq!(h.running_loss_pct(), 100);
    }

    #[test]
    fn count_mode_timeouts_carry_ping_number() {
        let mut fake = Fake::new(&[]);
        let mut hs = hosts(&["10.0.0.2"]);
        let mut pings = Vec::new();
        run(
            &mut fake,
            &mut hs,
            &cfg(Some(3)),
            &Signals::new(),
            |h, e| {
                if let Event::Timeout { ping } = e {
                    pings.push((ping, h.lost, h.running_loss_pct()));
                }
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(pings, vec![(0, 1, 100), (1, 2, 100), (2, 3, 100)]);
    }

    /// Like fping, a host whose send fails is given up on at once instead of
    /// waiting for every retry to time out.
    #[test]
    fn send_error_gives_up_without_waiting() {
        let mut fake = Fake::new(&[]);
        fake.fail.insert("10.0.0.3".parse().unwrap());
        let mut hs = hosts(&["10.0.0.3"]);
        let mut c = cfg(None);
        c.timeout = Duration::from_secs(5);
        let start = Instant::now();
        let (totals, events) = collect(&mut fake, &mut hs, &c);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(names(&events, "unreachable").len(), 1);
        assert_eq!((hs[0].sent, totals.sent, totals.timeouts), (1, 1, 0));
    }

    #[test]
    fn send_error_in_count_mode_is_not_a_timeout() {
        let mut fake = Fake::new(&[]);
        fake.fail.insert("10.0.0.3".parse().unwrap());
        let mut hs = hosts(&["10.0.0.3"]);
        let mut c = cfg(Some(3));
        c.timeout = Duration::from_secs(5);
        let start = Instant::now();
        let (totals, events) = collect(&mut fake, &mut hs, &c);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(names(&events, "senderror").len(), 1);
        assert_eq!(names(&events, "timeout").len(), 0);
        assert_eq!((hs[0].sent, hs[0].received, hs[0].loss_pct()), (3, 0, 100));
        assert_eq!(totals.timeouts, 0);
    }

    #[test]
    fn mapped_ipv4_replies_match() {
        assert!(same_addr(
            "::ffff:127.0.0.1".parse().unwrap(),
            "127.0.0.1".parse().unwrap()
        ));
        assert!(!same_addr(
            "127.0.0.1".parse().unwrap(),
            "127.0.0.2".parse().unwrap()
        ));
    }

    #[test]
    fn empty_host_list() {
        let mut fake = Fake::new(&[]);
        let (totals, events) = collect(&mut fake, &mut [], &cfg(None));
        assert!(events.is_empty());
        assert_eq!(totals.sent, 0);
    }

    mod props {
        use super::*;
        use proptest::prelude::*;

        fn quick(count: Option<u32>, retries: u32) -> Config {
            Config {
                count,
                period: Duration::from_millis(2),
                timeout: Duration::from_millis(3),
                retries,
                backoff: 1.0,
                interval: Duration::ZERO,
                record_pings: false,
                report_every: None,
            }
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(24))]

            /// Every host ends up alive or unreachable exactly once; live ones
            /// are pinged once and dead ones once per try.
            #[test]
            fn alive_mode_counts(alive in prop::collection::vec(any::<bool>(), 1..6), retries in 0u32..3) {
                let addrs: Vec<String> = (0..alive.len()).map(|i| format!("10.0.0.{}", i + 1)).collect();
                let live: Vec<&str> = addrs.iter().zip(&alive).filter(|(_, a)| **a).map(|(s, _)| s.as_str()).collect();
                let mut fake = Fake::new(&live);
                let mut hs = hosts(&addrs.iter().map(String::as_str).collect::<Vec<_>>());
                let (totals, events) = collect(&mut fake, &mut hs, &quick(None, retries));
                let n_alive = alive.iter().filter(|a| **a).count();
                prop_assert_eq!(names(&events, "alive").len(), n_alive);
                prop_assert_eq!(names(&events, "unreachable").len(), alive.len() - n_alive);
                for (h, a) in hs.iter().zip(&alive) {
                    prop_assert_eq!(h.alive(), *a);
                    prop_assert_eq!(h.sent, if *a { 1 } else { retries + 1 });
                }
                prop_assert_eq!(totals.sent, hs.iter().map(|h| h.sent as u64).sum::<u64>());
                prop_assert_eq!(totals.received, n_alive as u64);
                prop_assert_eq!(totals.timeouts, totals.sent - totals.received);
            }

            /// Each ping gets one reply line or one timeout line, and the
            /// numbers add up per host and in the totals.
            #[test]
            fn count_mode_counts(alive in prop::collection::vec(any::<bool>(), 1..5), count in 1u32..4) {
                let addrs: Vec<String> = (0..alive.len()).map(|i| format!("10.0.1.{}", i + 1)).collect();
                let live: Vec<&str> = addrs.iter().zip(&alive).filter(|(_, a)| **a).map(|(s, _)| s.as_str()).collect();
                let mut fake = Fake::new(&live);
                let mut hs = hosts(&addrs.iter().map(String::as_str).collect::<Vec<_>>());
                let (totals, events) = collect(&mut fake, &mut hs, &quick(Some(count), 0));
                let n_alive = alive.iter().filter(|a| **a).count() as u32;
                prop_assert_eq!(names(&events, "reply").len() as u32, n_alive * count);
                prop_assert_eq!(names(&events, "timeout").len() as u32, (alive.len() as u32 - n_alive) * count);
                for (h, a) in hs.iter().zip(&alive) {
                    prop_assert_eq!(h.sent, count);
                    prop_assert_eq!(h.received + h.lost, count);
                    prop_assert_eq!(h.loss_pct(), if *a { 0 } else { 100 });
                }
                prop_assert_eq!(totals.sent, (alive.len() as u32 * count) as u64);
                prop_assert_eq!(totals.received + totals.timeouts, totals.sent);
            }

            /// Huge -t, -p, -i and -B values don't overflow the deadline and
            /// wake-up math: a host that answers at once still finishes.
            #[test]
            fn huge_timing_values(
                timeout in 1u64..=u64::MAX,
                period in 1u64..=u64::MAX,
                interval in 0u64..=u64::MAX,
                backoff in 1.0f64..=5.0,
                retries in any::<u32>(),
                count in prop::option::of(Just(1u32)),
            ) {
                let mut fake = Fake::new(&["10.0.2.1"]);
                let mut hs = hosts(&["10.0.2.1"]);
                let c = Config {
                    count,
                    period: Duration::from_millis(period),
                    timeout: Duration::from_millis(timeout),
                    retries,
                    backoff,
                    interval: Duration::from_millis(interval),
                    record_pings: false,
                    report_every: None,
                };
                let (totals, _) = collect(&mut fake, &mut hs, &c);
                prop_assert_eq!((totals.sent, totals.received), (1, 1));
            }

            #[test]
            fn poll_timeout_rounds_up_and_caps(us in any::<u64>(), nanos in 0u32..1000) {
                let d = Duration::from_micros(us) + Duration::from_nanos(nanos as u64);
                let ms = poll_ms(d);
                prop_assert!(ms >= 0);
                let exact = d.as_micros().div_ceil(1000);
                if exact <= i32::MAX as u128 {
                    prop_assert_eq!(ms as u128, exact);
                } else {
                    prop_assert_eq!(ms, i32::MAX);
                }
            }
        }

        #[test]
        fn poll_timeout_edges() {
            assert_eq!(poll_ms(Duration::ZERO), 0);
            assert_eq!(poll_ms(Duration::from_micros(1)), 1);
            assert_eq!(poll_ms(Duration::from_micros(1000)), 1);
            assert_eq!(poll_ms(Duration::from_micros(1001)), 2);
            assert_eq!(poll_ms(Duration::MAX), i32::MAX);
        }
    }
}
