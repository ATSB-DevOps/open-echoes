//! Where a request comes from, and the notice for administrators about a machine in front of Echoes that is not trusted.

use crate::state::AppState;
use axum::http::HeaderMap;
use serde_json::json;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

/// Walks from our own proxy towards the visitor and stops at the first address that is not trusted. Behind an entry that
/// cannot be read anything may be made up, so there the last trusted machine is all that is known.
fn nearest(peer: IpAddr, headers: &HeaderMap, trusted: impl Fn(&IpAddr) -> bool) -> IpAddr {
    let mut last = peer;
    for line in headers.get_all("x-forwarded-for").iter().collect::<Vec<_>>().into_iter().rev() {
        for entry in line.to_str().unwrap_or("?").rsplit(',') {
            match entry.trim().parse::<IpAddr>() {
                Ok(ip) if trusted(&ip) => last = ip,
                Ok(ip) => return ip,
                Err(_) => return last,
            }
        }
    }
    last
}

/// The caller's address. Forwarded headers count only when a trusted proxy sent them.
pub fn client_ip(state: &AppState, parts_ip: Option<IpAddr>, headers: &HeaderMap) -> IpAddr {
    let peer = parts_ip.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let trusted = |ip: &IpAddr| state.cfg.trusted_proxies.iter().any(|n| n.contains(&ip.to_canonical()));
    if !trusted(&peer) {
        if headers.contains_key("x-forwarded-for") {
            notice(state, peer.to_canonical());
        }
        return peer.to_canonical();
    }
    // The nearest address that is not one of our proxies.
    let client = nearest(peer, headers, trusted).to_canonical();
    // Our own proxy names whom it took for the visitor. If that machine passed on another address, the proxy did not trust it.
    let said = ["x-echoes-forwarded", "cf-connecting-ip"].iter().filter_map(|h| headers.get(*h)?.to_str().ok());
    let said = said.filter_map(|v| v.rsplit(',').next()?.trim().parse::<IpAddr>().ok()).next();
    if said.is_some_and(|ip| ip.to_canonical() != client) {
        notice(state, client);
    }
    client
}

/// A tunnel or proxy of the organisation connects from here. Nobody on the internet does.
fn inside(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || (v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1])),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
    }
}

/// So many requests, over so long, before it is worth telling an administrator.
const REQUESTS: u32 = 5;
const OVER: Duration = Duration::from_secs(60);
/// A pause this long starts the count again.
const PAUSE: Duration = Duration::from_secs(600);
/// How long after the last such request the health page shows it.
const SHOWN: Duration = Duration::from_secs(86_400);
const REMEMBERED: usize = 64;

struct Seen {
    address: IpAddr,
    first: Instant,
    last: Instant,
    requests: u32,
    told: bool,
}
#[derive(Default)]
pub struct Notices(Vec<Seen>);
impl Notices {
    /// Counts a request that passed on somebody else's address. True when administrators should now hear of it.
    fn note(&mut self, address: IpAddr, now: Instant) -> bool {
        // Any visitor can send such headers, and must not get an administrator to trust them.
        if !inside(address) {
            return false;
        }
        self.0.retain(|s| now.duration_since(s.last) < SHOWN);
        let Some(seen) = self.0.iter_mut().find(|s| s.address == address) else {
            if self.0.len() >= REMEMBERED
                && let Some(oldest) = self.0.iter().enumerate().min_by_key(|(_, s)| (s.told, s.last)).map(|(i, _)| i)
            {
                self.0.remove(oldest);
            }
            self.0.push(Seen { address, first: now, last: now, requests: 1, told: false });
            return false;
        };
        if !seen.told && now.duration_since(seen.last) > PAUSE {
            (seen.first, seen.requests) = (now, 0);
        }
        seen.last = now;
        seen.requests = seen.requests.saturating_add(1);
        let tell = !seen.told && seen.requests >= REQUESTS && now.duration_since(seen.first) >= OVER;
        seen.told |= tell;
        tell
    }
    fn shown(&self, now: Instant) -> Option<IpAddr> {
        let live = self.0.iter().filter(|s| s.told && now.duration_since(s.last) < SHOWN);
        live.max_by_key(|s| s.last).map(|s| s.address)
    }
}

fn notice(state: &AppState, address: IpAddr) {
    let new = state.forwarded.lock().is_ok_and(|mut n| n.note(address, Instant::now()));
    if new {
        state.system_event(
            "warn",
            "api",
            "untrusted_proxy",
            json!({"address": address}),
            "A machine inside your network passes on visitors' addresses but is not trusted, so everyone seems to come from it. Add its address to ECHOES_TUNNEL_FROM only if you recognise it as your own tunnel or proxy. Otherwise leave the setting alone: whoever uses that machine could then choose the address that Echoes records.",
        );
    }
}
pub fn untrusted_proxy(state: &AppState) -> Option<IpAddr> {
    state.forwarded.lock().ok()?.shown(Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_that_cannot_be_read_ends_the_walk() {
        let (proxy, peer): (IpAddr, IpAddr) = ("10.0.0.2".parse().unwrap(), "127.0.0.1".parse().unwrap());
        let ask = |lines: &[&[u8]]| {
            let mut h = HeaderMap::new();
            for l in lines {
                h.append("x-forwarded-for", axum::http::HeaderValue::from_bytes(l).unwrap());
            }
            nearest(peer, &h, |ip| *ip == proxy || *ip == peer).to_string()
        };
        assert_eq!(ask(&[b"6.6.6.6, 203.0.113.9, 10.0.0.2"]), "203.0.113.9");
        assert_eq!(ask(&[b"6.6.6.6", b"203.0.113.9"]), "203.0.113.9");
        assert_eq!(ask(&[b"6.6.6.6, unknown"]), "127.0.0.1");
        assert_eq!(ask(&[b"6.6.6.6, unknown, 10.0.0.2"]), "10.0.0.2");
        assert_eq!(ask(&[b"6.6.6.6, 203.0.113.9:4711"]), "127.0.0.1");
        assert_eq!(ask(&[b"6.6.6.6", b"\xff\xfe"]), "127.0.0.1");
        assert_eq!(ask(&[]), "127.0.0.1");
    }

    fn told(address: &str, every: u64, times: u64) -> bool {
        let (mut n, start, address) = (Notices::default(), Instant::now(), address.parse().unwrap());
        let told = (0..times).filter(|i| n.note(address, start + Duration::from_secs(every * i))).count();
        let end = start + Duration::from_secs(every * times);
        assert_eq!(n.shown(end), (told > 0).then_some(address));
        assert_eq!(n.shown(end + SHOWN), None);
        assert!(told <= 1);
        told == 1
    }

    #[test]
    fn only_lasting_traffic_from_inside_is_worth_a_notice() {
        for ip in ["10.1.2.3", "172.16.0.1", "192.168.1.1", "127.0.0.1", "100.64.0.1", "::1", "fd00::9", "::ffff:10.0.0.1"] {
            let ip = ip.trim_start_matches("::ffff:");
            assert!(told(ip, 15, 20), "{ip}");
            assert!(!told(ip, 0, 1), "{ip}: one request");
            assert!(!told(ip, 1, 50), "{ip}: many requests in less than a minute");
            assert!(!told(ip, 59, 2), "{ip}: two requests");
            assert!(!told(ip, 700, 20), "{ip}: one now and then");
        }
        for ip in ["203.106.1.1", "198.51.100.7", "169.254.1.1", "100.128.0.1", "2404:6800:4001:80e::200e", "fe80::1"] {
            assert!(!told(ip, 15, 1000), "{ip}");
        }
    }

    #[test]
    fn many_addresses_do_not_fill_the_memory() {
        let (mut n, start) = (Notices::default(), Instant::now());
        for i in 0..6 {
            n.note("10.0.0.1".parse().unwrap(), start + Duration::from_secs(20 * i));
        }
        for i in 0..1000u32 {
            n.note(IpAddr::V4(Ipv4Addr::from(0x0a01_0000 + i)), start + Duration::from_secs(120));
        }
        assert!(n.0.len() <= REMEMBERED);
        assert_eq!(n.shown(start + Duration::from_secs(121)), Some("10.0.0.1".parse().unwrap()));
    }
}
