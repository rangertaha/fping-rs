use std::time::Duration;

use serde_json::{Value, json};

use crate::arp::format_mac;
use crate::engine::{Host, IcmpError, Split, Totals};

/// Milliseconds with about three significant digits, as fping prints them:
/// 0.024, 1.46, 40.1, 120.
pub fn ms(d: Duration) -> String {
    let v = d.as_secs_f64() * 1000.0;
    let decimals = match v {
        v if v < 1.0 => 3,
        v if v < 10.0 => 2,
        v if v < 100.0 => 1,
        _ => 0,
    };
    format!("{v:.decimals$}")
}

fn ms_f(d: Option<Duration>) -> Value {
    match d {
        Some(d) => json!((d.as_secs_f64() * 1_000_000.0).round() / 1000.0),
        None => Value::Null,
    }
}

/// With `bare` (the -a filter) only the name is printed, so the list is easy to reuse.
pub fn alive_line(name: &str, bare: bool, mac: Option<&[u8; 6]>, rtt: Option<Duration>) -> String {
    let mut s = if bare {
        name.to_string()
    } else {
        format!("{name} is alive")
    };
    if let Some(mac) = mac {
        s += &format!(" [{}]", format_mac(mac));
    }
    if let Some(rtt) = rtt {
        s += &format!(" ({} ms)", ms(rtt));
    }
    s
}

pub fn unreachable_line(name: &str) -> String {
    format!("{name} is unreachable")
}

/// fping's warning for an ICMP error about a ping to `name`.
pub fn icmp_error_line(e: &IcmpError, name: &str) -> String {
    let echo = if e.v6 {
        "ICMPv6 Echo Request"
    } else {
        "ICMP Echo"
    };
    format!("{} from {} for {echo} sent to {name}", e.message, e.from)
}

pub fn reply_line(
    name: &str,
    width: usize,
    ping: u32,
    bytes: usize,
    rtt: Duration,
    h: &Host,
) -> String {
    let avg = h.avg().unwrap_or_default();
    let mac = h
        .mac
        .map(|m| format!(" [{}]", format_mac(&m)))
        .unwrap_or_default();
    format!(
        "{name:<width$} : [{ping}], {bytes} bytes, {} ms ({} avg, {}% loss){mac}",
        ms(rtt),
        ms(avg),
        h.running_loss_pct()
    )
}

/// Another reply to a ping that was already answered, as fping prints it:
/// the name isn't padded.
pub fn duplicate_line(name: &str, ping: u32, bytes: usize, rtt: Duration) -> String {
    format!(
        "{name} : duplicate for [{ping}], {bytes} bytes, {} ms",
        ms(rtt)
    )
}

/// A ping that went unanswered in count mode, as fping prints it.
pub fn timeout_line(name: &str, width: usize, ping: u32, h: &Host) -> String {
    let avg = h.avg().map(ms).unwrap_or_else(|| "NaN".into());
    format!(
        "{name:<width$} : [{ping}], timed out ({avg} avg, {}% loss)",
        h.running_loss_pct()
    )
}

/// Outage time as -o shows it: pings without a reply times the period.
pub fn outage_ms(sent: u32, received: u32, period_ms: u64) -> u64 {
    u64::from(sent.saturating_sub(received)).saturating_mul(period_ms)
}

/// With `period_ms` (-o) the outage time is shown too.
pub fn host_summary(name: &str, width: usize, h: &Host, period_ms: Option<u64>) -> String {
    let mut s = format!(
        "{name:<width$} : xmt/rcv/%loss = {}/{}/{}%",
        h.sent,
        h.received,
        h.loss_pct()
    );
    if let Some(p) = period_ms {
        s += &format!(", outage(ms) = {}", outage_ms(h.sent, h.received, p));
    }
    if let (Some(min), Some(avg), Some(max)) = (h.min, h.avg(), h.max) {
        s += &format!(", min/avg/max = {}/{}/{}", ms(min), ms(avg), ms(max));
    }
    s
}

/// A host's line at the end of -C: each ping's time, or - if unanswered.
pub fn vcount_summary(name: &str, width: usize, h: &Host) -> String {
    let mut s = format!("{name:<width$} :");
    for rtt in &h.rtts {
        s.push(' ');
        match rtt {
            Some(d) => s += &ms(*d),
            None => s.push('-'),
        }
    }
    s
}

/// A host's line in the interim report SIGQUIT prints, as fping prints it.
pub fn split_summary(name: &str, width: usize, s: &Split, period_ms: Option<u64>) -> String {
    let lost = s.sent - s.received.min(s.sent);
    let pct = (lost as u64 * 100).checked_div(s.sent as u64).unwrap_or(0);
    let mut line = format!(
        "{name:<width$} : xmt/rcv/%loss = {}/{}/{pct}%",
        s.sent, s.received
    );
    if let Some(p) = period_ms {
        line += &format!(", outage(ms) = {}", outage_ms(s.sent, s.received, p));
    }
    if let (Some(min), Some(avg), Some(max)) = (s.min, s.avg(), s.max) {
        line += &format!(", min/avg/max = {}/{}/{}", ms(min), ms(avg), ms(max));
    }
    line
}

/// The `[1797131350.94072]` stamp -D puts in front of per-ping lines.
pub fn timestamp(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    format!("[{secs:.5}]")
}

/// A host's interim counts as netdata charts, the way fping's -N prints
/// them. The charts are defined on the first report only.
pub fn netdata(name: &str, s: &Split, first: bool, every_secs: u64) -> String {
    let id: String = name
        .chars()
        .map(|c| if c == '.' || c == ':' { '_' } else { c })
        .collect();
    let mut out = String::new();
    let mut line = |l: String| {
        out += &l;
        out.push('\n');
    };
    if first {
        line(format!(
            "CHART fping.{id}_packets '' 'FPing Packets for host {name}' packets '{name}' fping.packets line 110020 {every_secs}"
        ));
        line("DIMENSION xmt sent absolute 1 1".into());
        line("DIMENSION rcv received absolute 1 1".into());
    }
    line(format!("BEGIN fping.{id}_packets"));
    line(format!("SET xmt = {}", s.sent));
    line(format!("SET rcv = {}", s.received));
    line("END".into());
    if first {
        line(format!(
            "CHART fping.{id}_quality '' 'FPing Quality for host {name}' percentage '{name}' fping.quality area 110010 {every_secs}"
        ));
        line("DIMENSION returned '' absolute 1 1".into());
    }
    let returned = (u64::from(s.received) * 100)
        .checked_div(u64::from(s.sent))
        .unwrap_or(0);
    line(format!("BEGIN fping.{id}_quality"));
    line(format!("SET returned = {returned}"));
    line("END".into());
    if first {
        line(format!(
            "CHART fping.{id}_latency '' 'FPing Latency for host {name}' ms '{name}' fping.latency area 110000 {every_secs}"
        ));
        line("DIMENSION min minimum absolute 1 1000000".into());
        line("DIMENSION max maximum absolute 1 1000000".into());
        line("DIMENSION avg average absolute 1 1000000".into());
    }
    line(format!("BEGIN fping.{id}_latency"));
    if let (Some(min), Some(avg), Some(max)) = (s.min, s.avg(), s.max) {
        line(format!("SET min = {}", min.as_nanos()));
        line(format!("SET avg = {}", avg.as_nanos()));
        line(format!("SET max = {}", max.as_nanos()));
    }
    line("END".into());
    out.pop();
    out
}

/// Seconds since the epoch.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Local time of day as `[HH:MM:SS]` shows it in the interim report.
pub fn clock(secs: i64) -> String {
    // SAFETY: localtime_r only writes the tm it is given.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let t = secs as libc::time_t;
        if libc::localtime_r(&t, &mut tm).is_null() {
            return "--:--:--".into();
        }
        tm
    };
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

#[derive(Debug, Default, Clone)]
pub struct Counts {
    pub targets: usize,
    pub alive: usize,
    pub unreachable: usize,
    pub unknown: usize,
}

pub fn stats(c: &Counts, t: &Totals, probe: &str) -> String {
    let avg = t.avg();
    let mut lines = vec![
        format!("{:>8} targets", c.targets),
        format!("{:>8} alive", c.alive),
        format!("{:>8} unreachable", c.unreachable),
        format!("{:>8} unknown addresses", c.unknown),
        String::new(),
        format!("{:>8} timeouts (waiting for response)", t.timeouts),
        format!("{:>8} {probe} requests sent", t.sent),
        // Like fping, duplicate and late replies count here, but not in
        // the times.
        format!(
            "{:>8} {probe} replies received",
            t.received + t.duplicates + t.late
        ),
    ];
    if probe != "ARP" {
        lines.push(format!("{:>8} other ICMP received", t.other_icmp));
    }
    lines.push(String::new());
    let rtt = |d: Option<Duration>| d.map(ms).unwrap_or_else(|| "-".into());
    // Same widths as fping, which doesn't line these up with the counts,
    // and a blank line at the end.
    lines.push(format!(" {} ms (min round trip time)", rtt(t.min)));
    lines.push(format!(" {} ms (avg round trip time)", rtt(avg)));
    lines.push(format!(" {} ms (max round trip time)", rtt(t.max)));
    lines.push(format!(
        " {:>12.3} sec (elapsed real time)",
        t.elapsed.as_secs_f64()
    ));
    lines.push(String::new());
    lines.join("\n")
}

pub fn host_json(h: &Host) -> Value {
    let mut v = json!({
        "target": h.name,
        "address": h.addr.to_string(),
        "status": if h.alive() { "alive" } else { "unreachable" },
        "sent": h.sent,
        "received": h.received,
        "loss_pct": h.loss_pct(),
        "rtt_ms": {"min": ms_f(h.min), "avg": ms_f(h.avg()), "max": ms_f(h.max)},
    });
    if let Some(mac) = &h.mac {
        v["mac"] = json!(format_mac(mac));
    }
    if let Some(e) = &h.error {
        v["error"] = json!(e);
    }
    v
}

pub fn unknown_json(name: &str, error: &str) -> Value {
    json!({"target": name, "address": null, "status": "unknown", "error": error})
}

pub fn summary_json(c: &Counts, t: &Totals) -> Value {
    let avg = t.avg();
    json!({
        "targets": c.targets,
        "alive": c.alive,
        "unreachable": c.unreachable,
        "unknown": c.unknown,
        "sent": t.sent,
        "received": t.received,
        "duplicates": t.duplicates,
        "late": t.late,
        "timeouts": t.timeouts,
        "other_icmp": t.other_icmp,
        "rtt_ms": {"min": ms_f(t.min), "avg": ms_f(avg), "max": ms_f(t.max)},
        "elapsed_ms": ms_f(Some(t.elapsed)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> Host {
        let mut h = Host::new("localhost".into(), "127.0.0.1".parse().unwrap(), 0);
        h.sent = 4;
        h.received = 3;
        h.min = Some(Duration::from_micros(20));
        h.max = Some(Duration::from_micros(60));
        h.sum = Duration::from_micros(120);
        h.lost = 1;
        h
    }

    #[test]
    fn rtt_precision_like_fping() {
        let us = Duration::from_micros;
        assert_eq!(ms(us(24)), "0.024");
        assert_eq!(ms(us(1460)), "1.46");
        assert_eq!(ms(us(9380)), "9.38");
        assert_eq!(ms(us(40_150)), "40.1");
        assert_eq!(ms(us(120_247)), "120");
        assert_eq!(ms(us(1_100_000)), "1100");
    }

    #[test]
    fn vcount_line_like_fping() {
        let us = Duration::from_micros;
        let mut h = host();
        h.rtts = vec![Some(us(50)), None, Some(us(1460))];
        assert_eq!(vcount_summary("a", 3, &h), "a   : 0.050 - 1.46");
        h.rtts.clear();
        assert_eq!(vcount_summary("a", 1, &h), "a :");
    }

    #[test]
    fn split_lines_like_fping() {
        let us = Duration::from_micros;
        let mut s = Split::default();
        assert_eq!(
            split_summary("a", 3, &s, None),
            "a   : xmt/rcv/%loss = 0/0/0%"
        );
        s.sent = 3;
        assert_eq!(
            split_summary("a", 1, &s, None),
            "a : xmt/rcv/%loss = 3/0/100%"
        );
        s.received = 2;
        s.min = Some(us(20));
        s.max = Some(us(60));
        s.sum = us(80);
        assert_eq!(
            split_summary("a", 1, &s, None),
            "a : xmt/rcv/%loss = 3/2/33%, min/avg/max = 0.020/0.040/0.060"
        );
    }

    #[test]
    fn outage_lines_like_fping() {
        let h = host();
        assert_eq!(
            host_summary("localhost", 9, &h, Some(300)),
            "localhost : xmt/rcv/%loss = 4/3/25%, outage(ms) = 300, min/avg/max = 0.020/0.040/0.060"
        );
        let dead = Host::new("x".into(), "127.0.0.2".parse().unwrap(), 0);
        assert_eq!(
            host_summary("x", 1, &dead, Some(1000)),
            "x : xmt/rcv/%loss = 0/0/0%, outage(ms) = 0"
        );
        let s = Split {
            sent: 3,
            ..Split::default()
        };
        assert_eq!(
            split_summary("a", 1, &s, Some(300)),
            "a : xmt/rcv/%loss = 3/0/100%, outage(ms) = 900"
        );
        assert_eq!(outage_ms(u32::MAX, 0, u64::MAX), u64::MAX);
        assert_eq!(outage_ms(1, 2, 100), 0);
    }

    #[test]
    fn timestamps_have_five_decimals() {
        let t = std::time::UNIX_EPOCH + Duration::from_micros(1_797_131_350_940_720);
        assert_eq!(timestamp(t), "[1797131350.94072]");
        assert_eq!(timestamp(std::time::UNIX_EPOCH), "[0.00000]");
    }

    #[test]
    fn netdata_like_fping() {
        let us = Duration::from_micros;
        let s = Split {
            sent: 40,
            received: 7,
            min: Some(us(33)),
            max: Some(us(58)),
            sum: us(280),
        };
        let first = netdata("::1", &s, true, 1);
        let lines: Vec<&str> = first.lines().collect();
        assert_eq!(lines.len(), 21);
        assert_eq!(
            lines[0],
            "CHART fping.__1_packets '' 'FPing Packets for host ::1' packets '::1' fping.packets line 110020 1"
        );
        assert_eq!(lines[4], "SET xmt = 40");
        // 7 of 40 is 17.5%, which fping cuts down to 17.
        assert_eq!(lines[10], "SET returned = 17");
        assert_eq!(lines[17], "SET min = 33000");
        assert_eq!(lines[18], "SET avg = 40000");
        assert_eq!(lines[19], "SET max = 58000");
        assert_eq!(lines[20], "END");

        let later = netdata("10.0.0.1", &Split::default(), false, 2);
        assert_eq!(
            later,
            "BEGIN fping.10_0_0_1_packets\nSET xmt = 0\nSET rcv = 0\nEND\n\
             BEGIN fping.10_0_0_1_quality\nSET returned = 0\nEND\n\
             BEGIN fping.10_0_0_1_latency\nEND"
        );
    }

    #[test]
    fn clock_is_hours_minutes_seconds() {
        let c = clock(now());
        assert_eq!(c.len(), 8, "{c}");
        assert!(
            c.chars().enumerate().all(|(i, ch)| if i == 2 || i == 5 {
                ch == ':'
            } else {
                ch.is_ascii_digit()
            }),
            "{c}"
        );
        assert_eq!(clock(i64::MAX), "--:--:--");
    }

    #[test]
    fn lines() {
        assert_eq!(alive_line("a", false, None, None), "a is alive");
        assert_eq!(alive_line("a", true, None, None), "a");
        assert_eq!(
            alive_line(
                "a",
                false,
                Some(&[2, 0, 0, 0, 0, 1]),
                Some(Duration::from_micros(1500))
            ),
            "a is alive [02:00:00:00:00:01] (1.50 ms)"
        );
        assert_eq!(unreachable_line("b"), "b is unreachable");
        let e = IcmpError {
            from: "198.51.100.1".parse().unwrap(),
            message: "ICMP Host Unreachable".into(),
            v6: false,
        };
        assert_eq!(
            icmp_error_line(&e, "b"),
            "ICMP Host Unreachable from 198.51.100.1 for ICMP Echo sent to b"
        );
        let e = IcmpError {
            from: "2001:db8::1".parse().unwrap(),
            message: "ICMPv6 Packet Too Big".into(),
            v6: true,
        };
        assert_eq!(
            icmp_error_line(&e, "b"),
            "ICMPv6 Packet Too Big from 2001:db8::1 for ICMPv6 Echo Request sent to b"
        );
    }

    #[test]
    fn reply_and_summary() {
        let h = host();
        assert_eq!(
            reply_line("localhost", 10, 2, 64, Duration::from_micros(30), &h),
            "localhost  : [2], 64 bytes, 0.030 ms (0.040 avg, 25% loss)"
        );
        assert_eq!(
            host_summary("localhost", 9, &h, None),
            "localhost : xmt/rcv/%loss = 4/3/25%, min/avg/max = 0.020/0.040/0.060"
        );
        let dead = Host::new("x".into(), "127.0.0.2".parse().unwrap(), 0);
        assert_eq!(
            host_summary("x", 1, &dead, None),
            "x : xmt/rcv/%loss = 0/0/0%"
        );
    }

    /// With -t longer than -p a later ping can be in flight when a reply
    /// arrives. fping doesn't count it as lost, and neither do we.
    #[test]
    fn reply_line_ignores_pings_in_flight() {
        let mut h = host();
        h.sent = 5;
        h.lost = 0;
        assert_eq!(
            reply_line("a", 1, 2, 64, Duration::from_micros(30), &h),
            "a : [2], 64 bytes, 0.030 ms (0.040 avg, 0% loss)"
        );
    }

    #[test]
    fn timeout_lines_like_fping() {
        let mut dead = Host::new("192.0.2.1".into(), "192.0.2.1".parse().unwrap(), 0);
        dead.sent = 1;
        dead.lost = 1;
        assert_eq!(
            timeout_line("192.0.2.1", 10, 0, &dead),
            "192.0.2.1  : [0], timed out (NaN avg, 100% loss)"
        );
        assert_eq!(
            timeout_line("localhost", 9, 3, &host()),
            "localhost : [3], timed out (0.040 avg, 25% loss)"
        );
    }

    #[test]
    fn json_shapes() {
        let v = host_json(&host());
        assert_eq!(v["status"], "alive");
        assert_eq!(v["address"], "127.0.0.1");
        assert_eq!(v["loss_pct"], 25);
        assert_eq!(v["rtt_ms"]["avg"], 0.04);
        assert!(v.get("mac").is_none());
        let u = unknown_json("nope", "not found");
        assert_eq!(u["status"], "unknown");
        assert!(u["address"].is_null());
    }

    #[test]
    fn json_carries_mac_and_send_error() {
        let mut h = Host::new("10.9.0.2".into(), "10.9.0.2".parse().unwrap(), 0);
        h.sent = 2;
        h.mac = Some([0xa2, 0, 0, 0, 0, 0x0b]);
        h.error = Some("Network is unreachable".into());
        let v = host_json(&h);
        assert_eq!(v["status"], "unreachable");
        assert_eq!(v["mac"], "a2:00:00:00:00:0b");
        assert_eq!(v["error"], "Network is unreachable");
        assert_eq!(v["loss_pct"], 100);
        assert!(v["rtt_ms"]["avg"].is_null());
    }

    #[test]
    fn summary_json_numbers() {
        let c = Counts {
            targets: 2,
            alive: 1,
            unreachable: 1,
            unknown: 1,
        };
        let t = Totals {
            sent: 3,
            received: 2,
            timeouts: 1,
            other_icmp: 2,
            duplicates: 0,
            late: 0,
            min: Some(Duration::from_micros(10)),
            max: Some(Duration::from_micros(30)),
            sum: Duration::from_micros(40),
            elapsed: Duration::from_micros(1_234_567),
        };
        let v = summary_json(&c, &t);
        assert_eq!(v["unknown"], 1);
        assert_eq!(v["timeouts"], 1);
        assert_eq!(v["other_icmp"], 2);
        assert_eq!(v["rtt_ms"]["min"], 0.01);
        assert_eq!(v["rtt_ms"]["avg"], 0.02);
        assert_eq!(v["rtt_ms"]["max"], 0.03);
        assert_eq!(v["elapsed_ms"], 1234.567);
        let v = summary_json(&c, &Totals::default());
        assert!(v["rtt_ms"]["avg"].is_null());
    }

    /// The totals count replies in a u64, so the average must not wrap at
    /// 2^32 replies.
    #[test]
    fn average_over_many_replies() {
        let c = Counts::default();
        let t = Totals {
            received: 1 << 32,
            sum: Duration::from_micros(1 << 32) * 3,
            ..Default::default()
        };
        assert_eq!(summary_json(&c, &t)["rtt_ms"]["avg"], 0.003);
        assert!(stats(&c, &t, "ICMP Echo").contains("\n 0.003 ms (avg round trip time)\n"));
        let t = Totals {
            received: (1 << 32) + 2,
            sum: Duration::from_millis((1 << 32) + 2),
            ..t
        };
        assert_eq!(summary_json(&c, &t)["rtt_ms"]["avg"], 1.0);
    }

    #[test]
    fn reply_line_shows_mac_in_arp_mode() {
        let mut h = host();
        h.mac = Some([2, 0, 0, 0, 0, 1]);
        assert_eq!(
            reply_line("a", 1, 0, 28, Duration::from_micros(7), &h),
            "a : [0], 28 bytes, 0.007 ms (0.040 avg, 25% loss) [02:00:00:00:00:01]"
        );
    }

    #[test]
    fn stats_block() {
        let c = Counts {
            targets: 2,
            alive: 1,
            unreachable: 1,
            unknown: 0,
        };
        let t = Totals {
            sent: 4,
            received: 1,
            timeouts: 3,
            ..Default::default()
        };
        let s = stats(&c, &t, "ICMP Echo");
        assert!(s.contains("       2 targets"));
        assert!(s.contains("       4 ICMP Echo requests sent"));
        assert!(
            s.contains("       1 ICMP Echo replies received\n       0 other ICMP received\n\n"),
            "{s}"
        );
        // ARP mode has no ICMP to count.
        assert!(!stats(&c, &t, "ARP").contains("other ICMP"));
        assert!(s.contains("\n - ms (min round trip time)\n"), "{s}");
        assert!(
            s.ends_with("\n        0.000 sec (elapsed real time)\n"),
            "{s}"
        );
        let t = Totals {
            received: 1,
            min: Some(Duration::from_micros(30)),
            max: Some(Duration::from_millis(1200)),
            sum: Duration::from_micros(30),
            elapsed: Duration::from_millis(12_345),
            ..t
        };
        let s = stats(&c, &t, "ICMP Echo");
        assert!(s.contains("\n 0.030 ms (min round trip time)\n"), "{s}");
        assert!(s.contains("\n 1200 ms (max round trip time)\n"), "{s}");
        assert!(
            s.contains("\n       12.345 sec (elapsed real time)\n"),
            "{s}"
        );
    }

    /// Like fping, duplicate and late replies count as replies received in
    /// -s, but not in the times, and the duplicate line isn't padded.
    #[test]
    fn duplicates_like_fping() {
        let t = Totals {
            sent: 1,
            received: 1,
            duplicates: 3,
            late: 2,
            min: Some(Duration::from_micros(30)),
            max: Some(Duration::from_micros(30)),
            sum: Duration::from_micros(30),
            ..Default::default()
        };
        let s = stats(&Counts::default(), &t, "ICMP Echo");
        assert!(s.contains("       6 ICMP Echo replies received\n"), "{s}");
        assert!(s.contains("\n 0.030 ms (avg round trip time)\n"), "{s}");
        let v = summary_json(&Counts::default(), &t);
        assert_eq!(
            (v["received"].clone(), v["duplicates"].clone()),
            (json!(1), json!(3))
        );
        assert_eq!(
            duplicate_line("127.0.0.1", 0, 64, Duration::from_micros(10_100)),
            "127.0.0.1 : duplicate for [0], 64 bytes, 10.1 ms"
        );
    }
}

#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    fn host_with(rtts: &[u64], sent: u32) -> Host {
        let mut h = Host::new("h".into(), "192.0.2.1".parse().unwrap(), 0);
        h.sent = sent;
        for &us in rtts {
            h.record(Duration::from_nanos(us));
        }
        h
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// About three significant digits: 3, 2, 1 or 0 decimals by size,
        /// and the text reads back as the value it stands for.
        #[test]
        fn ms_precision(ns in 0u64..10_000_000_000_000) {
            let v = ns as f64 / 1e6;
            let s = ms(Duration::from_nanos(ns));
            let decimals = s.split_once('.').map_or(0, |(_, d)| d.len());
            let want = if v < 1.0 { 3 } else if v < 10.0 { 2 } else if v < 100.0 { 1 } else { 0 };
            prop_assert_eq!(decimals, want, "{}", s);
            let back: f64 = s.parse().unwrap();
            prop_assert!((back - v).abs() <= 0.5 * 10f64.powi(-(want as i32)) + 1e-9, "{} for {}", s, v);
        }

        /// min, avg and max agree with a reference worked out here; loss is
        /// rounded down like fping.
        #[test]
        fn host_statistics(
            rtts in prop::collection::vec(0u64..10_000_000_000, 1..50),
            extra in 0u32..50,
        ) {
            let sent = rtts.len() as u32 + extra;
            let h = host_with(&rtts, sent);
            let ns = |d: Option<Duration>| d.unwrap().as_nanos() as u64;
            prop_assert_eq!(ns(h.min), *rtts.iter().min().unwrap());
            prop_assert_eq!(ns(h.max), *rtts.iter().max().unwrap());
            let sum: u128 = rtts.iter().map(|&n| n as u128).sum();
            let avg = h.avg().unwrap().as_nanos();
            // Duration division rounds down to the nanosecond.
            prop_assert_eq!(avg, sum / rtts.len() as u128);
            prop_assert_eq!(h.loss_pct() as u64, extra as u64 * 100 / sent as u64);
            prop_assert!(h.min <= h.avg() && h.avg() <= h.max);

            let v = host_json(&h);
            let json_ms = |d: Option<Duration>| (d.unwrap().as_nanos() as f64 / 1000.0).round() / 1000.0;
            prop_assert_eq!(v["rtt_ms"]["min"].as_f64().unwrap(), json_ms(h.min));
            prop_assert_eq!(v["rtt_ms"]["max"].as_f64().unwrap(), json_ms(h.max));
            prop_assert_eq!(v["sent"].as_u64().unwrap(), sent as u64);
            prop_assert_eq!(v["received"].as_u64().unwrap(), rtts.len() as u64);

            let summary = host_summary("h", 1, &h, None);
            let tail = format!(
                "xmt/rcv/%loss = {}/{}/{}%, min/avg/max = {}/{}/{}",
                sent, rtts.len(), h.loss_pct(), ms(h.min.unwrap()), ms(h.avg().unwrap()), ms(h.max.unwrap())
            );
            prop_assert!(summary.ends_with(&tail), "{}", summary);
        }

        /// The totals give the same numbers as one host with every reply.
        #[test]
        fn totals_match_hosts(rtts in prop::collection::vec(0u64..10_000_000_000, 0..50)) {
            let mut t = Totals::default();
            for &n in &rtts {
                t.record(Duration::from_nanos(n));
            }
            prop_assert_eq!(t.received, rtts.len() as u64);
            if rtts.is_empty() {
                prop_assert!(t.avg().is_none() && t.min.is_none() && t.max.is_none());
            } else {
                let h = host_with(&rtts, rtts.len() as u32);
                prop_assert_eq!((t.min, t.avg(), t.max), (h.min, h.avg(), h.max));
            }
        }

        /// Names are padded to the longest one, so the " : " lines up on every
        /// per-ping, timeout and summary line, like fping.
        #[test]
        fn columns_line_up(
            names in prop::collection::vec("[a-z0-9.:-]{1,40}", 1..8),
            ping in any::<u32>(),
            bytes in 0usize..70000,
            rtt in 0u64..10_000_000_000,
        ) {
            let width = names.iter().map(|n| n.len()).max().unwrap();
            let h = host_with(&[rtt], 2);
            let rtt = Duration::from_nanos(rtt);
            for n in &names {
                for line in [
                    reply_line(n, width, ping, bytes, rtt, &h),
                    timeout_line(n, width, ping, &h),
                    host_summary(n, width, &h, None),
                ] {
                    prop_assert_eq!(line.find(" : "), Some(width), "{}", line);
                    prop_assert!(line.starts_with(n.as_str()));
                }
            }
            let line = reply_line(&names[0], width, ping, bytes, rtt, &h);
            let rest = format!(" : [{ping}], {bytes} bytes, {} ms (", ms(rtt));
            prop_assert!(line[width..].starts_with(&rest), "{}", line);
        }
    }
}
