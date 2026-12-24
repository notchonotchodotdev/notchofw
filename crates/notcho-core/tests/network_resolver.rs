//! The filtering resolver (spec §13.3): after DNS resolution, loopback, private, link-local,
//! CGNAT, multicast and cloud-metadata addresses are refused, whichever way they are written.

use std::net::IpAddr;

use notcho_core::network::{
    FilteringResolver, LocalhostResolver, MemoryResolver, ResolveError, Resolver, is_public,
};

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn refused_ipv4_ranges() {
    for address in [
        "0.0.0.0",
        "0.1.2.3",
        "127.0.0.1",
        "127.255.255.254",
        "10.0.0.1",
        "10.255.255.255",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.0.1",
        "192.168.255.255",
        "169.254.0.1",
        "169.254.169.254",
        "100.64.0.1",
        "100.127.255.255",
        "100.100.100.200",
        "192.0.0.192",
        "168.63.129.16",
        "224.0.0.1",
        "239.255.255.255",
        "240.0.0.1",
        "255.255.255.255",
    ] {
        assert!(!is_public(ip(address)), "{address} should be refused");
    }
}

#[test]
fn public_ipv4_neighbours_of_refused_ranges() {
    for address in [
        "1.1.1.1",
        "8.8.8.8",
        "9.255.255.255",
        "11.0.0.0",
        "126.255.255.255",
        "128.0.0.0",
        "172.15.255.255",
        "172.32.0.0",
        "192.167.255.255",
        "192.169.0.0",
        "169.253.255.255",
        "169.255.0.0",
        "100.63.255.255",
        "100.128.0.0",
        "192.0.1.0",
        "191.255.255.255",
        "168.63.129.15",
        "168.63.129.17",
        "223.255.255.255",
    ] {
        assert!(is_public(ip(address)), "{address} should be allowed");
    }
}

#[test]
fn refused_ipv6_ranges() {
    for address in [
        "::",
        "::1",
        "fc00::1",
        "fd00:ec2::254",
        "fdff:ffff::1",
        "fe80::1",
        "febf:ffff::1",
        "fec0::1",
        "ff02::1",
        "ff0e::1",
        // NAT64's local-use prefix (RFC 8215): a gateway on this network translates it.
        "64:ff9b:1::1",
        "64:ff9b:1:ffff:ffff:ffff:ffff:ffff",
        "64:ff9b:1::101:101",
    ] {
        assert!(!is_public(ip(address)), "{address} should be refused");
    }
}

#[test]
fn ipv6_that_embeds_a_refused_ipv4_is_refused() {
    for address in [
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:169.254.169.254",
        "::127.0.0.1",
        "64:ff9b::10.0.0.1",
        "64:ff9b::169.254.169.254",
    ] {
        assert!(!is_public(ip(address)), "{address} should be refused");
    }
}

#[test]
fn public_ipv6_is_allowed() {
    for address in [
        "2606:4700:4700::1111",
        "2001:4860:4860::8888",
        "fbff:ffff::1",
        "fe00::1",
        "::ffff:1.1.1.1",
        "64:ff9b::1.1.1.1",
        "64:ff9c::a00:1",
        "64:ff9b:2::1",
        "65:ff9b:1::1",
        "64:ff9a:1::1",
    ] {
        assert!(is_public(ip(address)), "{address} should be allowed");
    }
}

#[test]
fn a_host_with_only_public_addresses_resolves() {
    let resolver = FilteringResolver::new(
        MemoryResolver::default().with("example.com", &["93.184.215.14", "2606:2800::1"]),
    );
    assert_eq!(
        resolver.resolve("example.com"),
        Ok(vec![ip("93.184.215.14"), ip("2606:2800::1")])
    );
}

#[test]
fn a_host_resolving_to_a_private_address_is_blocked() {
    let resolver =
        FilteringResolver::new(MemoryResolver::default().with("evil.example", &["10.0.0.7"]));
    assert_eq!(
        resolver.resolve("evil.example"),
        Err(ResolveError::Blocked {
            host: "evil.example".into(),
            address: ip("10.0.0.7"),
        })
    );
}

#[test]
fn a_host_resolving_to_both_a_public_and_a_private_address_is_blocked() {
    let resolver = FilteringResolver::new(
        MemoryResolver::default().with("mixed.example", &["1.1.1.1", "127.0.0.1"]),
    );
    assert_eq!(
        resolver.resolve("mixed.example"),
        Err(ResolveError::Blocked {
            host: "mixed.example".into(),
            address: ip("127.0.0.1"),
        })
    );
}

#[test]
fn dns_rebinding_between_requests_is_caught_on_the_next_resolution() {
    let dns = MemoryResolver::default().with("rebind.example", &["1.1.1.1"]);
    let resolver = FilteringResolver::new(dns.clone());
    assert_eq!(resolver.resolve("rebind.example"), Ok(vec![ip("1.1.1.1")]));

    dns.set("rebind.example", &["169.254.169.254"]);
    assert_eq!(
        resolver.resolve("rebind.example"),
        Err(ResolveError::Blocked {
            host: "rebind.example".into(),
            address: ip("169.254.169.254"),
        })
    );
}

#[test]
fn a_failed_lookup_passes_through() {
    let resolver = FilteringResolver::new(MemoryResolver::default());
    assert_eq!(
        resolver.resolve("nowhere.example"),
        Err(ResolveError::Failed(
            "`nowhere.example` did not resolve".into()
        ))
    );
}

#[test]
fn an_empty_answer_is_a_failure() {
    let resolver = FilteringResolver::new(MemoryResolver::default().with("empty.example", &[]));
    assert_eq!(
        resolver.resolve("empty.example"),
        Err(ResolveError::Failed(
            "`empty.example` has no addresses".into()
        ))
    );
}

#[test]
fn errors_explain_themselves() {
    let blocked = ResolveError::Blocked {
        host: "evil.example".into(),
        address: ip("10.0.0.7"),
    };
    assert_eq!(
        blocked.to_string(),
        "`evil.example` resolves to 10.0.0.7, which plugins may not reach (loopback, private, \
         link-local, CGNAT, multicast or cloud-metadata)"
    );
    let failed = ResolveError::Failed("`x.example` did not resolve".into());
    assert_eq!(failed.to_string(), "`x.example` did not resolve");
}

#[test]
fn the_localhost_resolver_knows_only_localhost() {
    assert_eq!(
        LocalhostResolver.resolve("localhost"),
        Ok(vec![ip("127.0.0.1"), ip("::1")])
    );
    assert_eq!(
        LocalhostResolver.resolve("api.example.com"),
        Err(ResolveError::Failed(
            "only `localhost` resolves in developer mode, not `api.example.com`".into()
        ))
    );
}
