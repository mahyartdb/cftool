use std::collections::HashSet;

use cftool_core::error::ScanError;
use cftool_core::options::{ModuleOptions, OptionValue};
use cftool_core::target::TargetPlan;

use cftool_warp::{
    API_VERSION, PORTS_PRIMARY, WarpError, build_plan, decode_key, default_plan_for_test,
    derive_wire_index, lcg_walk24, parse_wgcf, registration_hint, registration_rejected,
};

fn opts(pairs: &[(&str, OptionValue)]) -> ModuleOptions {
    let mut o = ModuleOptions::default();
    for (k, v) in pairs {
        o.set(*k, v.clone());
    }
    o
}

#[test]
fn t1_lcg_full_period() {
    let bytes = lcg_walk24(0x1234);
    assert_eq!(bytes.len(), 256, "lcg_walk24 must emit one byte per index");
    let unique: HashSet<u8> = bytes.iter().copied().collect();
    assert_eq!(
        unique.len(),
        256,
        "lcg_walk24 must be a full-period permutation"
    );
    for b in 0u8..=255 {
        assert!(unique.contains(&b), "missing byte value {b}");
    }
}

#[test]
fn t2_custom_cidr_rules() {
    for s in [
        "104.16.0.0/13",
        "188.114.96.0/21",
        "188.114.96.0/19",
        "162.159.192.0/16",
        "2606:4700:d0::/48",
    ] {
        let o = opts(&[("cidr", OptionValue::List(vec![s.to_string()]))]);
        match build_plan(&o) {
            Err(ScanError::AllowlistViolation(msg)) => {
                if s.contains(':') {
                    assert!(
                        msg.contains("IPv6") || msg.contains("v1"),
                        "IPv6 rejection message must explain that custom v6 input is not supported: {msg}"
                    );
                }
            }
            Err(other) => panic!("expected AllowlistViolation for {s}, got {other:?}"),
            Ok(_) => panic!("expected rejection for custom cidr {s}"),
        }
    }

    #[cfg(feature = "mock")]
    {
        for s in ["188.114.96.0/22", "162.159.192.0/24"] {
            let o = opts(&[("cidr", OptionValue::List(vec![s.to_string()]))]);
            assert!(
                build_plan(&o).is_ok(),
                "cidr {s} is inside the WARP pools and at least /20"
            );
        }
    }
}

/// A custom CIDR is the exact target set. `sample-per-subnet` is documented
/// per /24, so a range narrower than /24 must be scanned whole: with the
/// default 8, a /28 used to keep only the first 8 in-range LCG hits and
/// silently skip the other 8 addresses.
#[cfg(feature = "mock")]
#[test]
fn t2_custom_cidr_narrower_than_24_is_scanned_whole() {
    let o = opts(&[(
        "cidr",
        OptionValue::List(vec!["162.159.192.0/28".to_string()]),
    )]);
    let plan = build_plan(&o).expect("a /28 inside a WARP pool builds");
    let addresses: HashSet<String> = plan.targets.iter().map(|t| t.addr.to_string()).collect();
    let mut expected = HashSet::new();
    for host in 0..16u8 {
        expected.insert(format!("162.159.192.{host}"));
    }
    assert_eq!(addresses, expected, "every address of the /28 is probed");
}

#[test]
fn t2_order_range_before_budget() {
    let o = opts(&[
        ("cidr", OptionValue::List(vec!["104.16.0.0/13".to_string()])),
        ("scan-timeout", OptionValue::Number(1.0)),
    ]);
    match build_plan(&o) {
        Err(ScanError::AllowlistViolation(_)) => {}
        Err(other) => panic!("range validation must precede budget validation, got {other:?}"),
        Ok(_) => panic!("expected an error"),
    }
}

#[test]
fn t3_default_plan_invariants() {
    let p: TargetPlan = default_plan_for_test();
    // Discovery default: 14 pools x 8 addresses x 54 ports, light noise (7 packets).
    assert_eq!(p.plan_endpoints, 112 * 54);
    assert_eq!(p.charged_packet_count, 112 * 54 * 7);
    assert!(
        p.stop_on_first_answer,
        "discovery stops at an address's first answer"
    );
    // Two target groups per address: 112 primary groups, then 112 extended.
    assert_eq!(p.targets.len(), 112 * 2);
    let primary = &p.targets[..112];
    let extended = &p.targets[112..];
    assert!(
        primary.iter().all(|t| t.ports == PORTS_PRIMARY),
        "every primary group is exactly the primary four, in order"
    );
    assert!(extended.iter().all(|t| t.ports.len() == 50));
    assert!(
        extended
            .iter()
            .all(|t| t.ports.iter().all(|p| !PORTS_PRIMARY.contains(p))),
        "no extended group repeats a primary port"
    );
    // Each address appears once in each group, in the same order.
    for (a, b) in primary.iter().zip(extended) {
        assert_eq!(a.addr, b.addr);
    }
}

/// Discovery must actually discover. The runner expands `targets` in order and
/// dispatches under a semaphore, so if each address lists all 54 ports the
/// first wave puts every port of the first ~9 addresses in flight before any
/// answer comes back, and `stop_on_first_answer` has nothing left to stop. The
/// plan therefore emits two target groups: the primary four for every address
/// first, then the extended ports. Expanded in runner order, all primaries come
/// before any extended port.
#[test]
fn t3_discovery_dispatches_every_primary_port_before_any_extended_one() {
    let p: TargetPlan = default_plan_for_test();
    let groups: Vec<bool> = p.targets.iter().map(|t| t.ports == PORTS_PRIMARY).collect();
    // A primary group after the first extended one would be a primary port the
    // runner dispatches late, which is the bug this guards against.
    let first_extended = groups
        .iter()
        .position(|primary| !primary)
        .expect("extended groups");
    assert!(
        groups[..first_extended].iter().all(|primary| *primary),
        "every group before the first extended one is primary"
    );
    assert!(
        groups[first_extended..].iter().all(|primary| !*primary),
        "no primary group follows an extended one"
    );
    assert!(p.stop_on_first_answer);
}

#[test]
fn t3_pinned_plan_is_single_port() {
    let o = opts(&[("port-mode", OptionValue::Text("pinned".to_string()))]);
    let p = build_plan(&o).expect("pinned plan builds");
    assert_eq!(p.plan_endpoints, 112);
    assert!(!p.stop_on_first_answer);
    assert!(p.targets.iter().all(|t| t.ports == vec![2408]));
}

#[test]
fn t3_port_pin_overrides_port_mode() {
    let o = opts(&[
        ("port-mode", OptionValue::Text("full".to_string())),
        ("port", OptionValue::Number(908.0)),
    ]);
    let p = build_plan(&o).expect("pinned-port plan builds");
    assert_eq!(p.plan_endpoints, 112);
    assert!(p.targets.iter().all(|t| t.ports == vec![908]));
}

#[test]
fn t3_sweep_open_keeps_probing_after_an_answer() {
    let o = opts(&[("sweep-ports", OptionValue::Text("open".to_string()))]);
    let p = build_plan(&o).expect("open-sweep plan builds");
    assert!(!p.stop_on_first_answer, "open reports every answering port");
}

#[test]
fn t3_full_default_rejected() {
    // Full over the whole /24s (3,584 addresses) breaches the packet ceiling
    // and the timeout floor; it is opt-in via sample-per-subnet 256.
    let o = opts(&[
        ("port-mode", OptionValue::Text("full".to_string())),
        ("noise", OptionValue::Text("off".to_string())),
        ("sample-per-subnet", OptionValue::Number(256.0)),
    ]);
    match build_plan(&o) {
        Err(ScanError::InvalidPlan(_)) => {}
        Err(other) => panic!("full over every /24 must be rejected as InvalidPlan, got {other:?}"),
        Ok(_) => panic!("full over every /24 breaches the packet ceiling and the timeout floor"),
    }
}

#[test]
fn t3_result_lane_bound() {
    let o = opts(&[
        ("port-mode", OptionValue::Text("full".to_string())),
        ("noise", OptionValue::Text("off".to_string())),
        ("sample-per-subnet", OptionValue::Number(100.0)),
        ("scan-timeout", OptionValue::Number(300.0)),
    ]);
    match build_plan(&o) {
        Err(ScanError::InvalidPlan(msg)) => {
            assert!(
                msg.contains("75600"),
                "message must name the 75600 endpoints: {msg}"
            );
            assert!(
                msg.contains("64512"),
                "message must name the 64512 limit: {msg}"
            );
        }
        Err(other) => panic!("expected InvalidPlan for the oversized endpoint set, got {other:?}"),
        Ok(_) => panic!("75600 endpoints exceed the 64512 limit"),
    }
}

#[test]
fn t6_registration_status_mapping() {
    match registration_rejected(404, API_VERSION) {
        ScanError::RegistrationRejected { status, .. } => assert_eq!(status, 404),
        other => panic!("expected RegistrationRejected, got {other:?}"),
    }
    assert!(registration_hint(404).contains("version"));
    assert!(registration_hint(403).contains("fingerprint"));
    let h429 = registration_hint(429);
    assert!(
        h429.contains("rate") || h429.contains("later"),
        "hint was: {h429}"
    );
}

const WGCF_OK: &str = "[Interface]
PrivateKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
Address = 172.16.0.2/32
DNS = 1.1.1.1
MTU = 1280

[Peer]
PublicKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
AllowedIPs = 0.0.0.0/0, ::/0
Endpoint = 162.159.192.1:2408
Reserved = 0,0,0
";

#[test]
fn t9_wgcf_parse() {
    let id = parse_wgcf(WGCF_OK).expect("a valid wgcf config must parse");
    assert_eq!(decode_key(&id.private_key), Some([0u8; 32]));
    assert_eq!(decode_key(&id.peer_public_key), Some([0u8; 32]));
    assert_eq!(id.endpoint, "162.159.192.1:2408");
    assert_eq!(id.reserved, [0u8, 0, 0]);

    let bad_key = "[Interface]
PrivateKey = not-base64!
Address = 172.16.0.2/32

[Peer]
PublicKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
Endpoint = 162.159.192.1:2408
Reserved = 0,0,0
";
    match parse_wgcf(bad_key) {
        Err(WarpError::Import { field, .. }) => {
            assert!(
                field.to_lowercase().contains("private"),
                "field must name the private key, got {field}"
            );
        }
        other => panic!("expected an Import error for the malformed private key, got {other:?}"),
    }

    let no_endpoint = "[Interface]
PrivateKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
Address = 172.16.0.2/32

[Peer]
PublicKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
Reserved = 0,0,0
";
    match parse_wgcf(no_endpoint) {
        Err(WarpError::Import { field, .. }) => {
            assert!(
                field.to_lowercase().contains("endpoint"),
                "field must name the endpoint, got {field}"
            );
        }
        other => panic!("expected an Import error for the missing endpoint, got {other:?}"),
    }
}

#[test]
fn t9_key_helpers() {
    assert_eq!(derive_wire_index(1), 257);
    assert_eq!(
        decode_key("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
        Some([0u8; 32])
    );
    assert_eq!(decode_key("!!!"), None);
}

/// The GUI builds its identity dialog purely from the declaration. That only
/// works if the dialog's confirm command is one the module actually runs, and
/// accepts the dialog's fields rather than some other argument.
#[test]
fn t9_dialog_confirm_command_matches_its_fields() {
    let dialog = &cftool_warp::IDENTITY_DIALOG;
    let commands: Vec<&str> = cftool_warp::SUBCOMMANDS
        .iter()
        .map(|spec| spec.name)
        .collect();
    assert!(
        commands.contains(&dialog.confirm_command),
        "dialog confirms with {:?}, but the module only declares {commands:?}",
        dialog.confirm_command
    );

    let args: Vec<&str> = cftool_warp::SUBCOMMANDS
        .iter()
        .find(|spec| spec.name == dialog.confirm_command)
        .expect("confirm command declared")
        .args
        .iter()
        .map(|spec| spec.key)
        .collect();
    let fields: Vec<&str> = dialog.fields.iter().map(|spec| spec.key).collect();
    assert_eq!(
        args, fields,
        "the confirm command must take exactly the dialog's fields"
    );

    assert!(
        dialog
            .fields
            .iter()
            .any(|f| f.key == "private_key" && f.kind == cftool_core::options::OptionKind::Secret),
        "the private key must be declared Secret so frontends mask it"
    );
}

#[test]
fn t9_register_is_a_declared_action() {
    use cftool_core::module::ScannerModule;
    use cftool_core::options::ActionKind;
    let actions = cftool_warp::WarpModule::new().meta().actions;
    assert!(
        actions.iter().any(|a| matches!(
            a.kind,
            ActionKind::RunCommand {
                command: "identity register"
            }
        )),
        "the GUI draws its Register button from this action"
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a.kind, ActionKind::OpenDialog { dialog: "identity" }))
    );
}

/// The GUI dialog's confirm path. Only rejections are exercised here: the
/// accept path would write a real identity into the user's config directory.
#[test]
fn t9_store_from_fields_rejects_bad_input() {
    let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let cases: [(&str, &str, &str, &str, &str); 4] = [
        ("", key, "162.159.192.1:2408", "0,0,0", "PrivateKey"),
        (
            "not-base64!",
            key,
            "162.159.192.1:2408",
            "0,0,0",
            "PrivateKey",
        ),
        (key, key, "no-port", "0,0,0", "Endpoint"),
        (key, key, "162.159.192.1:2408", "1,2", "Reserved"),
    ];
    for (private, public, endpoint, reserved, field) in cases {
        match cftool_warp::store_from_fields(private, public, endpoint, reserved) {
            Err(WarpError::Import { field: got, .. }) => assert_eq!(got, field),
            other => panic!("expected an Import error for {field}, got {other:?}"),
        }
    }
}

/// The registration response's endpoint became an object with per-family
/// addresses plus a host:port (captured live 2026-12-01); `host` is the field
/// wgcf also reads. `parse_registration` must decode it into the identity.
#[test]
fn t6_registration_response_decodes_new_endpoint_shape() {
    let body = r#"{
        "id": "73766dbf-47ed-460b-909b-cf3967b1bf69",
        "account": {"account_type": "free", "role": "child"},
        "config": {
            "client_id": "aqzV",
            "peers": [{
                "public_key": "bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo=",
                "endpoint": {
                    "v4": "162.159.192.7:0",
                    "v6": "[2606:4700:d0::a29f:c007]:0",
                    "host": "engage.cloudflareclient.com:2408",
                    "ports": [2408, 500, 1701, 4500]
                }
            }],
            "interface": {"addresses": {"v4": "172.16.0.2", "v6": "2606:4700:110:8def:d792:ba08:dc4a:a332"}}
        },
        "token": "aace42fc-785f-4435-9036-eb10f62821c9"
    }"#;
    let identity =
        cftool_warp::parse_registration(body).expect("the live 2026-12 shape must decode");
    assert_eq!(
        identity.peer_public_key,
        "bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo="
    );
    assert_eq!(identity.endpoint, "engage.cloudflareclient.com:2408");
    assert_eq!(
        identity.reserved,
        [0x6a, 0xac, 0xd5],
        "client_id aqzV is base64 of three bytes"
    );
}
