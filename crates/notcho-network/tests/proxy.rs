//! Proxy settings are ignored (spec §13.3): a proxy would resolve names itself, past the filtering
//! resolver. Its own test binary, so setting the proxy variables races no other thread.
#![cfg(not(loom))]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use notcho_core::network::{HttpClient, HttpRequest, MemoryResolver};
use notcho_network::ReqwestClient;
use url::Url;

const PATIENCE: Duration = Duration::from_secs(60);

#[test]
fn proxy_settings_in_the_environment_are_ignored() {
    // A proxy that never accepts: a request routed through it would time out instead of arriving.
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    proxy.set_nonblocking(true).unwrap();
    // SAFETY: this binary has one test, and no other thread runs before the variables are set.
    unsafe {
        for name in [
            "HTTP_PROXY",
            "http_proxy",
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
        ] {
            std::env::set_var(name, &proxy_url);
        }
        for name in ["NO_PROXY", "no_proxy"] {
            std::env::remove_var(name);
        }
    }

    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    thread::spawn(move || {
        let (stream, _) = server.accept().unwrap();
        let mut line = String::new();
        let mut reader = BufReader::new(&stream);
        while reader.read_line(&mut line).unwrap() > 0 && !line.ends_with("\r\n\r\n") {}
        (&stream)
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\ndirect")
            .unwrap();
    });

    let client = ReqwestClient::new(Arc::new(
        MemoryResolver::default().with("proxy.test", &["127.0.0.1"]),
    ))
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let request = HttpRequest {
        method: "GET".into(),
        url: Url::parse(&format!("http://proxy.test:{port}/")).unwrap(),
        headers: Vec::new(),
        body: Vec::new(),
        timeout: PATIENCE,
        max_body: notcho_core::network::MAX_BODY,
    };
    let _in_flight = client.send(request, Box::new(move |r| tx.send(r).unwrap()));
    let response = rx.recv_timeout(PATIENCE).unwrap().unwrap();

    assert_eq!(response.body, b"direct", "the server was reached directly");
    assert!(proxy.accept().is_err(), "nothing connected to the proxy");
}
