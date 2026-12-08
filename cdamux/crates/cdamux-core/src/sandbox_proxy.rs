//! Network gate of a sandboxed worker (ADR-019 amendment 2026-12-08 (c)): an HTTP CONNECT
//! proxy on 127.0.0.1, run by the cdamux supervisor outside the sandbox. The Seatbelt
//! profile lets the worker reach only this port, so every connection names its host here:
//! the client's own domains pass, every other host is refused unless the worker was spawned
//! with `--web`. Plain-HTTP requests and IP literals are refused (no domain to check).
//! shortcut: one thread per connection, no keep-alive between CONNECTs; upgrade to an async
//! proxy if a worker ever holds hundreds of connections.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::thread;
use std::time::Duration;

/// Which CONNECT targets pass.
#[derive(Debug, Clone)]
pub struct ProxyPolicy {
    /// `example.com` (that host) or `*.example.com` (its subdomains and itself), lower case.
    pub domains: Vec<String>,
    /// `--web`: every host name passes (still no IP literal, no plain HTTP).
    pub any_host: bool,
    /// Allowed target ports.
    pub ports: Vec<u16>,
    /// Tests only: let names resolve to loopback / private addresses.
    pub allow_private: bool,
}

/// True for an address a worker may reach: not loopback, link-local, private (RFC 1918,
/// ULA), CGNAT / tailnet (100.64/10), unspecified, broadcast, multicast, documentation,
/// benchmarking, reserved, NAT64 / 6to4, nor an IPv4 address mapped into IPv6 that is one.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_broadcast()
                || a.is_multicast()
                || a.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240)
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let s = a.segments();
            !(a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || s[..6].iter().all(|x| *x == 0)
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] & 0xffc0) == 0xfec0
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                || (s[0] == 0x0064 && s[1] == 0xff9b)
                || s[0] == 0x2002)
        }
    }
}

/// This host's own interface addresses (a public one included: a local service bound to it).
pub fn local_addrs() -> Vec<IpAddr> {
    let mut out = Vec::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs allocates a list we walk read-only and free once.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let sa = (*cur).ifa_addr;
            if !sa.is_null() {
                match i32::from((*sa).sa_family) {
                    libc::AF_INET => {
                        let s = &*(sa as *const libc::sockaddr_in);
                        out.push(IpAddr::V4(std::net::Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr))));
                    }
                    libc::AF_INET6 => {
                        let s = &*(sa as *const libc::sockaddr_in6);
                        out.push(IpAddr::V6(std::net::Ipv6Addr::from(s.sin6_addr.s6_addr)));
                    }
                    _ => {}
                }
            }
            cur = (*cur).ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

impl ProxyPolicy {
    /// True when `host:port` may be reached.
    pub fn allows(&self, host: &str, port: u16) -> bool {
        let h = host.trim_end_matches('.').to_ascii_lowercase();
        let named = !h.is_empty()
            && h.parse::<IpAddr>().is_err()
            && !h.starts_with('[')
            && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
        let listed = self.any_host
            || self.domains.iter().any(|d| match d.strip_prefix("*.") {
                Some(base) => h == base || h.ends_with(&format!(".{base}")),
                None => h == *d,
            });
        named && listed && self.ports.contains(&port)
    }
}

/// Bind 127.0.0.1 on a free port and serve `policy` on a background thread; returns the port.
pub fn start_proxy(policy: ProxyPolicy) -> io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let p = policy.clone();
            thread::spawn(move || {
                let _ = serve(conn, &p);
            });
        }
    });
    Ok(port)
}

/// `host:port` of a `CONNECT host:port HTTP/1.x` request line.
fn connect_target(line: &str) -> Option<(String, u16)> {
    let mut parts = line.split_whitespace();
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if method != "CONNECT" || !version.starts_with("HTTP/1.") || parts.next().is_some() {
        return None;
    }
    let (host, port) = target.rsplit_once(':')?;
    Some((host.to_string(), port.parse().ok()?))
}

fn serve(client: TcpStream, policy: &ProxyPolicy) -> io::Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut reader = BufReader::new(client.try_clone()?);
    let mut line = String::new();
    reader.by_ref().take(8192).read_line(&mut line)?;
    // Drain the request headers (bounded).
    let mut total = line.len();
    loop {
        let mut h = String::new();
        let n = reader.by_ref().take(8192).read_line(&mut h)?;
        total += n;
        if n == 0 || h == "\r\n" || h == "\n" || total > 65536 {
            break;
        }
    }
    let mut client_w = client.try_clone()?;
    let target = connect_target(line.trim_end());
    let Some((host, port)) = target.filter(|(h, p)| policy.allows(h, *p)) else {
        client_w.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    // Resolve here and connect to the vetted address itself (no second lookup: no DNS
    // rebinding): every address of the name must be public and not this host's own.
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs()?.collect();
    let local = local_addrs();
    let vetted = policy.allow_private || (!addrs.is_empty() && addrs.iter().all(|a| public_ip(a.ip()) && !local.contains(&a.ip())));
    if !vetted {
        client_w.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    }
    let upstream = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(10)).ok());
    let Some(upstream) = upstream else {
        client_w.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    client_w.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    client.set_read_timeout(None)?;
    // Bytes the client sent after the headers (a TLS hello) are in the reader's buffer.
    let pending = reader.buffer().to_vec();
    let mut up_w = upstream.try_clone()?;
    up_w.write_all(&pending)?;
    let (mut up_r, mut cl_r) = (upstream.try_clone()?, client.try_clone()?);
    let t = thread::spawn(move || {
        let _ = io::copy(&mut up_r, &mut client_w);
        let _ = client_w.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut cl_r, &mut up_w);
    let _ = up_w.shutdown(Shutdown::Write);
    let _ = t.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_pass() {
        for bad in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "100.101.102.103",
            "0.0.0.0", "255.255.255.255", "224.0.0.1", "192.0.2.1", "198.18.0.1", "240.0.0.1",
            "::1", "::", "fe80::1", "fd00::1", "fc00::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1",
            "2001:db8::1", "64:ff9b::7f00:1", "2002:7f00:1::1", "::127.0.0.1"] {
            assert!(!public_ip(bad.parse().unwrap()), "{bad}");
        }
        for ok in ["1.1.1.1", "104.18.0.1", "2606:4700::1111", "::ffff:1.1.1.1"] {
            assert!(public_ip(ok.parse().unwrap()), "{ok}");
        }
        assert!(local_addrs().contains(&"127.0.0.1".parse().unwrap()), "own addresses are listed");
    }

    #[test]
    fn policy_matches_names_ports_and_wildcards() {
        let p = ProxyPolicy { domains: vec!["*.x.ai".into(), "grok.com".into()], any_host: false, ports: vec![443], allow_private: false };
        for ok in ["api.x.ai", "x.ai", "API.X.AI", "grok.com", "grok.com."] {
            assert!(p.allows(ok, 443), "{ok}");
        }
        for bad in ["evil.com", "x.ai.evil.com", "evilx.ai", "www.grok.com", "1.2.3.4", "[::1]", "a b"] {
            assert!(!p.allows(bad, 443), "{bad}");
        }
        assert!(!p.allows("api.x.ai", 22), "port");
        let web = ProxyPolicy { any_host: true, ..p };
        assert!(web.allows("example.org", 443) && !web.allows("10.0.0.1", 443), "--web: any name, no IP literal");
        assert_eq!(connect_target("CONNECT a.b:443 HTTP/1.1"), Some(("a.b".into(), 443)));
        assert_eq!(connect_target("GET http://a.b/ HTTP/1.1"), None);
    }

    fn ask(port: u16, req: &str) -> (String, TcpStream) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut status = String::new();
        r.read_line(&mut status).unwrap();
        let mut blank = String::new();
        r.read_line(&mut blank).unwrap();
        (status, s)
    }

    #[test]
    fn proxy_tunnels_allowed_hosts_and_refuses_others() {
        // An upstream echo server on localhost, reachable only when "localhost" is listed.
        let echo = TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_port = echo.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut c in echo.incoming().flatten() {
                let mut buf = [0u8; 5];
                if c.read_exact(&mut buf).is_ok() {
                    let _ = c.write_all(&buf);
                }
            }
        });
        let open = start_proxy(ProxyPolicy { domains: vec!["localhost".into()], any_host: false, ports: vec![echo_port], allow_private: true }).unwrap();
        let (status, mut s) = ask(open, &format!("CONNECT localhost:{echo_port} HTTP/1.1\r\nHost: x\r\n\r\n"));
        assert!(status.starts_with("HTTP/1.1 200"), "{status}");
        s.write_all(b"hello").unwrap();
        let mut back = [0u8; 5];
        s.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"hello");
        let shut = start_proxy(ProxyPolicy { domains: vec!["api.x.ai".into()], any_host: false, ports: vec![443], allow_private: false }).unwrap();
        // --web: any name passes the list, but one that resolves to loopback (SSRF to a
        // local service, the tailnet API) is refused.
        let web = start_proxy(ProxyPolicy { domains: vec![], any_host: true, ports: vec![echo_port], allow_private: false }).unwrap();
        let (status, _) = ask(web, &format!("CONNECT localhost:{echo_port} HTTP/1.1\r\n\r\n"));
        assert!(status.starts_with("HTTP/1.1 403"), "--web localhost: {status}");
        for req in [
            format!("CONNECT localhost:{echo_port} HTTP/1.1\r\n\r\n"),
            format!("CONNECT 127.0.0.1:{echo_port} HTTP/1.1\r\n\r\n"),
            "GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n".to_string(),
        ] {
            let (status, _) = ask(shut, &req);
            assert!(status.starts_with("HTTP/1.1 403"), "{req}: {status}");
        }
    }
}
