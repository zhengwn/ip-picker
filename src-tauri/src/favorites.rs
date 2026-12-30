use crate::{
    model::{deserialize_recorded_scan_config, ExclusionCode, IpResult, ScanConfig, ScanRun},
    network::NetworkPath,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::Ipv4Addr,
    sync::Arc,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteTestJob {
    pub run: ScanRun,
    pub favorite_ids: Vec<String>,
    #[serde(default)]
    pub baselines: Vec<FavoriteTestBaseline>,
}

/// Retain only the evidence needed for before/after comparisons, not probe arrays.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteTestBaseline {
    pub favorite_id: String,
    pub tested_at: String,
    #[serde(deserialize_with = "deserialize_recorded_scan_config")]
    pub config: ScanConfig,
    pub network_path: Option<NetworkPath>,
    pub colo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_colos: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_pop_complete: Option<bool>,
    pub measurement_passed: bool,
    pub tcp_p95_ms: Option<f64>,
    pub download_mbps: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteTestStart {
    pub favorites: FavoriteLibrary,
    pub job: FavoriteTestJob,
}

impl FavoriteTestJob {
    /// The targeted engine accepts observed countries outside the discovery
    /// filter. Record those countries alongside the evidence for later gating.
    pub fn record_observed_regions(&mut self) {
        self.run.record_observed_regions();
    }

    pub fn interrupt(&mut self, message: &str) {
        self.run.status = "cancelled".into();
        self.run.finished_at = Some(chrono::Utc::now().to_rfc3339());
        self.run.progress.stage = "cancelled".into();
        self.run.progress.stability_batch = None;
        self.run.progress.precision_batch = None;
        self.run.progress.message = message.into();
        for result in &mut self.run.results {
            result.role = Some("candidate".into());
            result.mark_cancelled(&self.run.config);
        }
        self.record_observed_regions();
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteFolder {
    pub id: String,
    pub name: String,
    pub created_at: String,
}

/// Omitted by older writers, null for an inline list, or the ID of an
/// independently stored list. A legacy null alone cannot prove emptiness.
#[derive(Clone, Debug, Default)]
pub(crate) enum CandidateListSource {
    #[default]
    Unknown,
    Inline,
    Shared(String),
}

impl CandidateListSource {
    pub(crate) fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    pub(crate) fn as_deref(&self) -> Option<&str> {
        match self {
            Self::Shared(id) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn lookup_reference<'a>(
        &'a self,
        run_id: &'a str,
        recover_legacy_inline: bool,
    ) -> Option<&'a str> {
        match self {
            Self::Unknown => Some(run_id),
            Self::Inline if recover_legacy_inline => Some(run_id),
            _ => self.as_deref(),
        }
    }
}

impl From<Option<String>> for CandidateListSource {
    fn from(id: Option<String>) -> Self {
        id.map_or(Self::Inline, Self::Shared)
    }
}

impl Serialize for CandidateListSource {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_deref().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CandidateListSource {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::<String>::deserialize(deserializer).map(Self::from)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteEntry {
    pub id: String,
    pub folder_id: String,
    pub saved_at: String,
    pub note: String,
    pub run_id: String,
    pub run_status: String,
    pub run_started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_finished_at: Option<String>,
    #[serde(deserialize_with = "deserialize_recorded_scan_config")]
    pub config: ScanConfig,
    pub result: IpResult,
    #[serde(default, skip_serializing_if = "CandidateListSource::is_unknown")]
    pub(crate) candidate_list_id: CandidateListSource,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) candidate_list_known_empty: bool,
    #[serde(default)]
    pub targeted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_path: Option<NetworkPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_test: Option<FavoriteDownloadTest>,
}

impl FavoriteEntry {
    pub(crate) fn candidate_source_reference(&self) -> Option<&str> {
        self.candidate_list_id.lookup_reference(
            &self.run_id,
            self.config.custom_ips.is_empty() && !self.candidate_list_known_empty,
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteDownloadTest {
    pub run_id: String,
    pub tested_at: String,
    #[serde(deserialize_with = "deserialize_recorded_scan_config")]
    pub config: ScanConfig,
    pub result: IpResult,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteLibrary {
    /// Monotonic, persisted version of an atomically committed whole-library snapshot.
    #[serde(default)]
    pub revision: u64,
    pub folders: Vec<FavoriteFolder>,
    pub entries: Vec<FavoriteEntry>,
    // The list is the largest part of a scan configuration and is fixed for
    // the duration of a run. Keep it independently of the run's history entry.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub candidate_lists: BTreeMap<String, Arc<str>>,
}

impl Default for FavoriteLibrary {
    fn default() -> Self {
        let created_at = chrono::Utc::now().to_rfc3339();
        Self {
            revision: 0,
            folders: ["联通流量", "联通宽带", "移动流量"]
                .into_iter()
                .map(|name| FavoriteFolder {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: name.into(),
                    created_at: created_at.clone(),
                })
                .collect(),
            entries: Vec::new(),
            candidate_lists: BTreeMap::new(),
        }
    }
}

impl FavoriteLibrary {
    pub(crate) fn share_candidate_lists(&mut self) {
        for entry in &mut self.entries {
            if let Some(reference) = entry.candidate_list_id.as_deref() {
                if uuid::Uuid::parse_str(reference).is_err() {
                    if let Some(source) = self.candidate_lists.get(reference) {
                        entry.config.custom_ips = source.to_string();
                        entry.candidate_list_id = CandidateListSource::Inline;
                    }
                }
                continue;
            }
            if entry.candidate_source_reference().is_none() {
                continue;
            }
            if entry.config.custom_ips.is_empty() {
                if self.candidate_lists.contains_key(&entry.run_id) {
                    entry.candidate_list_id = CandidateListSource::Shared(entry.run_id.clone());
                    entry.candidate_list_known_empty = false;
                }
            } else {
                entry.candidate_list_id = share_candidate_list(
                    &mut self.candidate_lists,
                    &entry.run_id,
                    &mut entry.config.custom_ips,
                )
                .into();
            }
        }
        self.retain_candidate_lists();
    }

    fn retain_candidate_lists(&mut self) {
        if self.candidate_lists.is_empty() {
            return;
        }
        let used: HashSet<_> = self
            .entries
            .iter()
            .filter_map(|entry| entry.candidate_list_id.as_deref())
            .collect();
        self.candidate_lists
            .retain(|id, _| used.contains(id.as_str()));
    }

    /// Allocate only at a saved-state commit boundary, never for an in-progress
    /// candidate edit. Keep JSON integers exact for the JavaScript UI guard.
    pub fn next_revision(&self) -> Result<u64, String> {
        self.revision
            .checked_add(1)
            .filter(|revision| *revision <= 9_007_199_254_740_991)
            .ok_or_else(|| "收藏库修订号已达到安全上限，无法保存新的修改".into())
    }

    fn folder_index(&self, folder_id: &str) -> Result<usize, String> {
        self.folders
            .iter()
            .position(|folder| folder.id == folder_id)
            .ok_or_else(|| "收藏夹不存在，请刷新后重试".into())
    }

    fn checked_name(&self, name: &str, except_id: Option<&str>) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err("收藏夹名称需为 1–40 个字符".into());
        }
        if self
            .folders
            .iter()
            .any(|folder| Some(folder.id.as_str()) != except_id && folder.name == name)
        {
            return Err("已有同名收藏夹，请使用其他名称".into());
        }
        Ok(name.into())
    }

    pub fn create_folder(&mut self, name: &str) -> Result<(), String> {
        let name = self.checked_name(name, None)?;
        self.folders.push(FavoriteFolder {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            created_at: chrono::Utc::now().to_rfc3339(),
        });
        Ok(())
    }

    pub fn rename_folder(&mut self, folder_id: &str, name: &str) -> Result<(), String> {
        let index = self.folder_index(folder_id)?;
        let name = self.checked_name(name, Some(folder_id))?;
        self.folders[index].name = name;
        Ok(())
    }

    pub fn delete_folder(&mut self, folder_id: &str) -> Result<(), String> {
        let index = self.folder_index(folder_id)?;
        self.folders.remove(index);
        self.entries.retain(|entry| entry.folder_id != folder_id);
        self.retain_candidate_lists();
        Ok(())
    }

    /// Capture the authoritative row and its original test context together.
    /// These values are never recomputed using settings from a later test.
    pub fn save_snapshot(
        &mut self,
        folder_id: &str,
        run: &ScanRun,
        ip: &str,
        note: &str,
    ) -> Result<(), String> {
        self.folder_index(folder_id)?;
        let note = checked_note(note)?;
        let result = run
            .results
            .iter()
            .find(|result| result.ip == ip)
            .ok_or("该 IP 不在本次测试结果中，请刷新后重试")?;
        let existing = self
            .entries
            .iter()
            .position(|entry| entry.folder_id == folder_id && entry.result.ip == ip);
        let mut config = run.config.clone();
        // Saving another observation from the same run must preserve source
        // evidence already held by a favorite, including unresolved legacy data.
        let previous = if config.custom_ips.is_empty() {
            existing
                .map(|index| &self.entries[index])
                .filter(|entry| entry.run_id == run.id)
                .or_else(|| self.entries.iter().find(|entry| entry.run_id == run.id))
        } else {
            None
        };
        if let Some(previous) = previous {
            config.custom_ips.clone_from(&previous.config.custom_ips);
        }
        let (candidate_list_id, candidate_list_known_empty) = if !config.custom_ips.is_empty() {
            (
                share_candidate_list(&mut self.candidate_lists, &run.id, &mut config.custom_ips)
                    .into(),
                false,
            )
        } else if self.candidate_lists.contains_key(&run.id) {
            (CandidateListSource::Shared(run.id.clone()), false)
        } else if let Some(previous) = previous {
            (
                previous.candidate_list_id.clone(),
                previous.candidate_list_known_empty,
            )
        } else if config.candidate_source_unrecorded {
            (CandidateListSource::Unknown, false)
        } else {
            (CandidateListSource::Inline, true)
        };
        let snapshot = FavoriteEntry {
            id: existing
                .map(|index| self.entries[index].id.clone())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            folder_id: folder_id.into(),
            saved_at: chrono::Utc::now().to_rfc3339(),
            note,
            run_id: run.id.clone(),
            run_status: run.status.clone(),
            run_started_at: run.started_at.clone(),
            run_finished_at: run.finished_at.clone(),
            config,
            result: result.clone(),
            candidate_list_id,
            candidate_list_known_empty,
            targeted: run.retest_ip.is_some(),
            network_path: run.path_for(result),
            download_test: None,
        };
        if let Some(index) = existing {
            let old_source = self.entries[index].candidate_list_id.as_deref().is_some();
            self.entries[index] = snapshot;
            if old_source {
                self.retain_candidate_lists();
            }
        } else {
            self.entries.push(snapshot);
        }
        Ok(())
    }

    pub fn update_entry(
        &mut self,
        favorite_id: &str,
        folder_id: &str,
        note: &str,
    ) -> Result<(), String> {
        self.folder_index(folder_id)?;
        let note = checked_note(note)?;
        let index = self
            .entries
            .iter()
            .position(|entry| entry.id == favorite_id)
            .ok_or("收藏记录不存在，请刷新后重试")?;
        let ip = &self.entries[index].result.ip;
        if self.entries.iter().any(|entry| {
            entry.id != favorite_id && entry.folder_id == folder_id && entry.result.ip == *ip
        }) {
            return Err("目标收藏夹已有该 IP，请先删除其中一条记录再移动".into());
        }
        self.entries[index].folder_id = folder_id.into();
        self.entries[index].note = note;
        Ok(())
    }

    pub fn delete_entry(&mut self, favorite_id: &str) -> Result<(), String> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.id == favorite_id)
            .ok_or("收藏记录不存在，请刷新后重试")?;
        if self
            .entries
            .remove(index)
            .candidate_list_id
            .as_deref()
            .is_some()
        {
            self.retain_candidate_lists();
        }
        Ok(())
    }

    pub fn add_manual_ip(
        &mut self,
        folder_id: &str,
        ip: &str,
        note: &str,
        config: &ScanConfig,
    ) -> Result<(), String> {
        self.folder_index(folder_id)?;
        let ip = checked_ipv4(ip)?;
        let note = checked_note(note)?;
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.folder_id == folder_id && entry.result.ip == ip.to_string())
        {
            // Saving an existing address never discards its measured snapshot.
            entry.note = note;
            return Ok(());
        }
        let saved_at = chrono::Utc::now().to_rfc3339();
        let mut config = config.clone();
        config.source = "custom".into();
        config.custom_ips = ip.to_string();
        self.entries.push(FavoriteEntry {
            id: uuid::Uuid::new_v4().to_string(),
            folder_id: folder_id.into(),
            saved_at: saved_at.clone(),
            note,
            run_id: String::new(),
            run_status: "completed".into(),
            run_started_at: saved_at,
            run_finished_at: None,
            config,
            result: IpResult::new(ip),
            candidate_list_id: CandidateListSource::Inline,
            candidate_list_known_empty: false,
            targeted: true,
            network_path: None,
            download_test: None,
        });
        Ok(())
    }

    /// Resolve exact favorite IDs before launching. No discovery sampling or
    /// per-country shortlist is involved in a favorites test.
    pub fn prepare_test(
        &mut self,
        mut run: ScanRun,
        folder_id: Option<&str>,
        favorite_id: Option<&str>,
        ip: Option<&str>,
        note: Option<&str>,
    ) -> Result<(FavoriteTestJob, Vec<Ipv4Addr>), String> {
        let mut manual_target = None;
        let favorite_ids = match (folder_id, favorite_id, ip) {
            (Some(folder_id), None, Some(ip)) => {
                self.folder_index(folder_id)?;
                let ip = checked_ipv4(ip)?;
                let note = note.map(checked_note).transpose()?;
                let existing = self.entries.iter().position(|entry| {
                    entry.folder_id == folder_id && entry.result.ip == ip.to_string()
                });
                if let Some(index) = existing {
                    if let Some(note) = note {
                        self.entries[index].note = note;
                    }
                    vec![self.entries[index].id.clone()]
                } else {
                    manual_target = Some((folder_id.to_string(), ip, note.unwrap_or_default()));
                    Vec::new()
                }
            }
            (Some(folder_id), None, None) if note.is_none() => {
                self.folder_index(folder_id)?;
                self.entries
                    .iter()
                    .filter(|entry| entry.folder_id == folder_id)
                    .map(|entry| entry.id.clone())
                    .collect()
            }
            (None, Some(favorite_id), None) if note.is_none() => {
                if !self.entries.iter().any(|entry| entry.id == favorite_id) {
                    return Err("收藏记录不存在，请刷新后重试".into());
                }
                vec![favorite_id.to_string()]
            }
            _ => {
                return Err("请选择一个收藏记录、一个收藏夹，或在收藏夹中输入一个 IPv4 地址".into())
            }
        };
        if favorite_ids.len() > 10_000 {
            return Err("一次最多测试 10000 个收藏 IP，请拆分收藏夹后重试".into());
        }
        let ips = if let Some((_, ip, _)) = &manual_target {
            vec![*ip]
        } else {
            let entries: HashMap<_, _> = self
                .entries
                .iter()
                .map(|entry| (entry.id.as_str(), entry.result.ip.as_str()))
                .collect();
            favorite_ids
                .iter()
                .map(|id| {
                    let address = entries
                        .get(id.as_str())
                        .ok_or("收藏记录不存在，请刷新后重试")?;
                    checked_ipv4(address)
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        if ips.is_empty() {
            return Err("这个收藏夹还没有 IP，请先手动添加或收藏测试结果".into());
        }
        let mut seen = HashSet::new();
        if ips.iter().any(|ip| !seen.insert(*ip)) {
            return Err("收藏夹中存在重复 IP，请删除重复记录后重试".into());
        }
        run.config.source = "custom".into();
        run.config.custom_ips = ips
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        if run.download_only {
            run.config.validate_download_only()?;
        } else {
            run.config.validate()?;
        }
        run.results = ips.iter().copied().map(IpResult::new).collect();
        if run.download_only {
            run.progress.stage = "downloading".into();
            run.progress.total = ips.len() * run.config.download_rounds;
            run.progress.message = format!("准备对 {} 个收藏 IP 仅测下载", ips.len());
        } else {
            run.progress.total = ips.len();
            run.progress.message = format!("准备测试 {} 个收藏 IP", ips.len());
        }
        let mut favorite_ids = favorite_ids;
        if let Some((folder_id, ip, note)) = manual_target {
            if run.download_only {
                self.add_manual_ip(&folder_id, &ip.to_string(), &note, &run.config)?;
            } else {
                self.save_snapshot(&folder_id, &run, &ip.to_string(), &note)?;
                self.entries.last_mut().unwrap().targeted = true;
            }
            favorite_ids.push(self.entries.last().unwrap().id.clone());
        }
        let targeted_ids: HashSet<_> = favorite_ids.iter().collect();
        let baselines = self
            .entries
            .iter()
            .filter(|entry| targeted_ids.contains(&entry.id))
            .filter_map(|entry| {
                let previous_download = entry.download_test.as_ref().filter(|_| run.download_only);
                let (result, config, network_path, tested_at) = match previous_download {
                    Some(test) => (
                        &test.result,
                        &test.config,
                        &test.result.network_path,
                        &test.tested_at,
                    ),
                    None => (
                        &entry.result,
                        &entry.config,
                        &entry.network_path,
                        entry
                            .run_finished_at
                            .as_ref()
                            .unwrap_or(&entry.run_started_at),
                    ),
                };
                if !was_attempted(result) {
                    return None;
                }
                let mut config = config.clone();
                // Candidate sources do not affect a same-IP comparison.
                config.custom_ips.clear();
                Some(FavoriteTestBaseline {
                    favorite_id: entry.id.clone(),
                    tested_at: tested_at.clone(),
                    download_mbps: result
                        .has_complete_download(&config)
                        .then_some(result.download_mbps),
                    config,
                    network_path: network_path.clone(),
                    colo: result.colo.clone(),
                    observed_colos: Some(result.observed_colos.clone()),
                    download_pop_complete: result
                        .download_pop_complete(previous_download.is_some()),
                    measurement_passed: result.measurement_passed,
                    tcp_p95_ms: result
                        .tcp_stability
                        .as_ref()
                        .filter(|stats| {
                            stats.completed
                                && stats.early_rejection.is_none()
                                && stats.attempted == stats.requested
                                && stats.probes_ms.len() == stats.requested
                        })
                        .and_then(|stats| {
                            crate::stability::latency_metric_ms(&stats.probes_ms, "p95")
                        }),
                })
            })
            .collect();
        Ok((
            FavoriteTestJob {
                run,
                favorite_ids,
                baselines,
            },
            ips,
        ))
    }

    /// Match by captured ID so edits/moves survive, deleted records stay
    /// deleted, and a same-IP record in another folder is never overwritten.
    pub fn apply_test_results(&mut self, job: &FavoriteTestJob) {
        // Keep the full batch source on the job only. Each targeted snapshot
        // needs just its own IP, and cloning the full list per entry would make
        // both memory use and the persisted library grow quadratically.
        let mut snapshot_config = job.run.config.clone();
        snapshot_config.source = "custom".into();
        snapshot_config.custom_ips = String::new();
        let target_ids: HashSet<_> = job.favorite_ids.iter().map(String::as_str).collect();
        let mut results_by_ip = HashMap::new();
        for result in &job.run.results {
            results_by_ip.entry(result.ip.as_str()).or_insert(result);
        }
        for entry in self
            .entries
            .iter_mut()
            .filter(|entry| target_ids.contains(entry.id.as_str()))
        {
            let Some(&result) = results_by_ip.get(entry.result.ip.as_str()) else {
                continue;
            };
            let is_new_placeholder = entry.run_id == job.run.id && entry.run_status == "running";
            if !was_attempted(result) && !is_new_placeholder {
                continue;
            }
            let config = ScanConfig {
                custom_ips: result.ip.clone(),
                ..snapshot_config.clone()
            };
            if job.run.download_only {
                entry.download_test = Some(FavoriteDownloadTest {
                    run_id: job.run.id.clone(),
                    tested_at: job
                        .run
                        .finished_at
                        .as_ref()
                        .unwrap_or(&job.run.started_at)
                        .clone(),
                    config,
                    result: result.clone(),
                });
                continue;
            }
            entry.run_id = job.run.id.clone();
            entry.run_status = job.run.status.clone();
            entry.run_started_at = job.run.started_at.clone();
            entry.run_finished_at = job.run.finished_at.clone();
            entry.config = config;
            entry.candidate_list_id = CandidateListSource::Inline;
            entry.candidate_list_known_empty = false;
            entry.result = result.clone();
            entry.targeted = true;
            entry.network_path = job.run.path_for(result);
            entry.download_test = None;
        }
        if !job.run.download_only {
            self.retain_candidate_lists();
        }
    }
}

fn share_candidate_list(
    lists: &mut BTreeMap<String, Arc<str>>,
    run_id: &str,
    source: &mut String,
) -> Option<String> {
    // Keep individual IPv4 addresses inline. Preserve conflicting legacy
    // snapshots verbatim when they happen to share a run ID.
    if source.len() <= "255.255.255.255".len() || uuid::Uuid::parse_str(run_id).is_err() {
        return None;
    }
    if let Some(existing) = lists.get(run_id) {
        if existing.as_ref() != source {
            return None;
        }
        *source = String::new();
    } else {
        lists.insert(run_id.into(), Arc::from(std::mem::take(source)));
    }
    Some(run_id.into())
}

pub(crate) fn checked_ipv4(ip: &str) -> Result<Ipv4Addr, String> {
    ip.trim().parse::<Ipv4Addr>().map_err(|_| {
        "请输入一个有效的 IPv4 地址，例如 104.16.1.1（不支持域名、CIDR 或 IPv6）".into()
    })
}

pub(crate) fn was_attempted(result: &IpResult) -> bool {
    result.tcp_ms > 0.0
        || result.attempts > 0
        || result.download_mbps > 0.0
        || !result.download_samples_mbps.is_empty()
        || result
            .tcp_stability
            .as_ref()
            .is_some_and(|stats| !stats.probes_ms.is_empty())
        || result.exclusion_code.map_or_else(
            || {
                result.exclusion_reason.as_deref().is_some_and(|reason| {
                    !matches!(
                        reason,
                        "测试已停止，验证或下载复测未完成"
                            | "剩余下载预算不足以安排全部复测轮次"
                            | "下载预算不足，未完成必要复测"
                    )
                })
            },
            |code| {
                !matches!(
                    code,
                    ExclusionCode::Cancelled | ExclusionCode::DownloadBudget
                )
            },
        )
}

fn checked_note(note: &str) -> Result<String, String> {
    let note = note.trim();
    if note.chars().count() > 500 {
        return Err("收藏备注不能超过 500 个字符".into());
    }
    Ok(note.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_from_a_single_ip_retest_keeps_its_targeted_policy() {
        let mut library = FavoriteLibrary::default();
        let folder = library.folders[0].id.clone();
        let mut run = sample_run();
        let ip = run.results[0].ip.clone();
        run.retest_ip = Some(ip.clone());
        library.save_snapshot(&folder, &run, &ip, "").unwrap();
        assert!(library.entries[0].targeted);
    }

    pub(super) fn sample_run() -> ScanRun {
        let mut result = IpResult::new("104.16.1.1".parse().unwrap());
        result.download_samples_mbps = vec![30.0, 40.0];
        result.download_mbps = 35.0;
        result.tcp_stability = Some(crate::stability::summarize(
            100,
            230.0,
            vec![Some(20.0); 100],
        ));
        ScanRun {
            update_revision: 0,
            quick_validation: Some(false),
            retest_ip: None,
            download_only: false,
            id: "original-run".into(),
            status: "completed".into(),
            started_at: "2026-10-23T00:00:00Z".into(),
            finished_at: Some("2026-10-23T00:01:00Z".into()),
            config: ScanConfig::default(),
            progress: crate::model::ScanProgress {
                network_path: Some(NetworkPath {
                    sample_ip: result.ip.clone(),
                    interface_name: "en0".into(),
                    tunnel_interface: false,
                    interface_kind: None,
                    captured_at: "2026-10-23T00:00:01Z".into(),
                }),
                ..Default::default()
            },
            results: vec![result],
            error: None,
        }
    }

    #[test]
    fn legacy_scan_mode_remains_unknown() {
        let mut json = serde_json::to_value(sample_run()).unwrap();
        json.as_object_mut().unwrap().remove("quickValidation");
        let legacy: ScanRun = serde_json::from_value(json).unwrap();
        assert_eq!(legacy.quick_validation, None);
    }

    #[test]
    fn save_only_preserves_existing_evidence_and_rejects_invalid_addresses() {
        let mut library = FavoriteLibrary::default();
        let folder = library.folders[0].id.clone();
        let run = sample_run();
        let ip = run.results[0].ip.clone();
        library
            .add_manual_ip(&folder, &ip, "稍后测试", &run.config)
            .unwrap();
        assert!(!was_attempted(&library.entries[0].result));
        assert!(library.entries[0].run_id.is_empty());
        library.save_snapshot(&folder, &run, &ip, "已测").unwrap();
        let before = serde_json::to_value(&library.entries[0].result).unwrap();
        library
            .add_manual_ip(&folder, &ip, "新备注", &run.config)
            .unwrap();
        assert_eq!(library.entries.len(), 1);
        assert_eq!(library.entries[0].note, "新备注");
        assert_eq!(
            serde_json::to_value(&library.entries[0].result).unwrap(),
            before
        );
        assert_eq!(library.entries[0].run_id, run.id);
        let saved = serde_json::to_value(&library).unwrap();
        assert!(library
            .add_manual_ip(&folder, "bad-ip", "", &run.config)
            .is_err());
        assert_eq!(serde_json::to_value(&library).unwrap(), saved);
    }

    #[test]
    fn retest_baseline_survives_serialization_and_note_changes() {
        let mut library = FavoriteLibrary::default();
        let folder = library.folders[0].id.clone();
        let run = sample_run();
        let ip = run.results[0].ip.clone();
        library.save_snapshot(&folder, &run, &ip, "原备注").unwrap();
        // Like the table, comparisons derive the full metric from saved probes.
        library.entries[0]
            .result
            .tcp_stability
            .as_mut()
            .unwrap()
            .p95_ms = Some(999.0);
        let id = library.entries[0].id.clone();
        let mut next_run = run.clone();
        next_run.id = "retest".into();
        next_run.status = "running".into();
        let (mut job, _) = library
            .prepare_test(next_run, None, Some(&id), None, None)
            .unwrap();
        assert_eq!(job.baselines.len(), 1);
        assert_eq!(job.baselines[0].tcp_p95_ms, Some(20.0));
        assert_eq!(job.baselines[0].download_mbps, Some(35.0));
        assert_eq!(job.baselines[0].download_pop_complete, Some(true));
        assert!(job.baselines[0].config.custom_ips.is_empty());
        library.update_entry(&id, &folder, "测速中修改").unwrap();
        job.run.status = "completed".into();
        job.run.results[0].tcp_ms = 50.0;
        library.apply_test_results(&job);
        assert_eq!(library.entries[0].note, "测速中修改");
        let restored: FavoriteTestJob =
            serde_json::from_value(serde_json::to_value(&job).unwrap()).unwrap();
        assert_eq!(restored.baselines[0].tcp_p95_ms, Some(20.0));
        let mut legacy = serde_json::to_value(job).unwrap();
        legacy.as_object_mut().unwrap().remove("baselines");
        assert!(serde_json::from_value::<FavoriteTestJob>(legacy)
            .unwrap()
            .baselines
            .is_empty());
    }

    #[test]
    fn library_revision_is_legacy_compatible_and_stays_exact_in_javascript() {
        let mut json = serde_json::to_value(FavoriteLibrary::default()).unwrap();
        assert_eq!(json["revision"], 0);
        json.as_object_mut().unwrap().remove("revision");
        let mut legacy: FavoriteLibrary = serde_json::from_value(json).unwrap();
        assert_eq!(legacy.revision, 0);
        assert_eq!(legacy.next_revision().unwrap(), 1);
        // Revisions are allocated by the atomic saved-state commit, not by
        // domain edits that might still be rejected or fail to persist.
        legacy.create_folder("候选编辑").unwrap();
        assert_eq!(legacy.revision, 0);
        legacy.revision = 9_007_199_254_740_990;
        assert_eq!(legacy.next_revision().unwrap(), 9_007_199_254_740_991);
        legacy.revision += 1;
        assert!(legacy.next_revision().is_err());
        assert_eq!(legacy.revision, 9_007_199_254_740_991);
        legacy.revision = u64::MAX;
        assert!(legacy.next_revision().is_err());
    }

    #[test]
    fn folder_names_are_trimmed_unique_and_bounded_without_recreating_deleted_defaults() {
        let mut favorites = FavoriteLibrary::default();
        assert_eq!(
            favorites
                .folders
                .iter()
                .map(|folder| folder.name.as_str())
                .collect::<Vec<_>>(),
            ["联通流量", "联通宽带", "移动流量"]
        );
        favorites.create_folder("  公司宽带  ").unwrap();
        assert_eq!(favorites.folders[3].name, "公司宽带");
        assert!(favorites.create_folder(" 公司宽带 ").is_err());
        assert!(favorites.create_folder(" ").is_err());
        assert!(favorites.create_folder(&"中".repeat(41)).is_err());
        let id = favorites.folders[3].id.clone();
        favorites.rename_folder(&id, " 公司宽带 ").unwrap();
        assert!(favorites.rename_folder(&id, "联通流量").is_err());
        while let Some(folder) = favorites.folders.first() {
            let id = folder.id.clone();
            favorites.delete_folder(&id).unwrap();
        }
        assert!(favorites.folders.is_empty());
    }

    #[test]
    fn saving_again_updates_only_that_folder_snapshot_and_preserves_entry_id() {
        let mut favorites = FavoriteLibrary::default();
        let first = favorites.folders[0].id.clone();
        let second = favorites.folders[1].id.clone();
        let mut run = sample_run();
        let ip = run.results[0].ip.clone();
        favorites
            .save_snapshot(&first, &run, &ip, " 原记录 ")
            .unwrap();
        let first_id = favorites.entries[0].id.clone();
        favorites.save_snapshot(&second, &run, &ip, "宽带").unwrap();
        run.id = "next-run".into();
        run.results[0].download_mbps = 50.0;
        favorites
            .save_snapshot(&first, &run, &ip, "新记录")
            .unwrap();
        assert_eq!(favorites.entries.len(), 2);
        assert_eq!(favorites.entries[0].id, first_id);
        assert_eq!(favorites.entries[0].run_id, "next-run");
        assert_eq!(favorites.entries[0].result.download_mbps, 50.0);
        assert_eq!(favorites.entries[0].note, "新记录");
        assert_eq!(favorites.entries[1].run_id, "original-run");
        assert_eq!(favorites.entries[1].result.download_mbps, 35.0);
    }

    #[test]
    fn deleting_one_entry_preserves_the_same_ip_in_another_folder() {
        let mut favorites = FavoriteLibrary::default();
        let first = favorites.folders[0].id.clone();
        let second = favorites.folders[1].id.clone();
        let run = sample_run();
        let ip = run.results[0].ip.clone();
        favorites.save_snapshot(&first, &run, &ip, "流量").unwrap();
        favorites.save_snapshot(&second, &run, &ip, "宽带").unwrap();
        let removed_id = favorites.entries[0].id.clone();
        let remaining = serde_json::to_value(&favorites.entries[1]).unwrap();
        favorites.delete_entry(&removed_id).unwrap();
        assert_eq!(favorites.entries.len(), 1);
        assert_eq!(
            serde_json::to_value(&favorites.entries[0]).unwrap(),
            remaining
        );
        assert_eq!(favorites.folders.len(), 3);
        assert!(favorites.delete_entry(&removed_id).is_err());
        assert_eq!(favorites.entries.len(), 1);
    }

    #[test]
    fn move_rejects_duplicate_destination_and_edits_keep_measurements_unchanged() {
        let mut favorites = FavoriteLibrary::default();
        let first = favorites.folders[0].id.clone();
        let second = favorites.folders[1].id.clone();
        let third = favorites.folders[2].id.clone();
        let run = sample_run();
        let ip = &run.results[0].ip;
        favorites.save_snapshot(&first, &run, ip, "before").unwrap();
        favorites.save_snapshot(&second, &run, ip, "other").unwrap();
        let id = favorites.entries[0].id.clone();
        let original = serde_json::to_value(&favorites.entries[0]).unwrap();
        assert!(favorites.update_entry(&id, &second, "rejected").is_err());
        assert_eq!(
            serde_json::to_value(&favorites.entries[0]).unwrap(),
            original
        );
        assert!(favorites
            .update_entry(&id, &third, &"中".repeat(501))
            .is_err());
        favorites.update_entry(&id, &third, " after ").unwrap();
        let entry = &favorites.entries[0];
        assert_eq!(entry.folder_id, third);
        assert_eq!(entry.note, "after");
        assert_eq!(
            serde_json::to_value(&entry.result).unwrap(),
            original["result"]
        );
        assert_eq!(
            serde_json::to_value(&entry.config).unwrap(),
            original["config"]
        );
        assert_eq!(entry.saved_at, original["savedAt"].as_str().unwrap());
        favorites.delete_folder(&third).unwrap();
        assert_eq!(favorites.entries.len(), 1);
        let remaining = favorites.entries[0].id.clone();
        favorites.delete_entry(&remaining).unwrap();
        assert!(favorites.entries.is_empty());
    }

    #[test]
    fn snapshot_is_detached_from_run_and_carries_partial_test_context() {
        let mut favorites = FavoriteLibrary::default();
        let folder = favorites.folders[0].id.clone();
        let mut run = sample_run();
        run.status = "running".into();
        run.finished_at = None;
        let ip = run.results[0].ip.clone();
        favorites
            .save_snapshot(&folder, &run, &ip, "移动网络")
            .unwrap();
        let original = serde_json::to_value(&favorites.entries[0]).unwrap();
        run.config.max_tcp_ms = Some(100.0);
        run.results[0].download_samples_mbps.clear();
        run.results[0]
            .tcp_stability
            .as_mut()
            .unwrap()
            .probes_ms
            .clear();
        run.progress.network_path.as_mut().unwrap().interface_name = "utun8".into();
        run.status = "completed".into();
        assert_eq!(
            serde_json::to_value(&favorites.entries[0]).unwrap(),
            original
        );
        assert_eq!(favorites.entries[0].run_status, "running");
        assert!(favorites.entries[0].run_finished_at.is_none());
        assert_eq!(
            favorites.entries[0]
                .network_path
                .as_ref()
                .unwrap()
                .interface_name,
            "en0"
        );
        assert!(favorites
            .save_snapshot(&folder, &run, "missing", "")
            .is_err());
        assert!(favorites.save_snapshot("missing", &run, &ip, "").is_err());
    }

    fn pending_run() -> ScanRun {
        let mut run = sample_run();
        run.id = "favorite-test".into();
        run.status = "running".into();
        run.finished_at = None;
        run.results.clear();
        run
    }

    #[test]
    fn manual_test_requires_one_strict_ipv4_and_unambiguous_target() {
        let mut favorites = FavoriteLibrary::default();
        let folder = favorites.folders[0].id.clone();
        for invalid in [
            "",
            "example.com",
            "104.16.1.1/32",
            "::1",
            "104.16.1.1\n104.16.1.2",
            "010.0.0.1",
            "256.1.1.1",
        ] {
            assert!(
                favorites
                    .prepare_test(pending_run(), Some(&folder), None, Some(invalid), None)
                    .is_err(),
                "accepted {invalid}"
            );
        }
        assert!(favorites
            .prepare_test(pending_run(), None, None, Some("104.16.1.1"), None)
            .is_err());
        assert!(favorites
            .prepare_test(
                pending_run(),
                Some(&folder),
                Some("missing"),
                Some("104.16.1.1"),
                None
            )
            .is_err());
        assert!(favorites
            .prepare_test(pending_run(), Some(&folder), None, None, None)
            .is_err());
        let (job, ips) = favorites
            .prepare_test(
                pending_run(),
                Some(&folder),
                None,
                Some(" 104.16.1.1 "),
                Some(" 手动添加 "),
            )
            .unwrap();
        assert_eq!(ips, vec!["104.16.1.1".parse::<Ipv4Addr>().unwrap()]);
        assert_eq!(job.favorite_ids.len(), 1);
        assert_eq!(favorites.entries[0].note, "手动添加");
        assert!(favorites.entries[0].targeted);
        assert_eq!(favorites.entries[0].run_status, "running");
        assert_eq!(favorites.entries[0].result.attempts, 0);
        assert!(favorites.entries[0].result.tcp_stability.is_none());
        assert_eq!(job.run.config.custom_ips, "104.16.1.1");
    }

    #[test]
    fn folder_test_includes_every_entry_despite_discovery_and_regional_caps() {
        let mut favorites = FavoriteLibrary::default();
        let folder = favorites.folders[0].id.clone();
        let mut run = sample_run();
        for host in 1..=25 {
            let ip = format!("104.16.1.{host}");
            run.results[0].ip = ip.clone();
            favorites.save_snapshot(&folder, &run, &ip, "").unwrap();
        }
        let mut pending = pending_run();
        pending.config.max_candidates = 1;
        pending.config.regional_candidate_limit = Some(3);
        pending.config.source = "custom".into();
        pending.config.custom_ips.clear();
        let (job, ips) = favorites
            .prepare_test(pending, Some(&folder), None, None, None)
            .unwrap();
        assert_eq!(ips.len(), 25);
        assert_eq!(job.favorite_ids.len(), 25);
        assert_eq!(job.run.results.len(), 25);
        assert!(job
            .run
            .results
            .iter()
            .all(|result| result.attempts == 0 && result.download_samples_mbps.is_empty()));
        assert_eq!(job.run.config.max_candidates, 1);
        assert_eq!(favorites.entries[0].run_id, "original-run");
    }

    #[test]
    fn bulk_retest_snapshot_size_grows_linearly_even_when_every_tcp_probe_fails() {
        fn completed_library_size(count: usize) -> usize {
            let mut favorites = FavoriteLibrary::default();
            let folder = favorites.folders[0].id.clone();
            favorites
                .save_snapshot(&folder, &sample_run(), "104.16.1.1", "")
                .unwrap();
            let template = favorites.entries.pop().unwrap();
            favorites.entries = (0..count)
                .map(|index| {
                    let mut entry = template.clone();
                    entry.id = format!("favorite-{index}");
                    entry.result = IpResult::new(Ipv4Addr::new(
                        104,
                        16,
                        (index / 256) as u8,
                        (index % 256) as u8,
                    ));
                    entry
                })
                .collect();
            let (mut job, ips) = favorites
                .prepare_test(pending_run(), Some(&folder), None, None, None)
                .unwrap();
            assert_eq!(ips.len(), count);
            assert_eq!(job.run.config.custom_ips.lines().count(), count);
            job.run.status = "completed".into();
            for result in &mut job.run.results {
                result.exclusion_reason = Some("TCP 连接超时".into());
            }
            favorites.apply_test_results(&job);

            let mut source_bytes = 0;
            for entry in &favorites.entries {
                assert!(entry.targeted);
                assert_eq!(entry.config.source, "custom");
                assert_eq!(entry.config.custom_ips, entry.result.ip);
                assert_eq!(entry.result.attempts, 0);
                assert!(entry.result.tcp_stability.is_none());
                source_bytes += entry.config.custom_ips.len();
            }
            let ip_bytes: usize = job.run.results.iter().map(|result| result.ip.len()).sum();
            assert_eq!(source_bytes, ip_bytes);
            // The batch still retains the complete source once for its history.
            assert_eq!(job.run.config.custom_ips.lines().count(), count);
            serde_json::to_vec(&favorites).unwrap().len()
        }

        let smaller = completed_library_size(500);
        let larger = completed_library_size(1000);
        assert!(
            larger < smaller * 3,
            "library grew from {smaller} to {larger}"
        );
    }

    #[test]
    fn targeted_snapshots_keep_test_context_with_only_their_own_source_ip() {
        let mut favorites = FavoriteLibrary::default();
        let folder = favorites.folders[0].id.clone();
        let other_folder = favorites.folders[1].id.clone();
        let mut run = sample_run();
        // A pre-existing multi-IP snapshot must remain readable and unchanged
        // when the same address is retested in another folder.
        run.config.source = "custom".into();
        run.config.custom_ips = "104.16.1.1\n104.16.1.2".into();
        favorites
            .save_snapshot(&other_folder, &run, "104.16.1.1", "historical")
            .unwrap();
        let historical = serde_json::to_value(&favorites.entries[0]).unwrap();
        for ip in ["104.16.1.1", "104.16.1.2"] {
            run.results[0].ip = ip.into();
            favorites.save_snapshot(&folder, &run, ip, "keep").unwrap();
        }
        let mut pending = pending_run();
        pending.config.regions = vec!["HK".into()];
        pending.config.max_tcp_ms = Some(175.0);
        pending.config.download_rounds = 3;
        pending.config.download_budget_enabled = true;
        pending.config.download_budget_mi_b = 23;
        pending.config.target_url = "https://example.com/download?bytes=1048576".into();
        let (mut job, _) = favorites
            .prepare_test(pending, Some(&folder), None, None, None)
            .unwrap();
        job.run.results[0].tcp_ms = 20.0;
        job.run.results[0].region_code = "HK".into();
        job.run.results[1].tcp_ms = 25.0;
        job.run.results[1].region_code = "JP".into();
        let mut second_path = job.run.progress.network_path.clone().unwrap();
        second_path.sample_ip.clone_from(&job.run.results[1].ip);
        second_path.interface_name = "en7".into();
        second_path.interface_kind = Some(crate::network::InterfaceKind::Wired);
        job.run.results[1].network_path = Some(second_path);
        job.interrupt("cancelled after both IPs were attempted");
        favorites.apply_test_results(&job);

        for (entry, interface) in favorites.entries[1..].iter().zip(["en0", "en7"]) {
            let mut expected_config = job.run.config.clone();
            expected_config.custom_ips = entry.result.ip.clone();
            assert_eq!(
                serde_json::to_value(&entry.config).unwrap(),
                serde_json::to_value(expected_config).unwrap()
            );
            entry.config.validate().unwrap();
            assert!(entry.config.regions.iter().any(|region| region == "JP"));
            assert_eq!(entry.run_status, "cancelled");
            assert_eq!(entry.note, "keep");
            assert_eq!(
                entry.network_path.as_ref().unwrap().interface_name,
                interface
            );
        }
        assert_eq!(
            serde_json::to_value(&favorites.entries[0]).unwrap(),
            historical
        );
        let encoded = serde_json::to_vec(&favorites).unwrap();
        let restored: FavoriteLibrary = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(
            serde_json::to_value(restored).unwrap(),
            serde_json::to_value(favorites).unwrap()
        );
    }

    #[test]
    fn manual_existing_ip_reuses_its_id_without_discarding_the_saved_measurement() {
        let mut favorites = FavoriteLibrary::default();
        let folder = favorites.folders[0].id.clone();
        let run = sample_run();
        favorites
            .save_snapshot(&folder, &run, "104.16.1.1", "keep")
            .unwrap();
        let original = serde_json::to_value(&favorites.entries[0]).unwrap();
        let (job, _) = favorites
            .prepare_test(pending_run(), Some(&folder), None, Some("104.16.1.1"), None)
            .unwrap();
        assert_eq!(favorites.entries.len(), 1);
        assert_eq!(job.favorite_ids[0], favorites.entries[0].id);
        assert_eq!(
            serde_json::to_value(&favorites.entries[0]).unwrap(),
            original
        );
    }

    #[test]
    fn folder_test_rejects_duplicate_or_excessive_targets_instead_of_truncating() {
        let mut favorites = FavoriteLibrary::default();
        let folder = favorites.folders[0].id.clone();
        favorites
            .save_snapshot(&folder, &sample_run(), "104.16.1.1", "")
            .unwrap();
        let original = favorites.entries[0].clone();
        let mut duplicate = original.clone();
        duplicate.id = "duplicate".into();
        favorites.entries.push(duplicate);
        assert!(favorites
            .prepare_test(pending_run(), Some(&folder), None, None, None)
            .unwrap_err()
            .contains("重复"));
        favorites.entries = (0..10_001)
            .map(|index| {
                let mut entry = original.clone();
                entry.id = index.to_string();
                entry.result.ip =
                    Ipv4Addr::new(10, 0, (index / 256) as u8, (index % 256) as u8).to_string();
                entry
            })
            .collect();
        assert!(favorites
            .prepare_test(pending_run(), Some(&folder), None, None, None)
            .unwrap_err()
            .contains("10000"));
    }

    #[test]
    fn completed_retest_matches_ids_and_preserves_edits_dates_and_other_folders() {
        let mut favorites = FavoriteLibrary::default();
        let first = favorites.folders[0].id.clone();
        let second = favorites.folders[1].id.clone();
        let third = favorites.folders[2].id.clone();
        let run = sample_run();
        let ip = run.results[0].ip.clone();
        favorites.save_snapshot(&first, &run, &ip, "old").unwrap();
        favorites
            .save_snapshot(&second, &run, &ip, "other")
            .unwrap();
        let id = favorites.entries[0].id.clone();
        let saved_at = favorites.entries[0].saved_at.clone();
        let other = serde_json::to_value(&favorites.entries[1]).unwrap();
        let (mut job, _) = favorites
            .prepare_test(pending_run(), None, Some(&id), None, None)
            .unwrap();
        favorites
            .update_entry(&id, &third, "edited during test")
            .unwrap();
        job.run.status = "completed".into();
        job.run.results[0].attempts = 1;
        job.run.results[0].download_mbps = 99.0;
        favorites.apply_test_results(&job);
        let entry = &favorites.entries[0];
        assert_eq!(entry.id, id);
        assert_eq!(entry.folder_id, third);
        assert_eq!(entry.note, "edited during test");
        assert_eq!(entry.saved_at, saved_at);
        assert_eq!(entry.result.download_mbps, 99.0);
        assert!(entry.targeted);
        assert_eq!(serde_json::to_value(&favorites.entries[1]).unwrap(), other);
        favorites.delete_entry(&id).unwrap();
        favorites.apply_test_results(&job);
        assert_eq!(favorites.entries.len(), 1);
    }

    #[test]
    fn cancelled_retest_retains_unattempted_measurements_but_saves_failures_and_manual_placeholder()
    {
        let mut favorites = FavoriteLibrary::default();
        let folder = favorites.folders[0].id.clone();
        let mut run = sample_run();
        favorites
            .save_snapshot(&folder, &run, "104.16.1.1", "keep")
            .unwrap();
        run.results[0].ip = "104.16.1.2".into();
        favorites
            .save_snapshot(&folder, &run, "104.16.1.2", "failed")
            .unwrap();
        let original = serde_json::to_value(&favorites.entries[0]).unwrap();
        let (mut job, _) = favorites
            .prepare_test(pending_run(), Some(&folder), None, None, None)
            .unwrap();
        job.run.results[0].exclusion_reason = Some("测试已停止，验证或下载复测未完成".into());
        job.run.results[1].exclude(ExclusionCode::TcpConnect, "TCP 连接超时");
        job.interrupt("cancelled");
        favorites.apply_test_results(&job);
        assert_eq!(
            serde_json::to_value(&favorites.entries[0]).unwrap(),
            original
        );
        assert_eq!(favorites.entries[1].run_status, "cancelled");
        assert_eq!(
            favorites.entries[1].result.exclusion_reason.as_deref(),
            Some("TCP 连接超时")
        );
        assert_eq!(
            favorites.entries[1].result.exclusion_code,
            Some(ExclusionCode::TcpConnect)
        );
        let (mut manual, _) = favorites
            .prepare_test(pending_run(), Some(&folder), None, Some("104.16.1.3"), None)
            .unwrap();
        manual.interrupt("cancelled");
        favorites.apply_test_results(&manual);
        assert_eq!(favorites.entries[2].run_status, "cancelled");
        assert_eq!(favorites.entries[2].result.attempts, 0);
    }

    #[test]
    fn completed_download_only_budget_skip_preserves_previous_download_test() {
        let mut library = FavoriteLibrary::default();
        let folder = library.folders[0].id.clone();
        library
            .save_snapshot(&folder, &sample_run(), "104.16.1.1", "keep")
            .unwrap();

        let mut pending = pending_run();
        pending.download_only = true;
        pending.config.download_rounds = 2;
        pending.config.download_budget_enabled = true;
        pending.config.download_budget_mi_b = 1;
        let (mut first, _) = library
            .prepare_test(pending, Some(&folder), None, None, None)
            .unwrap();
        first.run.status = "completed".into();
        first.run.finished_at = Some("2026-10-23T00:02:00Z".into());
        first.run.results[0].download_samples_mbps = vec![80.0, 90.0];
        first.run.results[0].download_mbps = 85.0;
        library.apply_test_results(&first);
        let previous = library.entries[0].download_test.clone().unwrap();
        assert_eq!(previous.result.download_mbps, 85.0);

        let mut pending = pending_run();
        pending.download_only = true;
        pending.config.download_rounds = 2;
        pending.config.download_budget_enabled = true;
        pending.config.download_budget_mi_b = 1;
        let (mut second, _) = library
            .prepare_test(pending, Some(&folder), None, None, None)
            .unwrap();
        second.run.id = "budget-run".into();
        second.run.status = "completed".into();
        second.run.finished_at = Some("2026-10-23T00:03:00Z".into());
        second.run.results[0].exclude(
            ExclusionCode::DownloadBudget,
            "剩余下载预算不足以安排全部复测轮次",
        );
        library.apply_test_results(&second);

        let preserved = library.entries[0].download_test.as_ref().unwrap();
        assert_eq!(preserved.run_id, previous.run_id);
        assert_eq!(preserved.tested_at, previous.tested_at);
        assert_eq!(preserved.result.download_mbps, 85.0);
        assert_eq!(preserved.result.exclusion_code, None);
    }
}
