//! Guarda SSRF (RE-7): quais URLs/IPs um agente pode alcançar.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

use crate::FetchError;

/// `true` se o IP não deve ser alcançável por um fetch disparado por agente: loopback, redes
/// privadas, link-local (inclui metadados de nuvem `169.254.169.254`), CGNAT, multicast,
/// reservados e documentação. Endereços IPv6 que embutem IPv4 (mapped/NAT64/6to4) são
/// avaliados pelo IPv4 embutido.
#[must_use]
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => forbidden_v4(v4),
        IpAddr::V6(v6) => forbidden_v6(v6),
    }
}

fn forbidden_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || (a == 100 && (64..=127).contains(&b)) // 100.64.0.0/10 CGNAT
        || (a == 192 && b == 0 && c == 0) // 192.0.0.0/24 IETF
        || (a == 198 && (b == 18 || b == 19)) // 198.18.0.0/15 benchmarking
        || a >= 240 // 240.0.0.0/4 reservado
        || a == 0 // 0.0.0.0/8 "esta rede"
}

fn forbidden_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = embedded_v4(ip) {
        return forbidden_v4(v4);
    }
    let seg = ip.segments();
    ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
        || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        || (seg[0] == 0x2001 && seg[1] == 0x0db8) // 2001:db8::/32 documentação
        || (seg[0] == 0x2001 && seg[1] == 0x0000) // 2001::/32 Teredo (IPv4 ofuscado: não dá para validar)
        || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0x0001) // 64:ff9b:1::/48 NAT64 local (RFC 8215)
}

/// IPv4 embutido em IPv6: `::ffff:a.b.c.d`, `::a.b.c.d`, `64:ff9b::/96` (NAT64) e `2002::/16` (6to4).
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let from =
        |hi: u16, lo: u16| Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }
    if s[..6] == [0, 0, 0, 0, 0, 0] && (s[6] != 0 || s[7] > 1) {
        return Some(from(s[6], s[7])); // ::a.b.c.d (compatível, obsoleto)
    }
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        return Some(from(s[6], s[7])); // NAT64
    }
    if s[0] == 0x2002 {
        return Some(from(s[1], s[2])); // 6to4
    }
    None
}

/// Valida esquema, credenciais e host literal. Nomes de domínio são validados **na resolução**
/// (veja `GuardedResolver`), porque só ali se conhece o IP real.
///
/// # Errors
///
/// [`FetchError::Blocked`] / [`FetchError::InvalidUrl`].
pub(crate) fn validate_url(url: &Url, allow_private_hosts: bool) -> Result<(), FetchError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(FetchError::Blocked(format!(
            "esquema não permitido: {}",
            url.scheme()
        )));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(FetchError::Blocked(
            "credenciais embutidas na URL".to_owned(),
        ));
    }
    let host = url
        .host()
        .ok_or_else(|| FetchError::InvalidUrl("URL sem host".to_owned()))?;
    if allow_private_hosts {
        return Ok(());
    }
    match host {
        Host::Ipv4(ip) if forbidden_v4(ip) => Err(blocked_ip(ip.into())),
        Host::Ipv6(ip) if forbidden_v6(ip) => Err(blocked_ip(ip.into())),
        Host::Domain(name) if is_local_name(name) => Err(FetchError::Blocked(format!(
            "host local não permitido: {name}"
        ))),
        _ => Ok(()),
    }
}

fn blocked_ip(ip: IpAddr) -> FetchError {
    FetchError::Blocked(format!("endereço não permitido: {ip}"))
}

fn is_local_name(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name.ends_with(".local")
        || name.ends_with(".internal")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn forbids_internal_ranges() {
        for s in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.10",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "198.18.0.1",
            "240.0.0.1",
            "192.0.2.1",
            "::1",
            "::",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
            // IPv4 embutido em IPv6
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::7f00:1",
            "2002:7f00:1::1",
        ] {
            assert!(is_forbidden_ip(ip(s)), "{s} deveria ser bloqueado");
        }
    }

    #[test]
    fn allows_public_addresses() {
        for s in [
            "8.8.8.8",
            "1.1.1.1",
            "93.184.216.34",
            "172.32.0.1",
            "100.63.255.255",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_forbidden_ip(ip(s)), "{s} deveria ser permitido");
        }
    }

    /// Formas "IPv4 dentro de IPv6": o IPv4 embutido é que decide (ADR-013 R2).
    #[test]
    fn embedded_ipv4_in_ipv6_is_judged_by_the_embedded_address() {
        let blocked = [
            // IPv4-mapped (::ffff:0:0/96), em notação pontuada e hexadecimal
            "::ffff:10.0.0.1",
            "::ffff:192.168.1.1",
            "::ffff:172.16.0.1",
            "::ffff:100.64.0.1",
            "::ffff:0.0.0.0",
            "::ffff:7f00:1",
            "::ffff:a9fe:a9fe",
            // IPv4-compatible (obsoleto, ::/96)
            "::127.0.0.1",
            "::10.0.0.1",
            "::2",
            // NAT64 (64:ff9b::/96)
            "64:ff9b::a9fe:a9fe",
            "64:ff9b::a00:1",
            "64:ff9b::c0a8:101",
            "64:ff9b::7f00:1",
            // 6to4 (2002::/16): o IPv4 está nos bits 16..48
            "2002:a9fe:a9fe::",
            "2002:c0a8:101::1",
            "2002:a00:1::",
            "2002:7f00:1::",
            // prefixos que não permitem validar o IPv4 embutido: bloqueados por inteiro
            "64:ff9b:1::1",
            "64:ff9b:1:ffff::8.8.8.8",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
        ];
        for s in blocked {
            assert!(is_forbidden_ip(ip(s)), "{s} deveria ser bloqueado");
        }

        let allowed = [
            "::ffff:8.8.8.8",
            "::ffff:808:808",
            "::8.8.8.8",
            "64:ff9b::808:808",
            "2002:808:808::1",
            "2606:4700:4700::1111",
        ];
        for s in allowed {
            assert!(!is_forbidden_ip(ip(s)), "{s} deveria ser permitido");
        }
    }

    #[test]
    fn embedded_ipv4_rules_match_the_plain_ipv4_rules_for_every_forbidden_v4() {
        // Para cada v4 proibido, as três encapsulações precisam concordar com o v4 puro.
        for v4 in [
            Ipv4Addr::new(127, 0, 0, 1),
            Ipv4Addr::new(10, 255, 0, 1),
            Ipv4Addr::new(172, 20, 1, 1),
            Ipv4Addr::new(192, 168, 50, 5),
            Ipv4Addr::new(169, 254, 169, 254),
            Ipv4Addr::new(100, 100, 100, 200),
            Ipv4Addr::new(0, 0, 0, 0),
            Ipv4Addr::new(224, 0, 0, 251),
        ] {
            assert!(is_forbidden_ip(IpAddr::V4(v4)), "{v4} puro");
            let [a, b, c, d] = v4.octets();
            let (hi, lo) = (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
            let mapped = Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, hi, lo);
            let nat64 = Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, hi, lo);
            let six_to_four = Ipv6Addr::new(0x2002, hi, lo, 0, 0, 0, 0, 1);
            for wrapped in [mapped, nat64, six_to_four] {
                assert!(
                    is_forbidden_ip(IpAddr::V6(wrapped)),
                    "{wrapped} (de {v4}) deveria ser bloqueado"
                );
            }
        }
    }

    #[test]
    fn url_hosts_in_ipv6_embedded_and_obfuscated_ipv4_forms_are_blocked() {
        for bad in [
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:7f00:1]/",
            "http://[::ffff:169.254.169.254]/latest/meta-data",
            "http://[64:ff9b::7f00:1]/",
            "http://[64:ff9b::a9fe:a9fe]/",
            "http://[2002:7f00:1::]/",
            "http://[2002:a9fe:a9fe::]/",
            // o `url` normaliza as formas ofuscadas de IPv4 para o endereço real
            "http://0x7f.1/",
            "http://0177.0.0.1/",
            "http://127.1/",
            "http://0x7f000001/",
            "http://017700000001/",
            "http://0.0.0.0/",
        ] {
            assert!(check(bad, false).is_err(), "{bad} deveria ser bloqueado");
        }
        assert!(check("http://[::ffff:8.8.8.8]/", false).is_ok());
    }

    fn check(url: &str, allow_private: bool) -> Result<(), FetchError> {
        validate_url(&Url::parse(url).unwrap(), allow_private)
    }

    #[test]
    fn validates_scheme_host_and_credentials() {
        assert!(check("https://example.com/a", false).is_ok());
        assert!(check("http://8.8.8.8/", false).is_ok());
        for bad in [
            "file:///etc/passwd",
            "ftp://example.com/",
            "gopher://x/",
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://169.254.169.254/latest/meta-data",
            "http://localhost/",
            "http://LOCALHOST./",
            "http://api.localhost/",
            "http://db.internal/",
            "http://user:pw@example.com/",
            "http://2130706433/", // 127.0.0.1 em decimal
        ] {
            assert!(check(bad, false).is_err(), "{bad} deveria ser bloqueado");
        }
    }

    #[test]
    fn allow_private_opens_hosts_but_never_schemes() {
        assert!(check("http://127.0.0.1:8080/", true).is_ok());
        assert!(check("file:///etc/passwd", true).is_err());
        assert!(check("http://u:p@127.0.0.1/", true).is_err());
    }
}
