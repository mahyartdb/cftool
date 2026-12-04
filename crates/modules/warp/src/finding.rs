use std::collections::HashMap;
use std::net::IpAddr;

use cftool_core::error::ScanError;
use cftool_core::options::ModuleOptions;
use cftool_core::probe::{AliveKind, BoxFuture, ProbeOutcome, ProbeVerdict};
use cftool_core::result::{CellValue, FindingRow, ModuleFinding};
use tokio_util::sync::CancellationToken;

use crate::options::{COLUMNS, NoisePreset, SweepMode, WarpOptions};

/// A finding whose tunnel died mid-burst (DPI kill) sorts after every healthy one
/// regardless of RTT: the flag lives above the 32-bit microsecond rank.
pub(crate) const TORN_DOWN_BIT: u64 = 1 << 32;

#[derive(Clone, Debug)]
pub struct WarpFinding {
    /// The endpoint's address, so "first answering port" can be enforced per address.
    pub addr: IpAddr,
    pub endpoint: String,
    pub rtt_us: Option<u32>,
    pub tun_rtt_us: Option<u32>,
    pub loss_pct: Option<f64>,
    pub status: &'static str,
    pub colo: Option<String>,
    pub exit_country: Option<String>,
    pub node_location: Option<String>,
    pub noise_preset: NoisePreset,
    pub rank: Option<u64>,
    pub filtered: bool,
}

impl ModuleFinding for WarpFinding {
    fn sort_rank(&self) -> Option<u64> {
        self.rank
    }

    fn to_row(&self) -> FindingRow {
        let ms = |us: u32| CellValue::Number(f64::from(us) / 1000.0);
        let values = [
            CellValue::Text(self.endpoint.clone()),
            self.rtt_us.map_or(CellValue::Null, ms),
            self.tun_rtt_us.map_or(CellValue::Null, ms),
            self.loss_pct.map_or(CellValue::Null, CellValue::Number),
            CellValue::Text(self.status.to_string()),
            self.colo.clone().map_or(CellValue::Null, CellValue::Text),
            self.exit_country
                .clone()
                .map_or(CellValue::Null, CellValue::Text),
            self.node_location
                .clone()
                .map_or(CellValue::Null, CellValue::Text),
            CellValue::Text(noise_name(&self.noise_preset).to_string()),
        ];

        FindingRow {
            columns: COLUMNS
                .iter()
                .copied()
                .zip(values)
                .map(|(key, value)| (key.key.to_string(), value))
                .collect(),
        }
    }

    fn is_filtered(&self) -> bool {
        self.filtered
    }
}

fn noise_name(preset: &NoisePreset) -> &'static str {
    match preset {
        NoisePreset::Off => "off",
        NoisePreset::Light => "light",
        NoisePreset::Heavy => "heavy",
    }
}

/// Keep only rows whose colo and country pass the include/exclude lists.
/// A row with no colo (tier 2 off, or the meta fetch failed) survives an
/// empty-or-absent filter and is dropped by any non-empty include list.
fn passes_filters(finding: &WarpFinding, options: &WarpOptions) -> bool {
    fn listed(want: &[String], have: Option<&String>) -> Option<bool> {
        match (want.is_empty(), have) {
            (true, _) => None,
            (false, None) => Some(false),
            (false, Some(have)) => Some(want.iter().any(|w| w.eq_ignore_ascii_case(have))),
        }
    }
    let colo = finding.colo.as_ref();
    let country = finding.exit_country.as_ref();
    listed(&options.node, colo) != Some(false)
        && listed(&options.country, country) != Some(false)
        && listed(&options.exclude_node, colo) != Some(true)
        && listed(&options.exclude_country, country) != Some(true)
}

pub fn finalize<'a>(
    outcomes: &'a [ProbeOutcome],
    opts: &'a ModuleOptions,
    cancel: &'a CancellationToken,
) -> BoxFuture<'a, Result<Vec<Box<dyn ModuleFinding>>, ScanError>> {
    Box::pin(async move {
        let options = WarpOptions::try_from_options(opts)?;
        let _ = cancel;

        let mut findings = collect_findings(outcomes, &options);
        if options.validate {
            crate::tunnel::validate(&mut findings, &options, cancel).await;
        }
        apply_limits(&mut findings, &options);
        Ok(order_findings(findings)
            .into_iter()
            .map(|finding| Box::new(finding) as Box<dyn ModuleFinding>)
            .collect())
    })
}

fn collect_findings(outcomes: &[ProbeOutcome], options: &WarpOptions) -> Vec<WarpFinding> {
    let mut findings = Vec::new();

    for outcome in outcomes {
        let ProbeVerdict::Alive { rtt, detail } = &outcome.verdict else {
            continue;
        };

        let rtt_us = rtt.as_ref().map(|rtt| rtt.as_micros() as u32);
        let (status, rtt_us, rank) = if matches!(&detail.kind, AliveKind::Type2Response) {
            ("alive", rtt_us, rtt_us.map(u64::from))
        } else if matches!(&detail.kind, AliveKind::Cookie) {
            ("cookie", None, None)
        } else {
            continue;
        };

        findings.push(WarpFinding {
            addr: outcome.target.addr,
            endpoint: format!("{}:{}", outcome.target.addr, outcome.target.port),
            rtt_us,
            tun_rtt_us: None,
            loss_pct: None,
            status,
            colo: None,
            exit_country: None,
            node_location: None,
            noise_preset: options.noise,
            rank,
            filtered: false,
        });
    }

    findings
}

fn apply_limits(findings: &mut [WarpFinding], options: &WarpOptions) {
    let max_rtt_us = options.max_rtt_ms.saturating_mul(1000);

    if options.sweep == SweepMode::First {
        keep_first_answer_per_address(findings);
    }

    for finding in findings.iter_mut() {
        if !passes_filters(finding, options) {
            finding.filtered = true;
        }
        if let (Some(_), Some(rtt_us)) = (finding.rank, finding.rtt_us)
            && u64::from(rtt_us) > max_rtt_us
        {
            finding.filtered = true;
        }
    }

    let mut ranked: Vec<usize> = findings
        .iter()
        .enumerate()
        .filter_map(|(index, finding)| finding.rank.map(|_| index))
        .collect();
    ranked.sort_by_key(|&index| (findings[index].rank.unwrap(), index));

    // `results` counts the rows a user actually sees: a row already filtered by
    // the first-answer rule or an RTT bound must not spend one of the slots, or
    // the same fast address's duplicates crowd out every other endpoint.
    let mut kept = 0usize;
    for &index in &ranked {
        if findings[index].filtered {
            continue;
        }
        kept += 1;
        if kept > options.results {
            findings[index].filtered = true;
        }
    }
}

/// Fold without tier 2: what `finalize` produces when `validate` is off.
#[cfg(test)]
fn finalize_findings(outcomes: &[ProbeOutcome], options: &WarpOptions) -> Vec<WarpFinding> {
    let mut findings = collect_findings(outcomes, options);
    apply_limits(&mut findings, options);
    order_findings(findings)
}

/// `sweep-ports first`: keep one port per address and mark the rest filtered.
///
/// The runner dispatches an address's ports together, so several can answer
/// before `stop_on_first_answer` has anything left to stop; "first" is settled
/// here instead. The fastest answering port wins; a cookie reply never beats a
/// timed one.
fn keep_first_answer_per_address(findings: &mut [WarpFinding]) {
    let mut best: HashMap<IpAddr, usize> = HashMap::new();
    for (index, finding) in findings.iter().enumerate() {
        let better = match best.get(&finding.addr) {
            None => true,
            Some(&current) => finding.rank < findings[current].rank,
        };
        if better {
            best.insert(finding.addr, index);
        }
    }
    for (index, finding) in findings.iter_mut().enumerate() {
        if best.get(&finding.addr).is_some_and(|&kept| kept != index) {
            finding.filtered = true;
        }
    }
}

fn order_findings(findings: Vec<WarpFinding>) -> Vec<WarpFinding> {
    let mut ranked: Vec<usize> = findings
        .iter()
        .enumerate()
        .filter_map(|(index, finding)| finding.rank.map(|_| index))
        .collect();
    ranked.sort_by_key(|&index| (findings[index].rank.unwrap(), index));

    let mut ordered = Vec::with_capacity(findings.len());
    for &index in &ranked {
        ordered.push(findings[index].clone());
    }
    for finding in findings.iter().filter(|finding| finding.rank.is_none()) {
        ordered.push(finding.clone());
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;
    use cftool_core::probe::{AliveDetail, AttemptRecord};
    use cftool_core::result::ModuleFinding;
    use cftool_core::target::ProbeTarget;
    use std::time::Duration;

    use crate::options::PortMode;

    fn synth(addr: &str, rtt_ms: Option<u64>, kind: AliveKind) -> ProbeOutcome {
        synth_port(addr, 443, rtt_ms, kind)
    }

    fn synth_port(addr: &str, port: u16, rtt_ms: Option<u64>, kind: AliveKind) -> ProbeOutcome {
        ProbeOutcome {
            target: ProbeTarget {
                addr: addr.parse().expect("test address"),
                port,
            },
            verdict: ProbeVerdict::Alive {
                rtt: rtt_ms.map(Duration::from_millis),
                detail: AliveDetail {
                    kind,
                    ..Default::default()
                },
            },
            attempts: AttemptRecord {
                tries_made: 1,
                tries_succeeded: 1,
                try_rtts_us: Vec::new(),
            },
            started_at: time::OffsetDateTime::now_utc(),
        }
    }

    #[test]
    fn t8_rank_order() {
        let outcomes = vec![
            synth("198.51.100.1", Some(20), AliveKind::Type2Response),
            synth("198.51.100.2", Some(5), AliveKind::Type2Response),
            synth("198.51.100.3", Some(40), AliveKind::Type2Response),
            synth("198.51.100.4", None, AliveKind::Cookie),
        ];

        let options = WarpOptions {
            max_rtt_ms: 10_000,
            results: 10,
            ..Default::default()
        };

        let findings = finalize_findings(&outcomes, &options);
        let rtts: Vec<Option<u32>> = findings.iter().map(|finding| finding.rtt_us).collect();

        assert_eq!(rtts, vec![Some(5_000), Some(20_000), Some(40_000), None]);
        assert_eq!(findings.last().unwrap().status, "cookie");
        assert_eq!(findings.last().unwrap().sort_rank(), None);
    }

    #[test]
    fn t8_filters_mark_not_drop() {
        let outcomes = vec![
            synth("198.51.100.1", Some(20), AliveKind::Type2Response),
            synth("198.51.100.2", Some(5), AliveKind::Type2Response),
            synth("198.51.100.3", Some(40), AliveKind::Type2Response),
            synth("198.51.100.4", None, AliveKind::Cookie),
        ];

        let options = WarpOptions {
            max_rtt_ms: 30,
            results: 1,
            ..Default::default()
        };

        let findings = finalize_findings(&outcomes, &options);

        assert_eq!(findings.len(), outcomes.len());
        assert!(
            !findings
                .iter()
                .find(|finding| finding.rtt_us == Some(5_000))
                .expect("5ms finding")
                .is_filtered()
        );
        assert!(
            findings
                .iter()
                .find(|finding| finding.rtt_us == Some(20_000))
                .expect("20ms finding")
                .is_filtered()
        );
        assert!(
            findings
                .iter()
                .find(|finding| finding.rtt_us == Some(40_000))
                .expect("40ms finding")
                .is_filtered()
        );

        let cookie = findings
            .iter()
            .find(|finding| finding.status == "cookie")
            .expect("cookie finding");
        assert!(!cookie.is_filtered());
        assert_eq!(
            findings
                .iter()
                .filter(|finding| finding.is_filtered())
                .count(),
            2
        );
    }

    #[test]
    fn t8_torn_down_sorts_after_every_healthy_endpoint() {
        let outcomes = vec![
            synth("198.51.100.1", Some(90), AliveKind::Type2Response),
            synth("198.51.100.2", Some(5), AliveKind::Type2Response),
        ];
        let options = WarpOptions::default();
        let mut findings = collect_findings(&outcomes, &options);
        let torn = findings
            .iter_mut()
            .find(|f| f.rtt_us == Some(5_000))
            .expect("5ms finding");
        torn.status = "torn-down";
        torn.rank = torn.rank.map(|rank| rank | TORN_DOWN_BIT);

        let findings = order_findings(findings);
        let statuses: Vec<&str> = findings.iter().map(|finding| finding.status).collect();

        assert_eq!(statuses, vec!["alive", "torn-down"]);
    }

    #[test]
    fn t8_first_answer_keeps_one_port_per_address() {
        // The primary group puts all four ports in flight at once, so one
        // address can answer on several before the runner can stop it. "First"
        // is enforced here: the fastest answering port is kept, the rest filtered.
        let outcomes = vec![
            synth_port("198.51.100.1", 2408, Some(30), AliveKind::Type2Response),
            synth_port("198.51.100.1", 500, Some(10), AliveKind::Type2Response),
            synth_port("198.51.100.1", 1701, Some(20), AliveKind::Type2Response),
            synth_port("198.51.100.2", 2408, Some(5), AliveKind::Type2Response),
        ];
        let options = WarpOptions {
            sweep: SweepMode::First,
            port_mode: PortMode::Discovery,
            results: 10,
            max_rtt_ms: 10_000,
            ..Default::default()
        };

        let findings = finalize_findings(&outcomes, &options);

        assert_eq!(findings.len(), 4, "no finding is dropped, only marked");
        let kept: Vec<&str> = findings
            .iter()
            .filter(|finding| !finding.is_filtered())
            .map(|finding| finding.endpoint.as_str())
            .collect();
        assert_eq!(
            kept,
            vec!["198.51.100.2:2408", "198.51.100.1:500"],
            "exactly one port per address survives, the fastest"
        );
    }

    #[test]
    fn t8_open_sweep_keeps_every_answering_port() {
        let outcomes = vec![
            synth_port("198.51.100.1", 2408, Some(30), AliveKind::Type2Response),
            synth_port("198.51.100.1", 500, Some(10), AliveKind::Type2Response),
        ];
        let options = WarpOptions {
            sweep: SweepMode::Open,
            port_mode: PortMode::Discovery,
            results: 10,
            max_rtt_ms: 10_000,
            ..Default::default()
        };

        let findings = finalize_findings(&outcomes, &options);

        assert_eq!(findings.iter().filter(|f| !f.is_filtered()).count(), 2);
    }

    #[test]
    fn t8_results_counts_only_rows_a_user_sees() {
        // One address answers on 20 ports, all faster than 10 other addresses.
        // The single kept port of the fast address must spend one slot, not
        // twenty: the other ten addresses still appear.
        let mut outcomes = Vec::new();
        for port in 1..=20u16 {
            outcomes.push(synth_port(
                "198.51.100.1",
                port,
                Some(1),
                AliveKind::Type2Response,
            ));
        }
        for host in 2..=11u8 {
            outcomes.push(synth(
                &format!("198.51.100.{host}"),
                Some(50),
                AliveKind::Type2Response,
            ));
        }
        let options = WarpOptions {
            sweep: SweepMode::First,
            results: 10,
            max_rtt_ms: 10_000,
            ..Default::default()
        };

        let findings = finalize_findings(&outcomes, &options);
        let shown: Vec<&str> = findings
            .iter()
            .filter(|finding| !finding.is_filtered())
            .map(|finding| finding.endpoint.as_str())
            .collect();

        assert_eq!(shown.len(), 10, "exactly `results` rows are shown");
        assert_eq!(
            shown
                .iter()
                .filter(|e| e.starts_with("198.51.100.1:"))
                .count(),
            1,
            "the fast address takes one slot, not twenty"
        );
    }

    #[test]
    fn t8_node_and_country_filters() {
        let outcomes = vec![
            synth("198.51.100.1", Some(5), AliveKind::Type2Response),
            synth("198.51.100.2", Some(6), AliveKind::Type2Response),
            synth("198.51.100.3", Some(7), AliveKind::Type2Response),
        ];
        let mut findings = collect_findings(&outcomes, &WarpOptions::default());
        findings[0].colo = Some("FRA".into());
        findings[0].exit_country = Some("DE".into());
        findings[1].colo = Some("DME".into());
        findings[1].exit_country = Some("RU".into());
        // findings[2] has no tier-2 facts at all.

        let options = WarpOptions {
            exclude_node: vec!["dme".into()],
            ..Default::default()
        };
        assert!(passes_filters(&findings[0], &options));
        assert!(!passes_filters(&findings[1], &options));
        assert!(passes_filters(&findings[2], &options));

        let options = WarpOptions {
            country: vec!["DE".into()],
            ..Default::default()
        };
        assert!(passes_filters(&findings[0], &options));
        assert!(!passes_filters(&findings[1], &options));
        // An include list needs the fact; a row without it cannot match.
        assert!(!passes_filters(&findings[2], &options));
    }

    #[test]
    fn t8_row_carries_tier_2_columns() {
        let outcomes = vec![synth("198.51.100.1", Some(5), AliveKind::Type2Response)];
        let mut findings = collect_findings(&outcomes, &WarpOptions::default());
        findings[0].tun_rtt_us = Some(42_000);
        findings[0].loss_pct = Some(10.0);
        findings[0].colo = Some("FRA".into());

        let row = findings[0].to_row();
        let cells: std::collections::BTreeMap<_, _> = row.columns.iter().cloned().collect();

        assert_eq!(cells["tun_rtt_ms"], CellValue::Number(42.0));
        assert_eq!(cells["loss_pct"], CellValue::Number(10.0));
        assert_eq!(cells["colo"], CellValue::Text("FRA".into()));
        assert_eq!(cells["node_location"], CellValue::Null);
        assert_eq!(cells.len(), COLUMNS.len());
    }
}
