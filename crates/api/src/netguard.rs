//! Outgoing requests to addresses people type in. The address is resolved once, checked, and the
//! connection is pinned to it, so a name cannot point somewhere else between check and use.

use crate::config::Config;
use crate::error::{AppError, Result};
use ipnet::{IpNet, Ipv4Net};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

/// How far a kind of outgoing connection may go.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reach {
    /// The internet only: anybody with an account can name the address.
    Public,
    /// Also private networks, for hosts that a platform administrator listed. Never this machine or the networks of Echoes.
    Listed,
    /// AI endpoints must stay exclusively on one side of the boundary.
    Private,
    Outside,
    /// Also the networks of Echoes: a mail server often stands beside it.
    Mail,
    /// Anywhere, for the test suite.
    Test,
}

fn blocked() -> AppError {
    AppError::bad("address_not_allowed", "That address points into a private network.")
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}
fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19)))
}
fn is_public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // Only global unicast, without the ranges that carry an IPv4 address or are for documentation.
    (s[0] & 0xe000) == 0x2000
        && s[0] != 0x2002
        && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
        && !(s[0] == 0x3fff && s[1] < 0x1000)
}

/// Addresses that a host in a private network can have. Everything that is neither this nor public has a special meaning.
fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || (v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1])),
        IpAddr::V6(v6) => v6.is_unique_local(),
    }
}
fn allowed(reach: Reach, ip: IpAddr, own: &[IpNet]) -> bool {
    let ip = ip.to_canonical();
    match reach {
        Reach::Test => true,
        Reach::Public => is_public(ip),
        Reach::Mail => is_public(ip) || is_private(ip),
        Reach::Private => {
            let private = match ip {
                IpAddr::V4(v) => v.is_private(),
                IpAddr::V6(v) => v.is_unique_local(),
            };
            private && !own.iter().any(|n| n.contains(&ip))
        }
        Reach::Outside => is_public(ip) && !own.iter().any(|n| n.contains(&ip)),
        Reach::Listed => (is_public(ip) || is_private(ip)) && !own.iter().any(|n| n.contains(&ip)),
    }
}

/// The addresses of this machine and, in a container, the networks it shares with the other parts of Echoes. The network
/// of a machine without containers holds the rest of the organisation too, so there only the machine itself counts.
fn own_networks(cfg: &Config) -> Vec<IpNet> {
    let read = |name: &str| std::fs::read_to_string(format!("/proc/self/net/{name}")).unwrap_or_default();
    let container = Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists();
    let mut own = cfg.trusted_proxies.clone();
    own.extend(local_v4(&read("fib_trie")));
    own.extend(v6_networks(&read("if_inet6"), container));
    if container {
        own.extend(connected_v4(&read("route")));
    }
    own
}
fn local_v4(fib_trie: &str) -> Vec<IpNet> {
    let mut last = None;
    let mut out = vec![];
    for line in fib_trie.lines().map(str::trim) {
        if let Some(address) = line.strip_prefix("|-- ") {
            last = address.parse::<IpAddr>().ok();
        } else if line == "/32 host LOCAL" {
            out.extend(last.map(IpNet::from));
        }
    }
    out
}
/// Networks that are reached without a gateway.
fn connected_v4(route: &str) -> Vec<IpNet> {
    let address = |hex: &str| u32::from_str_radix(hex, 16).ok().map(|n| Ipv4Addr::from(n.to_le_bytes()));
    let line = |l: &str| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let (to, gateway, mask) = (address(f.get(1)?)?, address(f.get(2)?)?, address(f.get(7)?)?);
        let direct = gateway.is_unspecified() && !mask.is_unspecified();
        Ipv4Net::with_netmask(to, mask).ok().filter(|_| direct).map(IpNet::from)
    };
    route.lines().skip(1).filter_map(line).collect()
}
fn v6_networks(if_inet6: &str, whole: bool) -> Vec<IpNet> {
    let line = |l: &str| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let ip = Ipv6Addr::from(u128::from_str_radix(f.first()?, 16).ok()?);
        let prefix = u8::from_str_radix(f.get(2)?, 16).ok()?;
        IpNet::new(ip.into(), if whole { prefix } else { 128 }).ok()
    };
    if_inet6.lines().filter_map(line).collect()
}

/// Looks a host up and returns its addresses if every one of them may be reached.
pub async fn resolve(cfg: &Config, host: &str, port: u16, reach: Reach) -> Result<Vec<SocketAddr>> {
    let addresses: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((host, port)))
            .await
            .ok()
            .and_then(|r| r.ok())
            .map(|r| r.collect())
            .unwrap_or_default(),
    };
    if addresses.is_empty() {
        return Err(AppError::bad("host_not_found", "That host name could not be found."));
    }
    let own = if matches!(reach, Reach::Listed | Reach::Private | Reach::Outside) { own_networks(cfg) } else { vec![] };
    if addresses.iter().all(|a| allowed(reach, a.ip(), &own)) {
        return Ok(addresses);
    }
    Err(match reach {
        Reach::Public => blocked(),
        _ => AppError::bad("address_not_allowed", "That address belongs to this server or its own network."),
    })
}

/// A client that can reach only the checked addresses of this URL's host.
pub async fn client_for(cfg: &Config, url: &reqwest::Url, reach: Reach) -> Result<reqwest::Client> {
    let host = url.host_str().ok_or_else(blocked)?.trim_matches(['[', ']']).to_owned();
    let addresses = resolve(cfg, &host, url.port_or_known_default().unwrap_or(443), reach).await?;
    pinned(&host, &addresses)
}
/// The name is not looked up again: the second answer could be another one than the first, which was checked.
fn pinned(host: &str, addresses: &[SocketAddr]) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .user_agent("Echoes")
        .resolve_to_addrs(host, addresses)
        .build()
        .map_err(AppError::internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_hosts_and_mail_servers_stay_out_of_this_machine() {
        let own: Vec<IpNet> = vec!["172.18.0.0/16".parse().unwrap()];
        let may = |reach, ip: &str| allowed(reach, ip.parse().unwrap(), &own);
        for ip in ["127.0.0.1", "::1", "0.0.0.0", "::", "169.254.169.254", "fe80::1", "::ffff:127.0.0.1", "224.0.0.1", "64:ff9b::7f00:1"] {
            assert!(!may(Reach::Listed, ip) && !may(Reach::Mail, ip), "{ip}");
        }
        assert!(!may(Reach::Listed, "172.18.0.5") && !may(Reach::Listed, "::ffff:172.18.0.5") && may(Reach::Mail, "172.18.0.5"));
        for ip in ["10.4.0.9", "192.168.7.7", "fc00::9", "8.8.8.8"] {
            assert!(may(Reach::Listed, ip) && may(Reach::Mail, ip), "{ip}");
        }
        assert!(!may(Reach::Public, "10.4.0.9"));
        for ip in ["10.4.0.9", "192.168.7.7", "fc00::9"] {
            assert!(may(Reach::Private, ip) && !may(Reach::Outside, ip));
        }
        for ip in ["172.18.0.5", "::ffff:172.18.0.5", "::1", "127.0.0.1", "100.64.0.1", "169.254.169.254", "8.8.8.8"] {
            assert!(!may(Reach::Private, ip));
        }
    }

    #[tokio::test]
    async fn the_name_is_looked_up_once() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let _ = s.read(&mut [0; 1000]).await;
            let _ = s.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n").await;
        });
        // No name server knows this one, so an answer proves that nobody was asked. And a redirect is not followed here.
        let r = pinned("checked.invalid", &[address]).unwrap().get(format!("http://checked.invalid:{}/", address.port())).send().await;
        assert_eq!(r.unwrap().status(), 302);
    }

    #[test]
    fn own_networks_are_read_from_the_kernel() {
        let trie =
            "Local:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 172.18.0.0\n        /16 link UNICAST\n     |-- 172.18.0.5\n        /32 host LOCAL\n";
        assert_eq!(local_v4(trie), ["172.18.0.5/32".parse::<IpNet>().unwrap()]);
        let route = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\neth0\t00000000\t010012AC\t0003\t0\t0\t0\t00000000\neth0\t000012AC\t00000000\t0001\t0\t0\t0\t0000FFFF\n";
        assert_eq!(connected_v4(route), ["172.18.0.0/16".parse::<IpNet>().unwrap()]);
        let v6 = "fd000000000000000000000000000005 02 40 00 80 eth0\n";
        assert!(v6_networks(v6, true)[0].contains(&"fd00::9".parse::<IpAddr>().unwrap()));
        assert!(!v6_networks(v6, false)[0].contains(&"fd00::9".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn private_ranges_are_blocked() {
        for ip in [
            "10.1.2.3",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fc00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "2001:db8::1",
            "2002:0a00:0001::",
            "64:ff9b::a00:1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "203.106.1.1", "2404:6800:4001:80e::200e"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }
}
