//! Which addresses plugins may reach (spec §13.3), and the resolver that enforces it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use super::{ResolveError, Resolver};

/// Resolves only `localhost`, to the loopback addresses, without asking DNS: the resolver of the
/// client that carries developer-mode requests (spec §13.3).
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalhostResolver;

impl Resolver for LocalhostResolver {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ResolveError> {
        if host == "localhost" {
            return Ok(vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]);
        }
        Err(ResolveError::Failed(format!(
            "only `localhost` resolves in developer mode, not `{host}`"
        )))
    }
}

/// Azure's metadata and DNS endpoint: a public address only reachable from inside Azure.
const AZURE_WIRESERVER: Ipv4Addr = Ipv4Addr::new(168, 63, 129, 16);

/// Whether a plugin may connect to `address`: not loopback, private, link-local, CGNAT,
/// multicast, reserved, unspecified or a cloud-metadata endpoint, in any IPv6 spelling of IPv4.
#[must_use]
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => embedded_v4(v6).map_or_else(|| is_public_v6(v6), is_public_v4),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    let this_network = a == 0;
    let cgnat = a == 100 && b & 0xc0 == 64;
    // 192.0.0.0/24 holds protocol assignments, among them Oracle Cloud's metadata at .192.
    let ietf_assignments = a == 192 && b == 0 && c == 0;
    // 240/4 is reserved and 255.255.255.255 broadcast.
    let reserved = a >= 240;
    !(this_network
        || address.is_loopback()
        || address.is_private()
        || address.is_link_local()
        || cgnat
        || ietf_assignments
        || address.is_multicast()
        || reserved
        || address == AZURE_WIRESERVER)
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let site_local = address.segments()[0] & 0xffc0 == 0xfec0;
    // NAT64's local-use prefix (RFC 8215), which a gateway on this network translates.
    let local_nat64 = address.segments()[..3] == [0x64, 0xff9b, 1];
    !(address.is_unique_local()
        || address.is_unicast_link_local()
        || site_local
        || local_nat64
        || address.is_multicast())
}

/// The IPv4 address an IPv6 one stands for: IPv4-mapped (`::ffff:a.b.c.d`), IPv4-compatible
/// (`::a.b.c.d`, which covers `::` and `::1`) and NAT64 (`64:ff9b::a.b.c.d`), which a local
/// gateway translates.
fn embedded_v4(address: Ipv6Addr) -> Option<Ipv4Addr> {
    let [s0, s1, s2, s3, s4, s5, s6, s7] = address.segments();
    if [s0, s1, s2, s3, s4, s5] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let ([a, b], [c, d]) = (s6.to_be_bytes(), s7.to_be_bytes());
        return Some(Ipv4Addr::new(a, b, c, d));
    }
    address.to_ipv4()
}

/// A [`Resolver`] that refuses a host if any of its addresses isn't [`is_public`]. A host with
/// one public and one private address is refused, since either could be the one connected to.
/// Every connection resolves afresh, so a name that rebinds to a refused address between
/// requests is caught on the next one.
#[derive(Debug, Clone)]
pub struct FilteringResolver<R>(R);

impl<R> FilteringResolver<R> {
    pub const fn new(inner: R) -> Self {
        Self(inner)
    }
}

impl<R: Resolver> Resolver for FilteringResolver<R> {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ResolveError> {
        let addresses = self.0.resolve(host)?;
        if addresses.is_empty() {
            return Err(ResolveError::Failed(format!("`{host}` has no addresses")));
        }
        if let Some(&address) = addresses.iter().find(|a| !is_public(**a)) {
            return Err(ResolveError::Blocked {
                host: host.to_owned(),
                address,
            });
        }
        Ok(addresses)
    }
}
