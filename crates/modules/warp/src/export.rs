//! Ready-to-import client configs for a chosen WARP endpoint.
//!
//! Every format is copied from its upstream writer: the `.conf` from wgcf's
//! profile template, the AmneziaWG keys from warpscout and Amnezia's docs, and
//! the mihomo proxy from mihomo's own config docs. A wg-quick `.conf` has no
//! key for WARP's three `reserved` client-id bytes, so they appear only in the
//! mihomo entry.
//!
//! usque is deliberately absent: its `config.json` describes a MASQUE device
//! (ECDSA private key, `endpoint_pub_key`, `id`, `access_token`), none of which
//! a WireGuard [`Identity`] carries, so no honest usque config can be rendered
//! from one.

use std::fmt::Write;
use std::net::SocketAddr;

use cftool_core::error::ScanError;

use crate::identity::Identity;

/// WARP's tunnel address. The registration response carries it, but [`Identity`]
/// stores only the key material, so the fixed address WARP hands a new device is
/// used, the same fallback warpscout keeps.
const WARP_ADDRESS_V4: &str = "172.16.0.2";

/// warpscout's fallback v6 tunnel address; wgcf reads the real one from the
/// registration response, which [`Identity`] does not store.
const WARP_ADDRESS_V6: &str = "2606:4700:110:8d87:b0ba:4148:5a61:4873";

/// Resolvers from wgcf's profile template.
const WARP_DNS: &str = "1.1.1.1, 1.0.0.1, 2606:4700:4700::1111, 2606:4700:4700::1001";

/// warpscout's `PersistentKeepalive` for WARP.
const WARP_KEEPALIVE: u16 = 25;

/// warpscout's default AmneziaWG `I1`: a DNS query for icloud.com.
const AWG_I1_DEFAULT: &str = "<r 2><b 0x858000010001000000000669636c6f756403636f6d0000010001c00c000100010000105a00044d583737>";

/// A WARP identity bound to a chosen endpoint: the input to every exporter.
#[derive(Clone, Debug)]
pub struct ExportRequest<'a> {
    pub identity: &'a Identity,
    pub endpoint: SocketAddr,
    pub mtu: u16,
    /// AmneziaWG junk parameters; `None` means a plain WireGuard config.
    pub awg: Option<AwgParams>,
}

/// AmneziaWG obfuscation parameters; [`AwgParams::DEFAULT`] are the verified
/// upstream defaults.
///
/// `S*`/`H*` follow Amnezia's docs: a zero `S` and an `H` at its own index
/// (1-4) both mean "disabled", i.e. plain WireGuard behaviour for that packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwgParams {
    pub jc: u32,
    pub jmin: u32,
    pub jmax: u32,
    pub s1: u32,
    pub s2: u32,
    pub s3: u32,
    pub s4: u32,
    pub h1: u64,
    pub h2: u64,
    pub h3: u64,
    pub h4: u64,
    /// CPS signatures; an empty string omits that `I` line.
    pub i1: &'static str,
    pub i2: &'static str,
    pub i3: &'static str,
    pub i4: &'static str,
    pub i5: &'static str,
}

impl AwgParams {
    pub const DEFAULT: Self = Self {
        jc: 6,
        jmin: 10,
        jmax: 50,
        s1: 0,
        s2: 0,
        s3: 0,
        s4: 0,
        h1: 1,
        h2: 2,
        h3: 3,
        h4: 4,
        i1: AWG_I1_DEFAULT,
        i2: "",
        i3: "",
        i4: "",
        i5: "",
    };
}

/// A client config format. The names are the accepted CLI spellings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFormat {
    WireGuard,
    AmneziaWG,
    Mihomo,
}

impl ConfigFormat {
    /// Accepted option names, in order.
    pub const NAMES: &'static [&'static str] = &["wg", "awg", "mihomo"];

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "wg" => Some(Self::WireGuard),
            "awg" => Some(Self::AmneziaWG),
            "mihomo" => Some(Self::Mihomo),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::WireGuard => "wg",
            Self::AmneziaWG => "awg",
            Self::Mihomo => "mihomo",
        }
    }
}

/// Renders `req` in `format`.
pub fn render(format: ConfigFormat, req: &ExportRequest<'_>) -> Result<String, ScanError> {
    match format {
        ConfigFormat::WireGuard => Ok(render_conf(req, None)),
        ConfigFormat::AmneziaWG => Ok(render_conf(
            req,
            Some(req.awg.unwrap_or(AwgParams::DEFAULT)),
        )),
        ConfigFormat::Mihomo => Ok(render_mihomo(req)),
    }
}

/// Mirrors wgcf's `profileTemplate`: interface keys first, then the peer, with
/// `AllowedIPs` ahead of `Endpoint`.
fn render_conf(req: &ExportRequest<'_>, awg: Option<AwgParams>) -> String {
    let mut out = String::new();
    out.push_str("[Interface]\n");
    let _ = writeln!(out, "PrivateKey = {}", req.identity.private_key);
    let _ = writeln!(out, "Address = {WARP_ADDRESS_V4}/32, {WARP_ADDRESS_V6}/128");
    let _ = writeln!(out, "DNS = {WARP_DNS}");
    let _ = writeln!(out, "MTU = {}", req.mtu);
    if let Some(p) = awg {
        let _ = writeln!(out, "Jc = {}", p.jc);
        let _ = writeln!(out, "Jmin = {}", p.jmin);
        let _ = writeln!(out, "Jmax = {}", p.jmax);
        let _ = writeln!(out, "S1 = {}", p.s1);
        let _ = writeln!(out, "S2 = {}", p.s2);
        let _ = writeln!(out, "S3 = {}", p.s3);
        let _ = writeln!(out, "S4 = {}", p.s4);
        let _ = writeln!(out, "H1 = {}", p.h1);
        let _ = writeln!(out, "H2 = {}", p.h2);
        let _ = writeln!(out, "H3 = {}", p.h3);
        let _ = writeln!(out, "H4 = {}", p.h4);
        for (key, value) in [
            ("I1", p.i1),
            ("I2", p.i2),
            ("I3", p.i3),
            ("I4", p.i4),
            ("I5", p.i5),
        ] {
            if !value.is_empty() {
                let _ = writeln!(out, "{key} = {value}");
            }
        }
    }
    out.push_str("\n[Peer]\n");
    let _ = writeln!(out, "PublicKey = {}", req.identity.peer_public_key);
    out.push_str("AllowedIPs = 0.0.0.0/0, ::/0\n");
    let _ = writeln!(out, "Endpoint = {}", req.endpoint);
    let _ = writeln!(out, "PersistentKeepalive = {WARP_KEEPALIVE}");
    out
}

/// Mirrors mihomo's WireGuard proxy: one `peers:` entry carrying the peer and
/// its `reserved` bytes.
fn render_mihomo(req: &ExportRequest<'_>) -> String {
    let mut out = String::new();
    out.push_str("proxies:\n");
    let name = if req.awg.is_some() {
        "AWG WARP"
    } else {
        "WG WARP"
    };
    let _ = writeln!(out, "  - name: \"{name}\"");
    out.push_str("    type: wireguard\n");
    let _ = writeln!(out, "    private-key: {}", req.identity.private_key);
    let _ = writeln!(out, "    ip: {WARP_ADDRESS_V4}");
    let _ = writeln!(out, "    ipv6: {WARP_ADDRESS_V6}");
    out.push_str("    peers:\n");
    let _ = writeln!(out, "      - server: {}", req.endpoint.ip());
    let _ = writeln!(out, "        port: {}", req.endpoint.port());
    let _ = writeln!(out, "        public-key: {}", req.identity.peer_public_key);
    out.push_str("        allowed-ips: ['0.0.0.0/0']\n");
    let [r0, r1, r2] = req.identity.reserved;
    let _ = writeln!(out, "        reserved: [{r0}, {r1}, {r2}]");
    let _ = writeln!(out, "        persistent-keepalive: {WARP_KEEPALIVE}");
    let _ = writeln!(out, "    mtu: {}", req.mtu);
    out.push_str("    udp: true\n");
    out.push_str("    remote-dns-resolve: true\n");
    out.push_str(
        "    dns: ['1.1.1.1', '1.0.0.1', '2606:4700:4700::1111', '2606:4700:4700::1001']\n",
    );
    if let Some(p) = req.awg {
        out.push_str("    amnezia-wg-option:\n");
        for (key, value) in [
            ("jc", p.jc.to_string()),
            ("jmin", p.jmin.to_string()),
            ("jmax", p.jmax.to_string()),
            ("s1", p.s1.to_string()),
            ("s2", p.s2.to_string()),
            ("s3", p.s3.to_string()),
            ("s4", p.s4.to_string()),
            ("h1", p.h1.to_string()),
            ("h2", p.h2.to_string()),
            ("h3", p.h3.to_string()),
            ("h4", p.h4.to_string()),
        ] {
            let _ = writeln!(out, "      {key}: {value}");
        }
        for (key, value) in [
            ("i1", p.i1),
            ("i2", p.i2),
            ("i3", p.i3),
            ("i4", p.i4),
            ("i5", p.i5),
        ] {
            if !value.is_empty() {
                let _ = writeln!(out, "      {key}: {value}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    fn identity() -> Identity {
        Identity {
            private_key: STANDARD.encode([7u8; 32]),
            peer_public_key: STANDARD.encode([9u8; 32]),
            endpoint: "162.159.192.1:2408".to_string(),
            reserved: [1, 2, 3],
        }
    }

    fn request(identity: &Identity, awg: Option<AwgParams>) -> ExportRequest<'_> {
        ExportRequest {
            identity,
            endpoint: "188.114.96.5:2408".parse().unwrap(),
            mtu: 1280,
            awg,
        }
    }

    #[test]
    fn wireguard_conf_matches_wgcf_template() {
        let id = identity();
        let text = render(ConfigFormat::WireGuard, &request(&id, None)).unwrap();

        assert_eq!(
            text,
            format!(
                "[Interface]\n\
                 PrivateKey = {}\n\
                 Address = 172.16.0.2/32, 2606:4700:110:8d87:b0ba:4148:5a61:4873/128\n\
                 DNS = 1.1.1.1, 1.0.0.1, 2606:4700:4700::1111, 2606:4700:4700::1001\n\
                 MTU = 1280\n\
                 \n[Peer]\n\
                 PublicKey = {}\n\
                 AllowedIPs = 0.0.0.0/0, ::/0\n\
                 Endpoint = 188.114.96.5:2408\n\
                 PersistentKeepalive = 25\n",
                id.private_key, id.peer_public_key
            )
        );
    }

    #[test]
    fn amneziawg_conf_carries_every_junk_key_with_defaults() {
        let id = identity();
        let text = render(ConfigFormat::AmneziaWG, &request(&id, None)).unwrap();

        for line in [
            "Jc = 6",
            "Jmin = 10",
            "Jmax = 50",
            "S1 = 0",
            "S2 = 0",
            "S3 = 0",
            "S4 = 0",
            "H1 = 1",
            "H2 = 2",
            "H3 = 3",
            "H4 = 4",
        ] {
            assert!(
                text.contains(&format!("{line}\n")),
                "missing `{line}` in:\n{text}"
            );
        }
        assert!(text.contains(&format!("I1 = {AWG_I1_DEFAULT}\n")));
        assert!(
            !text.contains("I2 ="),
            "an empty CPS signature must be omitted"
        );
        assert!(text.contains(&format!("PrivateKey = {}", id.private_key)));
        assert!(text.contains(&format!("PublicKey = {}", id.peer_public_key)));
        assert!(text.contains("Endpoint = 188.114.96.5:2408"));
    }

    #[test]
    fn amneziawg_conf_honours_custom_params() {
        let id = identity();
        let awg = AwgParams {
            jc: 7,
            s4: 16,
            i5: "<b 0x0102><r 8>",
            ..AwgParams::DEFAULT
        };
        let text = render(ConfigFormat::AmneziaWG, &request(&id, Some(awg))).unwrap();

        assert!(text.contains("Jc = 7\n"));
        assert!(text.contains("S4 = 16\n"));
        assert!(text.contains("I5 = <b 0x0102><r 8>\n"));
        assert!(text.contains("Jmin = 10\n"));
    }

    #[test]
    fn mihomo_proxy_lists_peer_and_reserved() {
        let id = identity();
        let text = render(ConfigFormat::Mihomo, &request(&id, None)).unwrap();

        assert!(text.starts_with("proxies:\n  - name: \"WG WARP\"\n    type: wireguard\n"));
        assert!(text.contains(&format!("    private-key: {}\n", id.private_key)));
        assert!(text.contains(&format!("        public-key: {}\n", id.peer_public_key)));
        assert!(text.contains("      - server: 188.114.96.5\n"));
        assert!(text.contains("        port: 2408\n"));
        assert!(text.contains("        reserved: [1, 2, 3]\n"));
        assert!(text.contains("    mtu: 1280\n"));
        assert!(text.contains("    udp: true\n"));
        assert!(!text.contains("amnezia-wg-option"));
    }

    #[test]
    fn mihomo_amneziawg_option_uses_the_same_defaults() {
        let id = identity();
        let text = render(
            ConfigFormat::Mihomo,
            &request(&id, Some(AwgParams::DEFAULT)),
        )
        .unwrap();

        assert!(text.contains("  - name: \"AWG WARP\"\n"));
        assert!(text.contains("    amnezia-wg-option:\n"));
        for line in [
            "      jc: 6",
            "      jmin: 10",
            "      jmax: 50",
            "      s1: 0",
            "      s4: 0",
            "      h1: 1",
            "      h4: 4",
        ] {
            assert!(
                text.contains(&format!("{line}\n")),
                "missing `{line}` in:\n{text}"
            );
        }
        assert!(text.contains(&format!("      i1: {AWG_I1_DEFAULT}\n")));
        assert!(!text.contains("      i2:"));
    }

    #[test]
    fn ipv6_endpoint_splits_host_and_port() {
        let id = identity();
        let mut req = request(&id, None);
        req.endpoint = "[2606:4700:d0::1]:2408".parse().unwrap();

        let conf = render(ConfigFormat::WireGuard, &req).unwrap();
        assert!(conf.contains("Endpoint = [2606:4700:d0::1]:2408\n"));

        let mihomo = render(ConfigFormat::Mihomo, &req).unwrap();
        assert!(mihomo.contains("      - server: 2606:4700:d0::1\n"));
        assert!(mihomo.contains("        port: 2408\n"));
    }

    #[test]
    fn format_names_round_trip_and_reject_unknown() {
        let all = [
            ConfigFormat::WireGuard,
            ConfigFormat::AmneziaWG,
            ConfigFormat::Mihomo,
        ];
        assert_eq!(ConfigFormat::NAMES.len(), all.len());
        for (format, name) in all.iter().zip(ConfigFormat::NAMES) {
            assert_eq!(format.name(), *name);
            assert_eq!(ConfigFormat::parse(name), Some(*format));
        }
        for unknown in ["usque", "WG", "", "wireguard", " awg"] {
            assert_eq!(
                ConfigFormat::parse(unknown),
                None,
                "`{unknown}` must be rejected"
            );
        }
    }
}
