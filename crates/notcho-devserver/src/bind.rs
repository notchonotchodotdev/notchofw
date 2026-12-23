//! Choosing the port to listen on.

use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, TcpListener};

/// Binds `preferred`, or, when something else holds it, any port the OS has free (port 0).
pub fn first_free(
    preferred: u16,
    bind: &mut dyn FnMut(u16) -> io::Result<TcpListener>,
) -> io::Result<TcpListener> {
    match bind(preferred) {
        Err(error) if error.kind() == ErrorKind::AddrInUse => bind(0),
        bound => bound,
    }
}

/// Listens on `127.0.0.1` only (spec §13.4), on `preferred` if it is free.
pub fn bind_loopback(preferred: u16) -> io::Result<TcpListener> {
    first_free(preferred, &mut |port| {
        TcpListener::bind((Ipv4Addr::LOCALHOST, port))
    })
}
