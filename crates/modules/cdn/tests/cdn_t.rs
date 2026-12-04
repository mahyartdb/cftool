use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::time::Duration;

use cftool_core::error::ScanError;
use cftool_core::module::ScannerModule;
use cftool_core::options::{ModuleOptions, OptionValue};
use cftool_core::probe::{AliveDetail, AliveKind, AttemptRecord, ProbeOutcome, ProbeVerdict};
use cftool_core::result::CellValue;
use cftool_core::target::ProbeTarget;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use cftool_cdn::{
    CdnFinding, CdnModule, CdnOptions, SpeedSample, address_count, apply_speed, build_plan,
    extract_colo, loss_pct, mean_rtt_us, published_v4_nets, sample_addresses, subnets24,
};

fn opts(pairs: &[(&str, OptionValue)]) -> ModuleOptions {
    let mut options = ModuleOptions::default();
    for (key, value) in pairs {
        options.set(*key, value.clone());
    }
    options
}

fn expect_invalid_plan(options: &ModuleOptions) -> String {
    match build_plan(options) {
        Err(ScanError::InvalidPlan(message)) => message,
        Err(_) => panic!("expected InvalidPlan, got a different error"),
        Ok(_) => panic!("expected InvalidPlan, got a plan"),
    }
}

fn expect_options_invalid(options: &ModuleOptions) {
    match build_plan(options) {
        Err(ScanError::OptionsInvalid { .. }) => {}
        Err(_) => panic!("expected OptionsInvalid, got a different error"),
        Ok(_) => panic!("expected OptionsInvalid, got a plan"),
    }
}

#[test]
fn t1_sampler_counts() {
    let nets = published_v4_nets();
    assert_eq!(nets.len(), 15);

    let total_subnets24: usize = nets.iter().map(|net| subnets24(*net).len()).sum();
    assert_eq!(total_subnets24, 5_956);

    let defaults = CdnOptions::default();
    assert_eq!(address_count(&defaults), 5_956);
    assert_eq!(sample_addresses(&defaults).len(), 5_956);

    let doubled = CdnOptions {
        sample_per_subnet: 2,
        ..Default::default()
    };
    assert_eq!(address_count(&doubled), 11_912);
    let sampled = sample_addresses(&doubled);
    assert_eq!(sampled.len(), 11_912);

    let mut per_subnet24: BTreeMap<u32, Vec<IpAddr>> = BTreeMap::new();
    for address in &sampled {
        match *address {
            IpAddr::V4(v4) => per_subnet24
                .entry(u32::from(v4) & 0xFFFF_FF00)
                .or_default()
                .push(*address),
            IpAddr::V6(_) => panic!("v4-only sampling returned a v6 address"),
        }
    }
    for (prefix, addresses) in &per_subnet24 {
        let unique: BTreeSet<IpAddr> = addresses.iter().copied().collect();
        assert_eq!(
            unique.len(),
            addresses.len(),
            "duplicate sampled address in /24 {prefix:#010x}"
        );
    }
}

#[test]
fn t1_v6_sampling() {
    let options = CdnOptions {
        v6: true,
        v6_samples: 16,
        ..Default::default()
    };

    assert_eq!(address_count(&options), 6_068);
    let sampled = sample_addresses(&options);
    assert_eq!(sampled.len(), 6_068);

    let unique: BTreeSet<IpAddr> = sampled.iter().copied().collect();
    assert_eq!(
        unique.len(),
        sampled.len(),
        "v6 sampling produced duplicate addresses"
    );
}

#[test]
fn t2_all_ips_rejected_with_remedy() {
    let options = opts(&[("all-ips", OptionValue::Bool(true))]);
    let message = expect_invalid_plan(&options);
    assert!(
        message.contains("7,623,680"),
        "total address count missing from: {message}"
    );
    assert!(
        message.contains("250,000"),
        "250000 packet cap missing from: {message}"
    );
    assert!(
        message.contains("1,524,736"),
        "charged packet count missing from: {message}"
    );
    assert!(
        message.contains("--sample-per-subnet 2 --scan-timeout 300"),
        "remedy missing from: {message}"
    );
}

#[test]
fn t2_floor_and_options_errors() {
    let options = opts(&[("scan-timeout", OptionValue::Number(120.0))]);
    let message = expect_invalid_plan(&options);
    assert!(
        message.contains("150"),
        "150s scan timeout floor missing from: {message}"
    );

    let options = opts(&[("speed", OptionValue::Bool(true))]);
    let message = expect_invalid_plan(&options);
    assert!(
        message.contains("250"),
        "250s speed test minimum missing from: {message}"
    );
    assert!(
        message.contains("--scan-timeout 250"),
        "speed test remedy missing from: {message}"
    );

    let invalid: Vec<ModuleOptions> = vec![
        opts(&[("concurrency", OptionValue::Number(513.0))]),
        opts(&[
            ("mode", OptionValue::Text("http".to_string())),
            ("concurrency", OptionValue::Number(201.0)),
        ]),
        opts(&[("speed-count", OptionValue::Number(11.0))]),
        opts(&[("speed-max-bytes", OptionValue::Number(513.0))]),
        opts(&[("attempts", OptionValue::Number(3.0))]),
        opts(&[("sample-per-subnet", OptionValue::Number(257.0))]),
        opts(&[("v6-samples", OptionValue::Number(0.0))]),
    ];
    for options in &invalid {
        expect_options_invalid(options);
    }

    let options = opts(&[("cfcolo", OptionValue::List(vec!["FRA".to_string()]))]);
    expect_options_invalid(&options);
}

#[test]
fn t2_endpoint_bound() {
    let over = opts(&[
        ("mode", OptionValue::Text("http".to_string())),
        ("sample-per-subnet", OptionValue::Number(11.0)),
        ("scan-timeout", OptionValue::Number(1000.0)),
    ]);
    let message = expect_invalid_plan(&over);
    assert!(
        message.contains("65,516"),
        "65516 endpoint count missing from: {message}"
    );
    assert!(
        message.contains("64,512"),
        "64512 endpoint bound missing from: {message}"
    );

    let fits = opts(&[
        ("mode", OptionValue::Text("http".to_string())),
        ("sample-per-subnet", OptionValue::Number(10.0)),
        ("scan-timeout", OptionValue::Number(900.0)),
    ]);
    match build_plan(&fits) {
        Ok(plan) => assert_eq!(plan.plan_endpoints, 59_560),
        Err(_) => panic!("expected 59560 endpoints to fit the plan bound"),
    }
}

#[test]
fn t6_colo_extraction() {
    assert_eq!(
        extract_colo("abc-123-FRA", Some("cloudflare")),
        Some("FRA".to_string())
    );
    assert_eq!(extract_colo("abc-123-FRA", Some("nginx")), None);
    assert_eq!(extract_colo("abc-123-FRA", None), None);
    assert_eq!(
        extract_colo("123-FRA", Some("cloudflare")),
        Some("FRA".to_string())
    );
}

#[test]
fn t8_attempt_math() {
    let record = AttemptRecord {
        tries_made: 4,
        tries_succeeded: 3,
        try_rtts_us: vec![1000, 2000, 3000],
    };
    assert_eq!(loss_pct(&record), 25.0);
    assert_eq!(mean_rtt_us(&record), 2000);
}

fn speed_options() -> CdnOptions {
    CdnOptions {
        speed: true,
        speed_time_s: 2,
        speed_max_bytes: 1_000_000,
        speed_url: "http://speed.cloudflare.com/__down?bytes=400000".to_string(),
        ..Default::default()
    }
}

fn finding(rank: Option<u64>) -> CdnFinding {
    CdnFinding {
        ip: "127.0.0.1".to_string(),
        rtt_us: 10_000,
        loss_pct: 0.0,
        attempts: 4,
        port: 443,
        colo: None,
        speed_mb_per_s: None,
        truncated: false,
        status: "ok",
        filtered: false,
        rank,
    }
}

fn alive_outcome(ip: &str, port: u16) -> ProbeOutcome {
    ProbeOutcome {
        target: ProbeTarget {
            addr: ip.parse().unwrap(),
            port,
        },
        verdict: ProbeVerdict::Alive {
            rtt: None,
            detail: AliveDetail {
                kind: AliveKind::Connected,
                facts: BTreeMap::new(),
            },
        },
        attempts: AttemptRecord {
            tries_made: 4,
            tries_succeeded: 4,
            try_rtts_us: vec![10_000],
        },
        started_at: time::OffsetDateTime::now_utc(),
    }
}

/// Serve one connection: hand-written HTTP/1.1 headers, then `body` in
/// `chunk`-sized writes spaced by `gap`. Returns the bound port.
async fn spawn_server(status: &'static str, body: Vec<u8>, chunk: usize, gap: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fixture server");
    let port = listener
        .local_addr()
        .expect("fixture server address")
        .port();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept fixture client");
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket
            .write_all(head.as_bytes())
            .await
            .expect("write fixture headers");
        for piece in body.chunks(chunk) {
            socket.write_all(piece).await.expect("write fixture body");
            tokio::time::sleep(gap).await;
        }
        let _ = socket.shutdown().await;
    });
    port
}

#[tokio::test]
async fn t7_speed_download_measures_rate() {
    let port = spawn_server(
        "200 OK",
        vec![0u8; 400_000],
        20_000,
        Duration::from_millis(100),
    )
    .await;
    let options = speed_options();
    let cancel = CancellationToken::new();
    let samples =
        CdnModule::measure_speeds(&[(IpAddr::from([127, 0, 0, 1]), port)], &options, &cancel).await;

    assert_eq!(samples.len(), 1);
    assert!(
        samples[0].rate > 0.0,
        "measured rate was {} MB/s",
        samples[0].rate
    );
    assert!(!samples[0].truncated, "the server finished this download");

    let mut findings = vec![finding(Some(1))];
    apply_speed(&mut findings, &options, &samples);
    assert_eq!(findings[0].speed_mb_per_s, Some(samples[0].rate));
    assert_eq!(findings[0].status, "ok");
    assert!(findings[0].rank.is_some());
}

#[tokio::test]
async fn t7_speed_download_failure_marks_origin_suspect() {
    let port = spawn_server("404 Not Found", Vec::new(), 1, Duration::ZERO).await;
    let options = speed_options();
    let cancel = CancellationToken::new();
    let samples =
        CdnModule::measure_speeds(&[(IpAddr::from([127, 0, 0, 1]), port)], &options, &cancel).await;

    assert_eq!(
        samples,
        vec![SpeedSample {
            rate: 0.0,
            truncated: false
        }],
        "a failed download measures nothing and is not a truncation"
    );

    let mut findings = vec![finding(Some(1))];
    apply_speed(&mut findings, &options, &samples);
    assert_eq!(findings[0].status, "origin-suspect");
    assert!(findings[0].rank.is_none());
    assert!(findings[0].speed_mb_per_s.is_none());
}

#[tokio::test]
async fn t7_speed_byte_budget_marks_the_finding_truncated() {
    // The server offers 400 KB; the budget is 200 KB, so the budget, not the
    // server or the time window, ends the download.
    let port = spawn_server(
        "200 OK",
        vec![0u8; 400_000],
        20_000,
        Duration::from_millis(20),
    )
    .await;
    let options = CdnOptions {
        speed_max_bytes: 200_000,
        ..speed_options()
    };
    let cancel = CancellationToken::new();
    let measured =
        CdnModule::measure_speeds(&[(IpAddr::from([127, 0, 0, 1]), port)], &options, &cancel).await;

    assert_eq!(measured.len(), 1);
    assert!(
        measured[0].rate > 0.0,
        "measured rate was {} MB/s",
        measured[0].rate
    );
    assert!(measured[0].truncated, "the byte budget ended this download");

    let mut findings = vec![finding(Some(1))];
    apply_speed(&mut findings, &options, &measured);
    assert!(findings[0].truncated, "the finding carries the truncation");
}

#[tokio::test]
async fn t7_speed_download_ended_by_the_server_is_not_truncated() {
    // The server closes after 400 KB and the budget is 1 MB: EOF ends it.
    let port = spawn_server(
        "200 OK",
        vec![0u8; 400_000],
        20_000,
        Duration::from_millis(20),
    )
    .await;
    let options = speed_options();
    let cancel = CancellationToken::new();
    let measured =
        CdnModule::measure_speeds(&[(IpAddr::from([127, 0, 0, 1]), port)], &options, &cancel).await;

    assert_eq!(measured.len(), 1);
    assert!(measured[0].rate > 0.0);
    assert!(
        !measured[0].truncated,
        "EOF is the server finishing, not the budget"
    );
}

#[tokio::test]
async fn t7_speed_disabled_skips_download() {
    let cancel = CancellationToken::new();
    let findings = CdnModule::new()
        .finalize(
            &[alive_outcome("1.1.1.1", 443)],
            &ModuleOptions::default(),
            &cancel,
        )
        .await
        .expect("finalize without speed must succeed");

    assert_eq!(findings.len(), 1);
    let row = findings[0].to_row();
    let (_, speed) = row
        .columns
        .iter()
        .find(|(key, _)| key == "speed_mb_per_s")
        .expect("speed_mb_per_s column");
    assert_eq!(*speed, CellValue::Null);
}
