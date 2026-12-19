//! Loopback forwarder for the bubblewrap boundary (PLAN-686). `--unshare-all` gives the client
//! its own empty loopback, so the CONNECT proxy and the local credential service (TCP ports on
//! the host's loopback) are unreachable. Instead of `--share-net` (every host loopback service
//! would be reachable), the supervisor relays each allowed port to a Unix socket in the
//! bind-mounted run dir ([`serve_relay`]) and, inside the namespace, [`run_forwarder`] listens
//! on `127.0.0.1:<port>` and relays to that socket before starting the client. Only the ports of
//! the plan are forwarded: the same set the Seatbelt profile opens.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

/// A stream that can be split in two halves and shut down.
trait Duplex: Read + Write + Send + Sized + 'static {
    fn dup(&self) -> io::Result<Self>;
    fn close(&self);
}

impl Duplex for TcpStream {
    fn dup(&self) -> io::Result<Self> {
        self.try_clone()
    }
    fn close(&self) {
        let _ = self.shutdown(Shutdown::Both);
    }
}

impl Duplex for UnixStream {
    fn dup(&self) -> io::Result<Self> {
        self.try_clone()
    }
    fn close(&self) {
        let _ = self.shutdown(Shutdown::Both);
    }
}

/// Copy both ways until either side closes.
fn relay<A: Duplex, B: Duplex>(a: A, b: B) -> io::Result<()> {
    let (mut a_in, mut b_out) = (a.dup()?, b.dup()?);
    let (mut b_in, mut a_out) = (b, a);
    let up = thread::spawn(move || {
        let _ = io::copy(&mut a_in, &mut b_out);
        b_out.close();
    });
    let _ = io::copy(&mut b_in, &mut a_out);
    a_out.close();
    let _ = up.join();
    Ok(())
}

/// Supervisor side: listen on the Unix socket `sock` (mode 0600, replaced when stale) and relay
/// every connection to `127.0.0.1:port`. Returns once bound; the accept loop runs on a thread.
pub fn serve_relay(port: u16, sock: &Path) -> io::Result<()> {
    let _ = std::fs::remove_file(sock);
    let listener = UnixListener::bind(sock)?;
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            thread::spawn(move || {
                if let Ok(tcp) = TcpStream::connect(("127.0.0.1", port)) {
                    let _ = relay(conn, tcp);
                }
            });
        }
    });
    Ok(())
}

/// Sandbox side: accept on `listener` (a loopback port) and relay each connection to `sock`.
fn forward_listener(listener: TcpListener, sock: PathBuf) {
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let sock = sock.clone();
            thread::spawn(move || {
                if let Ok(unix) = UnixStream::connect(sock) {
                    let _ = relay(conn, unix);
                }
            });
        }
    });
}

/// `port=socket` of `--fwd`.
pub fn parse_fwd(s: &str) -> Result<(u16, PathBuf), String> {
    let (port, sock) = s.split_once('=').ok_or_else(|| format!("--fwd {s:?}: expected <port>=<socket>"))?;
    let port = port.parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(|| format!("--fwd {s:?}: bad port"))?;
    Ok((port, PathBuf::from(sock)))
}

/// `cdamux worker sandbox-fwd --fwd <port>=<socket>… -- <argv>`: inside the sandbox, listen on
/// each loopback port, then run `argv` and return its exit code. Fails closed: when a port
/// cannot be bound, the client is not started.
pub fn run_forwarder(fwd: &[String], argv: &[String]) -> Result<i32, String> {
    let (prog, args) = argv.split_first().ok_or("sandbox-fwd needs a command")?;
    let maps = fwd.iter().map(|f| parse_fwd(f)).collect::<Result<Vec<_>, _>>()?;
    for (port, sock) in maps {
        let l = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("forwarder: 127.0.0.1:{port}: {e}"))?;
        forward_listener(l, sock);
    }
    let status = Command::new(prog).args(args).status().map_err(|e| format!("{prog}: {e}"))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loopback_connection_round_trips_through_the_unix_socket() {
        // An echo server stands for the proxy on the host's loopback.
        let echo = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = echo.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut c in echo.incoming().flatten() {
                let mut buf = [0u8; 4];
                if c.read_exact(&mut buf).is_ok() {
                    let _ = c.write_all(&buf);
                }
            }
        });
        let dir = tempfile::Builder::new().prefix("fwd").tempdir_in("/tmp").unwrap();
        let sock = dir.path().join("p.sock");
        serve_relay(port, &sock).unwrap();
        let inside = TcpListener::bind("127.0.0.1:0").unwrap();
        let inside_port = inside.local_addr().unwrap().port();
        forward_listener(inside, sock);
        let mut c = TcpStream::connect(("127.0.0.1", inside_port)).unwrap();
        c.write_all(b"ping").unwrap();
        let mut got = [0u8; 4];
        c.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
    }

    #[test]
    fn fwd_args_parse_and_a_busy_port_fails_closed() {
        assert_eq!(parse_fwd("4242=/r/f/4242.sock"), Ok((4242, PathBuf::from("/r/f/4242.sock"))));
        assert!(parse_fwd("4242").is_err() && parse_fwd("0=/s").is_err() && parse_fwd("x=/s").is_err());
        let busy = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = busy.local_addr().unwrap().port();
        let err = run_forwarder(&[format!("{port}=/nope.sock")], &["true".into()]).unwrap_err();
        assert!(err.contains("forwarder"), "{err}");
    }
}
