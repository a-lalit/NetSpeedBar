//! Spike: non-blocking TCP connect latency probe.
//! Proves a host:port ping can run on the UI thread with a hard ~250 ms cap
//! instead of blocking for the full TCP timeout.

#![allow(clippy::all)]

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};
use windows::Win32::Networking::WinSock::{
    AF_INET, FD_SET, FIONBIO, INVALID_SOCKET, IPPROTO_TCP, SO_ERROR, SOCK_STREAM, SOCKADDR,
    SOCKADDR_IN, SOL_SOCKET, TIMEVAL, WSACleanup, WSADATA, WSAEWOULDBLOCK, WSAGetLastError,
    WSAStartup, closesocket, connect, getsockopt, ioctlsocket, select, socket,
};
use windows::core::PSTR;

fn probe(ip: Ipv4Addr, port: u16, timeout: Duration) -> Result<Duration, String> {
    unsafe {
        let mut wsa = WSADATA::default();
        if WSAStartup(0x0202, &mut wsa) != 0 {
            return Err("WSAStartup failed".into());
        }

        let s = match socket(i32::from(AF_INET.0), SOCK_STREAM, IPPROTO_TCP.0) {
            Ok(s) => s,
            Err(e) => {
                WSACleanup();
                return Err(format!("socket: {e}"));
            }
        };
        if s == INVALID_SOCKET {
            WSACleanup();
            return Err("INVALID_SOCKET".into());
        }

        let mut nb = 1u32;
        ioctlsocket(s, FIONBIO, &mut nb);

        let mut addr = SOCKADDR_IN::default();
        addr.sin_family = AF_INET;
        addr.sin_port = port.to_be();
        addr.sin_addr.S_un.S_addr = u32::from_ne_bytes(ip.octets());

        let start = Instant::now();
        let rc = connect(
            s,
            std::ptr::from_ref::<SOCKADDR_IN>(&addr).cast::<SOCKADDR>(),
            std::mem::size_of::<SOCKADDR_IN>() as i32,
        );

        if rc == 0 {
            closesocket(s);
            WSACleanup();
            return Ok(start.elapsed());
        }

        let err = WSAGetLastError();
        if err != WSAEWOULDBLOCK {
            closesocket(s);
            WSACleanup();
            return Err(format!("connect failed: WSA {}", err.0));
        }

        // Wait for writability (connect completion) with hard timeout
        let mut wfds = FD_SET::default();
        wfds.fd_array[0] = s;
        wfds.fd_count = 1;
        let tv = TIMEVAL {
            tv_sec: timeout.as_secs() as i32,
            tv_usec: (timeout.subsec_micros()) as i32,
        };
        let sel = select(0, None, Some(&mut wfds), None, Some(&tv));
        let elapsed = start.elapsed();

        if sel <= 0 {
            closesocket(s);
            WSACleanup();
            return Err(format!("timeout after {} ms", elapsed.as_millis()));
        }

        // SO_ERROR == 0 means connected
        let mut soerr: i32 = -1;
        let mut len = std::mem::size_of::<i32>() as i32;
        let gr = getsockopt(
            s,
            SOL_SOCKET,
            SO_ERROR,
            PSTR(std::ptr::from_mut::<i32>(&mut soerr).cast::<u8>()),
            &mut len,
        );
        closesocket(s);
        WSACleanup();

        if gr != 0 {
            return Err("getsockopt failed".into());
        }
        if soerr != 0 {
            return Err(format!("SO_ERROR {soerr}"));
        }
        Ok(elapsed)
    }
}

fn main() {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "1.1.1.1:443".to_string());
    let (ip_s, port_s) = target.rsplit_once(':').expect("host:port required");
    let ip: Ipv4Addr = ip_s.parse().expect("valid IPv4");
    let port: u16 = port_s.parse().expect("valid port");

    // Warmup + 5 timed probes
    let _ = probe(ip, port, Duration::from_millis(500));
    for i in 0..5 {
        match probe(ip, port, Duration::from_millis(500)) {
            Ok(d) => println!("probe {i}: {} ms", d.as_secs_f64() * 1000.0),
            Err(e) => println!("probe {i}: FAIL {e}"),
        }
    }
    println!("SPIKE DONE");
}
