use std::time::Duration;

use serde_json::{Value, json};

use crate::arp::format_mac;
use crate::engine::{Host, Totals};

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

/// A ping that went unanswered in count mode, as fping prints it.
pub fn timeout_line(name: &str, width: usize, ping: u32, h: &Host) -> String {
    let avg = h.avg().map(ms).unwrap_or_else(|| "NaN".into());
    format!(
        "{name:<width$} : [{ping}], timed out ({avg} avg, {}% loss)",
        h.running_loss_pct()
    )
}

pub fn host_summary(name: &str, width: usize, h: &Host) -> String {
    let mut s = format!(
        "{name:<width$} : xmt/rcv/%loss = {}/{}/{}%",
        h.sent,
        h.received,
        h.loss_pct()
    );
    if let (Some(min), Some(avg), Some(max)) = (h.min, h.avg(), h.max) {
        s += &format!(", min/avg/max = {}/{}/{}", ms(min), ms(avg), ms(max));
    }
    s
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
        format!("{:>8} {probe} replies received", t.received),
        String::new(),
    ];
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
        "timeouts": t.timeouts,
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
    }

    #[test]
    fn reply_and_summary() {
        let h = host();
        assert_eq!(
            reply_line("localhost", 10, 2, 64, Duration::from_micros(30), &h),
            "localhost  : [2], 64 bytes, 0.030 ms (0.040 avg, 25% loss)"
        );
        assert_eq!(
            host_summary("localhost", 9, &h),
            "localhost : xmt/rcv/%loss = 4/3/25%, min/avg/max = 0.020/0.040/0.060"
        );
        let dead = Host::new("x".into(), "127.0.0.2".parse().unwrap(), 0);
        assert_eq!(host_summary("x", 1, &dead), "x : xmt/rcv/%loss = 0/0/0%");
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
            min: Some(Duration::from_micros(10)),
            max: Some(Duration::from_micros(30)),
            sum: Duration::from_micros(40),
            elapsed: Duration::from_micros(1_234_567),
        };
        let v = summary_json(&c, &t);
        assert_eq!(v["unknown"], 1);
        assert_eq!(v["timeouts"], 1);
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
}
