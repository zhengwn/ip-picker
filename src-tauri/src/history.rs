use crate::{favorites::was_attempted, model::ScanRun, network::NetworkPath};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::HashSet, sync::Arc};

pub const HISTORY_LIMIT: usize = 10;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryKind {
    Scan,
    Favorite,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub kind: HistoryKind,
    pub run: Arc<ScanRun>,
    #[serde(skip)]
    pub(crate) file_id: Option<uuid::Uuid>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryMatch {
    #[serde(flatten)]
    pub entry: HistoryEntry,
    pub baseline: bool,
    pub baseline_only: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySummary {
    kind: HistoryKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    quick_validation: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retest_ip: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    download_only: bool,
    id: String,
    status: String,
    started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    finished_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    network_path: Option<NetworkPath>,
    result_count: usize,
    target_url: String,
}

impl HistorySummary {
    pub fn new(kind: HistoryKind, run: &ScanRun) -> Self {
        Self {
            kind,
            quick_validation: run.quick_validation,
            retest_ip: run.retest_ip.clone(),
            download_only: run.download_only,
            id: run.id.clone(),
            status: run.status.clone(),
            started_at: run.started_at.clone(),
            finished_at: run.finished_at.clone(),
            network_path: run.progress.network_path.clone(),
            result_count: run
                .results
                .iter()
                .filter(|result| was_attempted(result))
                .count(),
            target_url: run.config.target_url.clone(),
        }
    }
}

#[derive(Serialize)]
pub struct ScanHistory {
    pub limit: usize,
    pub entries: Vec<HistorySummary>,
}

pub fn has_history_results(run: &ScanRun) -> bool {
    match run.status.as_str() {
        "completed" | "cancelled" | "failed" => run.results.iter().any(was_attempted),
        _ => false,
    }
}

pub fn recent_runs<'a>(
    archived: &'a [HistoryEntry],
    last_scan: Option<&'a ScanRun>,
    last_retest: Option<&'a ScanRun>,
) -> Vec<(HistoryKind, &'a ScanRun)> {
    let mut runs: Vec<_> = last_scan
        .map(|run| (HistoryKind::Scan, run))
        .into_iter()
        .chain(last_retest.map(|run| (HistoryKind::Favorite, run)))
        .chain(
            archived
                .iter()
                .map(|entry| (entry.kind, entry.run.as_ref())),
        )
        .filter(|(_, run)| has_history_results(run))
        .collect();
    runs.sort_by_cached_key(|(_, run)| Reverse(DateTime::parse_from_rfc3339(&run.started_at).ok()));
    let mut seen = HashSet::new();
    runs.retain(|(_, run)| seen.insert(run.id.as_str()));
    runs.truncate(HISTORY_LIMIT);
    runs
}

pub fn compare_ip(runs: Vec<(HistoryKind, &ScanRun)>, ip: &str) -> Vec<HistoryEntry> {
    runs.into_iter()
        .filter_map(|(kind, run)| {
            let result = run
                .results
                .iter()
                .find(|result| result.ip == ip && was_attempted(result))?;
            let comparison = ScanRun {
                update_revision: run.update_revision,
                quick_validation: run.quick_validation,
                retest_ip: run.retest_ip.clone(),
                download_only: run.download_only,
                id: run.id.clone(),
                status: run.status.clone(),
                started_at: run.started_at.clone(),
                finished_at: run.finished_at.clone(),
                config: run.config.clone(),
                progress: run.progress.clone(),
                results: vec![result.clone()],
                error: run.error.clone(),
            };
            Some(HistoryEntry {
                kind,
                run: Arc::new(comparison),
                file_id: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ExclusionCode, IpResult, ScanConfig, ScanProgress};

    fn completed_run(id: &str, started_at: &str, results: Vec<IpResult>) -> ScanRun {
        ScanRun {
            update_revision: 0,
            quick_validation: Some(false),
            retest_ip: None,
            download_only: true,
            id: id.into(),
            status: "completed".into(),
            started_at: started_at.into(),
            finished_at: Some(started_at.into()),
            config: ScanConfig::default(),
            progress: ScanProgress::default(),
            results,
            error: None,
        }
    }

    fn budget_skipped(ip: &str) -> IpResult {
        let mut result = IpResult::new(ip.parse().unwrap());
        result.exclude(
            ExclusionCode::DownloadBudget,
            "剩余下载预算不足以安排全部复测轮次",
        );
        result
    }

    fn attempted(ip: &str) -> IpResult {
        let mut result = IpResult::new(ip.parse().unwrap());
        result.attempts = 1;
        result.tcp_ms = 20.0;
        result
    }

    #[test]
    fn completed_runs_without_attempted_rows_are_not_history() {
        let skipped = completed_run(
            "download-budget",
            "2026-10-23T00:00:00Z",
            vec![budget_skipped("104.16.1.1")],
        );
        assert!(!has_history_results(&skipped));
        assert!(compare_ip(vec![(HistoryKind::Scan, &skipped)], "104.16.1.1").is_empty());
        let summary =
            serde_json::to_value(HistorySummary::new(HistoryKind::Scan, &skipped)).unwrap();
        assert_eq!(summary["resultCount"], 0);

        let archived: Vec<_> = (0..HISTORY_LIMIT)
            .map(|index| HistoryEntry {
                kind: HistoryKind::Scan,
                run: Arc::new(completed_run(
                    &format!("skipped-{index}"),
                    &format!("2026-10-23T00:{index:02}:00Z"),
                    vec![budget_skipped("104.16.1.2")],
                )),
                file_id: None,
            })
            .collect();
        let earlier = completed_run(
            "attempted",
            "2026-10-22T00:00:00Z",
            vec![attempted("104.16.1.3")],
        );
        let recent = recent_runs(&archived, Some(&earlier), None);
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].1.id, "attempted");
    }

    #[test]
    fn completed_history_and_comparisons_ignore_unattempted_rows() {
        let run = completed_run(
            "mixed",
            "2026-10-23T00:00:00Z",
            vec![attempted("104.16.1.1"), budget_skipped("104.16.1.2")],
        );
        assert!(has_history_results(&run));
        let summary = serde_json::to_value(HistorySummary::new(HistoryKind::Scan, &run)).unwrap();
        assert_eq!(summary["resultCount"], 1);
        let runs = vec![(HistoryKind::Scan, &run)];
        let compared = compare_ip(runs.clone(), "104.16.1.1");
        assert_eq!(compared.len(), 1);
        assert_eq!(compared[0].run.results.len(), 1);
        assert!(compare_ip(runs, "104.16.1.2").is_empty());
    }
}
