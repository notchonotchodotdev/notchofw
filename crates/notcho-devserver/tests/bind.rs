//! Picking the port (T-1101): the one asked for, or another when it is taken.

use std::io::{self, ErrorKind};
use std::net::TcpListener;

use notcho_devserver::bind::{bind_loopback, first_free};

fn any_port() -> io::Result<TcpListener> {
    TcpListener::bind("127.0.0.1:0")
}

#[test]
fn the_preferred_port_is_used_when_free() {
    let mut tried = Vec::new();
    first_free(5173, &mut |port| {
        tried.push(port);
        any_port()
    })
    .unwrap();
    assert_eq!(tried, [5173]);
}

#[test]
fn a_port_in_use_falls_back_to_any_free_one() {
    let mut tried = Vec::new();
    first_free(5173, &mut |port| {
        tried.push(port);
        if port == 5173 {
            Err(io::Error::from(ErrorKind::AddrInUse))
        } else {
            any_port()
        }
    })
    .unwrap();
    assert_eq!(tried, [5173, 0]);
}

#[test]
fn other_bind_errors_are_reported() {
    let mut tried = Vec::new();
    let bound = first_free(5173, &mut |port| {
        tried.push(port);
        Err(io::Error::from(ErrorKind::PermissionDenied))
    });
    assert_eq!(bound.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(tried, [5173]);
}

#[test]
fn a_taken_loopback_port_is_swapped_for_a_free_one() {
    let taken = any_port().unwrap();
    let port = taken.local_addr().unwrap().port();
    let listener = bind_loopback(port).unwrap();
    let address = listener.local_addr().unwrap();
    assert!(address.ip().is_loopback());
    assert_ne!(address.port(), port);
}

#[test]
fn the_server_listens_on_the_loopback_address_only() {
    let listener = bind_loopback(0).unwrap();
    let address = listener.local_addr().unwrap();
    assert_eq!(
        address.ip(),
        std::net::Ipv4Addr::LOCALHOST,
        "not 0.0.0.0 or another interface"
    );
}
