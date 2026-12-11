//! 启动前镜像预检与 Image Hub 分发。
//!
//! 逐节点检查卡片镜像。管理进程从 Image Hub 读取缺失的镜像，
//! 再通过节点管理的连接加载到目标 Docker。

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::deploy::script::sh_quote;
use crate::deploy::{DeployNode, DeployRuntime};
use crate::error::{ModelinferError, codes};
use crate::ssh::{SshExec, SshTarget};

/// `ensure-images` activity 的 start_to_close 超时（秒）：覆盖多节点大镜像并行拉取的上界
pub const IMAGE_ENSURE_ACTIVITY_TIMEOUT_SECS: u64 = 7200;
/// 节点镜像存在性与架构探测等短命令超时（秒）
const IMAGE_PROBE_TIMEOUT_SECS: u64 = 120;
/// 默认 registry 端口
pub const DEFAULT_IMAGE_HUB_PORT: u16 = 19913;
/// 镜像分发默认节点级并行度（0 = 不限制 / 全部节点并行）
pub const DEFAULT_IMAGE_DISTRIBUTION_CONCURRENCY: usize = 4;

/// image-hub 配置
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageHubConfig {
    /// 管理进程访问 registry 时使用的 host 覆盖
    pub server: String,
    /// 管理进程访问宿主机 registry 的内部地址。
    pub probe_host: String,
    /// registry 端口
    pub port: u16,
    /// 镜像分发节点级并行度（0 = 不限制 / 全部节点并行）
    pub concurrency: usize,
}

impl Default for ImageHubConfig {
    fn default() -> Self {
        Self {
            server: String::new(),
            probe_host: String::new(),
            port: DEFAULT_IMAGE_HUB_PORT,
            concurrency: DEFAULT_IMAGE_DISTRIBUTION_CONCURRENCY,
        }
    }
}

impl ImageHubConfig {
    pub fn new(server: impl Into<String>, port: u16) -> Self {
        Self {
            server: server.into(),
            probe_host: String::new(),
            port: if port == 0 { DEFAULT_IMAGE_HUB_PORT } else { port },
            concurrency: DEFAULT_IMAGE_DISTRIBUTION_CONCURRENCY,
        }
    }

    /// 覆盖节点级并行度（0 = 不限制）
    pub fn with_concurrency(mut self, concurrency: usize) -> Self {
        self.concurrency = concurrency;
        self
    }

    /// hub 存在性检查使用的基地址（同宿主默认 `127.0.0.1`）
    pub fn registry_base(&self) -> String {
        let host = [&self.server, &self.probe_host].into_iter()
            .map(|host| host.trim()).find(|host| !host.is_empty()).unwrap_or("127.0.0.1");
        format!("http://{}:{}", host, self.port)
    }
}

/// 实际并行度（纯函数）：配置 `0` = 不限制（取节点数，至少 1）；否则 `max(1)` 且不超过节点数
pub fn effective_concurrency(configured: usize, total_nodes: usize) -> usize {
    let total = total_nodes.max(1);
    if configured == 0 {
        total
    } else {
        configured.max(1).min(total)
    }
}

/// 归一后的镜像引用
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageRef {
    /// 卡片中的原始声明
    pub raw: String,
    /// 归一仓库名（含 registry host，如 `docker.io/library/alpine`）
    pub repository: String,
    /// tag（缺省 `latest`）
    pub tag: String,
    /// 声明的适用架构（空 = 通用）
    pub arch: String,
}

impl ImageRef {
    /// 上游完整引用 `<repository>:<tag>`
    pub fn full(&self) -> String {
        format!("{}:{}", self.repository, self.tag)
    }
}

/// 归一 CPU 架构（`aarch64`→`arm64`、`x86_64`→`amd64`；其余小写原样）
pub fn normalize_arch(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" => "arm64".to_string(),
        "x86_64" | "amd64" | "x86-64" => "amd64".to_string(),
        other => other.to_string(),
    }
}

/// 归一镜像引用，返回 `(repository, tag)`
///
/// - 缺省 registry `docker.io`；单段名补 `library/`；tag 缺省 `latest`；
/// - 不支持 `@digest`。
pub fn normalize_image_ref(raw: &str) -> Result<(String, String), ModelinferError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(invalid_image(raw, "镜像引用为空"));
    }
    if s.contains('@') || s.chars().any(char::is_whitespace) {
        return Err(invalid_image(raw, "不支持 @digest 或含空白"));
    }

    // 解析 tag（`:tag` 且冒号后无 `/`）
    let (name_part, tag) = match s.rsplit_once(':') {
        Some((name, after)) if !after.contains('/') => (name.to_string(), after.to_string()),
        _ => (s.to_string(), "latest".to_string()),
    };
    if name_part.is_empty() || !tag.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        || tag.is_empty()
        || tag.len() > 128
    {
        return Err(invalid_image(raw, "镜像 tag 非法"));
    }

    // registry / repo
    let (registry, repo) = match name_part.split_once('/') {
        Some((first, rest)) => {
            if first.is_empty() || rest.is_empty() {
                return Err(invalid_image(raw, "镜像名路径非法"));
            }
            let first_lc = first.to_ascii_lowercase();
            if first.contains('.') || first.contains(':') || first_lc == "localhost" {
                (first_lc, rest.to_string())
            } else {
                ("docker.io".to_string(), name_part.clone())
            }
        }
        None => ("docker.io".to_string(), format!("library/{name_part}")),
    };

    if repo.starts_with('/')
        || repo.ends_with('/')
        || repo.contains("..")
        || repo.contains("//")
        || !repo
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '/' | '-'))
    {
        return Err(invalid_image(raw, "镜像仓库名非法"));
    }

    Ok((format!("{registry}/{repo}"), tag))
}

fn invalid_image(raw: &str, why: &str) -> ModelinferError {
    ModelinferError::new(codes::MANIFEST_INVALID, format!("镜像引用非法（{why}）: {raw}"))
}

/// 从卡片 `manifest.images` 原始条目解析指定架构下的镜像列表（纯函数）
///
/// 成员为字符串（全架构通用）或对象 `{ name, arch? }`；`arch` 缺省表示通用，
/// 否则仅在归一后与目标架构一致时纳入。
pub fn images_for_arch(raw_images: &[Value], arch: &str) -> Result<Vec<ImageRef>, ModelinferError> {
    let target = normalize_arch(arch);
    let mut out = Vec::new();
    for item in raw_images {
        let (raw_name, item_arch) = match item {
            Value::String(s) => (s.clone(), String::new()),
            Value::Object(map) => {
                let name = map
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid_image("(object)", "对象成员缺少 name"))?
                    .to_string();
                let a = map
                    .get("arch")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                (name, a)
            }
            other => {
                return Err(ModelinferError::new(
                    codes::MANIFEST_INVALID,
                    format!("manifest.images 成员必须是字符串或对象: {other}"),
                ));
            }
        };
        if !item_arch.trim().is_empty() && normalize_arch(&item_arch) != target {
            continue;
        }
        let (repository, tag) = normalize_image_ref(&raw_name)?;
        out.push(ImageRef {
            raw: raw_name,
            repository,
            tag,
            arch: item_arch,
        });
    }
    Ok(out)
}

/// 取 `manifest.images` 原始数组（缺失 / 非法时返回错误）
pub fn manifest_images(manifest: &Value) -> Result<Vec<Value>, ModelinferError> {
    match manifest.get("images") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items.clone()),
        Some(_) => Err(ModelinferError::new(
            codes::MANIFEST_INVALID,
            "manifest.images 必须是数组",
        )),
    }
}

/// 生效镜像（纯函数）：运行配置覆盖非空时**整体替换**卡片声明，否则使用卡片声明
///
/// 预检 / 分发（[`ensure_images`]）与生命周期环境变量注入 MUST 使用同一份生效镜像，
/// 保证「分发的镜像」与「卡片看到的镜像」严格一致。
/// 设计见 `specs/docs/design/modelinfer/runtime-overrides.md`。
pub fn effective_images(card_images: &[Value], override_images: &[Value]) -> Vec<Value> {
    if override_images.is_empty() {
        card_images.to_vec()
    } else {
        override_images.to_vec()
    }
}

/// 生效镜像的来源标识：`card` / `override`
pub fn images_source(override_images: &[Value]) -> &'static str {
    if override_images.is_empty() { "card" } else { "override" }
}

/// 解析 `ip route show default` / `ip -j route show default` 输出中的网关
pub fn parse_default_gateway(output: &str) -> Option<String> {
    let trimmed = output.trim();
    if trimmed.starts_with('[') {
        let v: Value = serde_json::from_str(trimmed).ok()?;
        return v
            .as_array()?
            .iter()
            .find_map(|e| e.get("gateway").and_then(Value::as_str))
            .map(str::to_string);
    }
    for line in trimmed.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if let Some(pos) = tokens.iter().position(|t| *t == "via")
            && let Some(gw) = tokens.get(pos + 1)
            && !gw.is_empty()
        {
            return Some((*gw).to_string());
        }
    }
    None
}

mod monitor_download;

#[async_trait]
pub trait ImageDownloadProgress: Send + Sync {
    async fn update(&self, detail: &str);
}

/// Registry lookup, preparation and delivery.
#[async_trait]
pub trait ImageHubClient: Send + Sync {
    /// `HEAD /v2/<repository>/manifests/<tag>`：`Ok(true)` 存在、`Ok(false)` 不存在
    async fn manifest_exists(&self, repository: &str, tag: &str) -> Result<bool, ModelinferError>;
    async fn deliver_image(&self, _ssh: &dyn SshExec, _target: &SshTarget, _image: &str) -> Result<(), ModelinferError> {
        Err(ModelinferError::new(codes::IMAGE_PULL_FAILED, "Image delivery is unavailable"))
    }
    async fn download_image(&self, repository: &str, tag: &str, _progress: Option<&dyn ImageDownloadProgress>) -> Result<(), ModelinferError> {
        Err(ModelinferError::new(codes::MONITOR_IMAGE_UNAVAILABLE,
            format!("Automatic monitor image download is unavailable: {repository}:{tag}")))
    }
}

/// 生产实现（reqwest，registry v2 只读 HEAD）
pub struct RealImageHubClient {
    base: String,
    client: reqwest::Client,
}

impl RealImageHubClient {
    pub fn new(base: impl Into<String>) -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            client,
        }
    }

    pub fn from_config(cfg: &ImageHubConfig) -> Self {
        Self::new(cfg.registry_base())
    }
}

/// registry v2 manifest 的 Accept 头（兼容 docker / OCI 的 index 与 manifest）
const MANIFEST_ACCEPT: &str = "application/vnd.docker.distribution.manifest.v2+json, \
application/vnd.docker.distribution.manifest.list.v2+json, \
application/vnd.oci.image.manifest.v1+json, \
application/vnd.oci.image.index.v1+json";

#[async_trait]
impl ImageHubClient for RealImageHubClient {
    async fn deliver_image(&self, ssh: &dyn SshExec, target: &SshTarget, image: &str) -> Result<(), ModelinferError> {
        crate::image_delivery::deliver_cached(ssh, target, image, &self.base).await
    }

    async fn download_image(&self, repository: &str, tag: &str, progress: Option<&dyn ImageDownloadProgress>) -> Result<(), ModelinferError> {
        let api = std::env::var("MODELINFER_IMAGE_HUB_API_URL").map_err(|_| ModelinferError::new(
            codes::MONITOR_IMAGE_UNAVAILABLE, "Monitoring image download API is not configured"))?;
        tokio::time::timeout(Duration::from_secs(3600), self.download_monitor_image(&api, repository, tag, progress))
            .await.map_err(|_| ModelinferError::new(codes::MONITOR_PULL_FAILED,
                "Monitoring image preparation timed out; redeploy to resume the active transfer"))?
    }

    async fn manifest_exists(&self, repository: &str, tag: &str) -> Result<bool, ModelinferError> {
        let url = format!("{}/v2/{}/manifests/{}", self.base, repository, tag);
        let resp = self
            .client
            .head(&url)
            .header("Accept", MANIFEST_ACCEPT)
            .send()
            .await
            .map_err(|e| {
                ModelinferError::new(
                    codes::IMAGE_HUB_UNREACHABLE,
                    format!("image-hub registry 不可达 {url}: {e}"),
                )
            })?;
        match resp.status().as_u16() {
            200..=299 => Ok(true),
            404 => Ok(false),
            other => Err(ModelinferError::new(
                codes::IMAGE_HUB_UNREACHABLE,
                format!("image-hub registry 返回异常状态 {other}: {url}"),
            )),
        }
    }
}

/// 测试替身
#[derive(Default)]
pub struct MockImageHubClient {
    /// 存在的镜像（`repository:tag`）
    pub existing: Vec<String>,
    /// 模拟 registry 不可达
    pub fail: bool,
    pub calls: Mutex<Vec<String>>,
}

impl MockImageHubClient {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_existing(mut self, images: &[&str]) -> Self {
        self.existing = images.iter().map(|s| (*s).to_string()).collect();
        self
    }
    pub fn failing() -> Self {
        Self {
            fail: true,
            ..Self::default()
        }
    }
    pub fn recorded_calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl ImageHubClient for MockImageHubClient {
    async fn manifest_exists(&self, repository: &str, tag: &str) -> Result<bool, ModelinferError> {
        self.calls.lock().unwrap().push(format!("{repository}:{tag}"));
        if self.fail {
            return Err(ModelinferError::new(
                codes::IMAGE_HUB_UNREACHABLE,
                "mock registry 不可达",
            ));
        }
        Ok(self.existing.iter().any(|e| e == &format!("{repository}:{tag}")))
    }
}

/// 单次拉取记录
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImagePullRecord {
    pub node: String,
    pub image: String,
    pub ok: bool,
    pub message: String,
}

/// 镜像预检 / 分发报告
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageEnsureReport {
    pub node_count: usize,
    pub image_count: usize,
    /// 预检时缺失镜像的节点数
    pub nodes_missing: usize,
    /// 实际执行的拉取记录
    pub pulls: Vec<ImagePullRecord>,
}

/// 只读资源检查结果；节点索引保持调用方顺序，供后续分发复用。
struct ImageAvailability {
    probed: Vec<(usize, usize, Vec<ImageRef>)>,
    unavailable: Vec<String>,
}

/// 只读检查：节点本地已存在或 image-hub 可分发即视为可用，不拉取或修改节点。
pub async fn unavailable_images(
    ssh: &dyn SshExec,
    hub: &dyn ImageHubClient,
    nodes: &[&DeployNode],
    manifest_images: &[Value],
    cfg: &ImageHubConfig,
) -> Result<Vec<String>, ModelinferError> {
    Ok(check_image_availability(ssh, hub, nodes, manifest_images, cfg.concurrency).await?.unavailable)
}

async fn check_image_availability(
    ssh: &dyn SshExec,
    hub: &dyn ImageHubClient,
    nodes: &[&DeployNode],
    manifest_images: &[Value],
    concurrency: usize,
) -> Result<ImageAvailability, ModelinferError> {
    if manifest_images.is_empty() {
        return Ok(ImageAvailability { probed: Vec::new(), unavailable: Vec::new() });
    }
    let concurrency = effective_concurrency(concurrency, nodes.len());
    // 说明：本函数被 Temporal `#[activities]` 宏包裹，宏生成的 `BoxFuture<'static, _>` 会对
    // 内部「返回 future 的闭包」施加过强的 HRTB 约束（"implementation of FnOnce is not
    // general enough"）。因此这里刻意**不使用闭包**，改为普通 `for` 循环构建 future 集合，
    // 再交给 `buffer_unordered` 并发执行。

    // 阶段 1：节点并行——探测架构 → 过滤镜像 → 检查存在性
    let mut probe_futs = Vec::with_capacity(nodes.len());
    for (idx, node) in nodes.iter().enumerate() {
        probe_futs.push(async move {
            let (count, missing) = probe_node(ssh, node, manifest_images).await?;
            Ok::<_, ModelinferError>((idx, count, missing))
        });
    }
    let mut probed: Vec<(usize, usize, Vec<ImageRef>)> = Vec::with_capacity(nodes.len());
    {
        let mut stream = stream::iter(probe_futs).buffer_unordered(concurrency);
        while let Some(res) = stream.next().await {
            probed.push(res?);
        }
    }
    probed.sort_by_key(|(idx, _, _)| *idx);
    // 阶段 2：去重缺失镜像 → 并行确认 image-hub 存在性；任一 hub 无 → 中止且不拉取
    let unique_missing = unique_missing_images(&probed);
    let mut hub_futs = Vec::with_capacity(unique_missing.len());
    for (idx, img) in unique_missing.iter().enumerate() {
        hub_futs.push(async move {
            let exists = hub.manifest_exists(&img.repository, &img.tag).await?;
            Ok::<_, ModelinferError>((idx, exists))
        });
    }
    let mut hub_checked: Vec<(usize, bool)> = Vec::with_capacity(unique_missing.len());
    {
        let mut stream = stream::iter(hub_futs).buffer_unordered(concurrency);
        while let Some(res) = stream.next().await {
            hub_checked.push(res?);
        }
    }
    hub_checked.sort_by_key(|(idx, _)| *idx);
    let mut hub_missing: Vec<String> = Vec::new();
    for (idx, exists) in &hub_checked {
        if !*exists {
            hub_missing.push(unique_missing[*idx].full());
        }
    }
    Ok(ImageAvailability { probed, unavailable: hub_missing })
}

/// 逐节点执行 `ensure_images`（**节点间并行**、节点内镜像串行）
///
/// 前置：`rt` 已加载（含 `manifest_images` / 节点 / workdir）。
///
/// 并行度取 `cfg.concurrency`（`0` = 不限制，见 [`effective_concurrency`]）；四个阶段
/// （预检 / hub 存在性判定 / 拉取 / 复检）均按节点或镜像并行，任一节点失败即取消其余在途任务。
/// `report.pulls` 按节点台账顺序（`ordered_nodes`）输出，与并行完成顺序无关。
pub async fn ensure_images(
    ssh: &dyn SshExec,
    hub: &dyn ImageHubClient,
    rt: &DeployRuntime,
    cfg: &ImageHubConfig,
) -> Result<ImageEnsureReport, ModelinferError> {
    let mut report = ImageEnsureReport {
        node_count: rt.nodes.len(),
        ..Default::default()
    };
    if rt.manifest_images.is_empty() {
        return Ok(report);
    }

    let nodes = rt.ordered_nodes();
    let concurrency = effective_concurrency(cfg.concurrency, nodes.len());

    let availability = check_image_availability(
        ssh, hub, &nodes, &rt.manifest_images, concurrency,
    ).await?;
    let probed = availability.probed;
    let hub_missing = availability.unavailable;
    let (max_images, missing_nodes) = probe_stats(&probed);
    report.image_count = max_images;
    report.nodes_missing = missing_nodes;
    if !hub_missing.is_empty() {
        return Err(ModelinferError::new(
            codes::IMAGE_NOT_AVAILABLE,
            format!(
                "以下镜像在节点与 image-hub 上均不存在，已中止启动: {}",
                hub_missing.join(", ")
            ),
        ));
    }

    let mut pull_futs = Vec::new();
    for (idx, _, missing) in &probed {
        if missing.is_empty() {
            continue;
        }
        let node = nodes[*idx];
        pull_futs.push(async move {
            let records = pull_node(ssh, hub, node, missing).await?;
            Ok::<_, ModelinferError>((*idx, records))
        });
    }
    let mut pulled: Vec<(usize, Vec<ImagePullRecord>)> = Vec::new();
    {
        let mut stream = stream::iter(pull_futs).buffer_unordered(concurrency);
        while let Some(res) = stream.next().await {
            pulled.push(res?);
        }
    }
    pulled.sort_by_key(|(idx, _)| *idx);
    for (_, records) in pulled {
        report.pulls.extend(records);
    }

    // 阶段 4：节点并行复检；任一仍缺失 → 失败
    let mut recheck_futs = Vec::new();
    for (idx, _, missing) in probed.iter() {
        if missing.is_empty() {
            continue;
        }
        let node = nodes[*idx];
        recheck_futs.push(async move {
            recheck_node(ssh, node, missing).await?;
            Ok::<_, ModelinferError>(*idx)
        });
    }
    {
        let mut stream = stream::iter(recheck_futs).buffer_unordered(concurrency);
        while let Some(res) = stream.next().await {
            res?;
        }
    }

    Ok(report)
}

/// 预检统计：`(各节点适用镜像数上限, 缺失节点数)`
fn probe_stats(probed: &[(usize, usize, Vec<ImageRef>)]) -> (usize, usize) {
    let mut max_images = 0usize;
    let mut missing_nodes = 0usize;
    for (_, count, missing) in probed {
        if *count > max_images {
            max_images = *count;
        }
        if !missing.is_empty() {
            missing_nodes += 1;
        }
    }
    (max_images, missing_nodes)
}

/// 去重缺失镜像（按 `repository:tag` 归一；保留首次出现顺序）
fn unique_missing_images(probed: &[(usize, usize, Vec<ImageRef>)]) -> Vec<ImageRef> {
    let mut out: Vec<ImageRef> = Vec::new();
    for (_, _, missing) in probed {
        for img in missing {
            let full = img.full();
            let mut exists = false;
            for seen in &out {
                if seen.full() == full {
                    exists = true;
                    break;
                }
            }
            if !exists {
                out.push(img.clone());
            }
        }
    }
    out
}

/// 单节点预检：架构探测 → 按架构过滤镜像 → 逐镜像检查本地存在性
///
/// 返回 `(该节点适用的镜像数, 缺失镜像列表)`；节点内镜像检查串行。
async fn probe_node(
    ssh: &dyn SshExec,
    node: &DeployNode,
    manifest_images: &[Value],
) -> Result<(usize, Vec<ImageRef>), ModelinferError> {
    let arch = node_arch(ssh, node).await?;
    let images = images_for_arch(manifest_images, &arch)?;
    let count = images.len();
    let mut missing = Vec::new();
    for img in &images {
        if !image_present(ssh, &target_of(node), &img.full()).await? {
            missing.push(img.clone());
        }
    }
    Ok((count, missing))
}

/// 单节点内按清单顺序加载镜像，节点间的并发由调用方限制。
async fn pull_node(
    ssh: &dyn SshExec,
    hub: &dyn ImageHubClient,
    node: &DeployNode,
    missing: &[ImageRef],
) -> Result<Vec<ImagePullRecord>, ModelinferError> {
    let target = target_of(node);
    let mut records = Vec::with_capacity(missing.len());
    for img in missing {
        let full = img.full();
        hub.deliver_image(ssh, &target, &full).await.map_err(|_| ModelinferError::new(
            codes::IMAGE_PULL_FAILED,
            format!("无法通过节点管理连接将 Image Hub 镜像 {full} 加载到节点 {}", node.host),
        ))?;
        records.push(ImagePullRecord {
            node: node.host.clone(),
            image: full,
            ok: true,
            message: "Image loaded via managed node connection".into(),
        });
    }
    Ok(records)
}

/// 单节点复检：逐镜像确认本地存在性（节点内串行）
async fn recheck_node(
    ssh: &dyn SshExec,
    node: &DeployNode,
    missing: &[ImageRef],
) -> Result<(), ModelinferError> {
    for img in missing {
        if !image_present(ssh, &target_of(node), &img.full()).await? {
            return Err(ModelinferError::new(
                codes::IMAGE_PULL_FAILED,
                format!("节点 {} 拉取后仍缺少镜像 {}", node.host, img.full()),
            ));
        }
    }
    Ok(())
}

async fn node_arch(ssh: &dyn SshExec, node: &DeployNode) -> Result<String, ModelinferError> {
    let out = ssh
        .run_with_timeout(&target_of(node), "uname -m", Duration::from_secs(IMAGE_PROBE_TIMEOUT_SECS))
        .await?;
    if !out.success() {
        return Err(ModelinferError::new(
            codes::NODE_SCAN_FAILED,
            format!("节点 {} 获取架构失败: {}", node.host, out.stderr.trim()),
        ));
    }
    Ok(normalize_arch(&out.stdout))
}

/// 镜像是否存在于节点本地（`pub(crate)`：供监控镜像分发复用）
pub(crate) async fn image_present(
    ssh: &dyn SshExec,
    target: &SshTarget,
    image: &str,
) -> Result<bool, ModelinferError> {
    let cmd = format!("docker image inspect {} >/dev/null 2>&1", sh_quote(image));
    let out = ssh
        .run_with_timeout(target, &cmd, Duration::from_secs(IMAGE_PROBE_TIMEOUT_SECS))
        .await?;
    Ok(out.success())
}

/// 节点 SSH 目标（`pub(crate)`：供监控镜像分发复用）
pub(crate) fn target_of(node: &DeployNode) -> SshTarget {
    if node.auth_method == "local" {
        return SshTarget::local(node.host.clone());
    }
    SshTarget::from_credentials(
        node.host.clone(),
        node.port,
        node.user.clone(),
        &node.auth_method,
        &node.password,
        &node.ssh_key,
    ).with_sudo_password(&node.sudo_password)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use serde_json::json;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// 模拟节点：维护各节点本地镜像集合，支持镜像探测及模拟加载
    /// （拉取即把镜像加入集合），用于验证「预检 → 拉取 → 复检」闭环。
    ///
    /// `pull_delay` 用于让并发拉取可观测：单次 pull 在改动镜像集合前 `sleep`，使
    /// `buffer_unordered` 的多个节点任务真正重叠；`max_active_pulls` 记录峰值并发。
    #[derive(Default)]
    struct FakeNodeSsh {
        images: Mutex<BTreeMap<String, BTreeSet<String>>>,
        calls: Mutex<Vec<String>>,
        uploads: Mutex<Vec<String>>,
        pull_calls: Mutex<Vec<(String, String)>>,
        arch: Mutex<String>,
        available: AtomicBool,
        pull_fail: AtomicBool,
        /// 按主机设置的 pull 延迟（毫秒）；`"*"` 表示全局默认
        pull_delay_ms: Mutex<BTreeMap<String, u64>>,
        active_pulls: AtomicUsize,
        max_active_pulls: AtomicUsize,
    }

    impl FakeNodeSsh {
        fn new() -> Self {
            Self {
                arch: Mutex::new("aarch64".into()),
                available: AtomicBool::new(true),
                ..Self::default()
            }
        }
        fn with_image(self, host: &str, image: &str) -> Self {
            self.images
                .lock()
                .unwrap()
                .entry(host.to_string())
                .or_default()
                .insert(image.to_string());
            self
        }
        fn with_arch(self, arch: &str) -> Self {
            *self.arch.lock().unwrap() = arch.to_string();
            self
        }
        fn failing_pull(self) -> Self {
            self.pull_fail.store(true, Ordering::SeqCst);
            self
        }
        /// 设置全局 pull 延迟（毫秒），使并发拉取可观测
        fn with_pull_delay(self, ms: u64) -> Self {
            self.pull_delay_ms.lock().unwrap().insert("*".to_string(), ms);
            self
        }
        /// 按主机设置 pull 延迟（毫秒），用于构造「完成顺序与台账顺序相反」的场景
        fn with_pull_delay_for(self, host: &str, ms: u64) -> Self {
            self.pull_delay_ms.lock().unwrap().insert(host.to_string(), ms);
            self
        }
        /// 峰值并发拉取数
        fn max_active_pulls(&self) -> usize {
            self.max_active_pulls.load(Ordering::SeqCst)
        }
        fn pull_calls(&self) -> Vec<(String, String)> {
            self.pull_calls.lock().unwrap().clone()
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    /// 提取命令中的单引号参数
    fn quoted(cmd: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = cmd;
        while let Some(start) = rest.find('\'') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('\'') else { break };
            out.push(after[..end].to_string());
            rest = &after[end + 1..];
        }
        out
    }

    #[async_trait]
    impl SshExec for FakeNodeSsh {
        async fn run(
            &self,
            target: &SshTarget,
            cmd: &str,
        ) -> Result<crate::ssh::SshOutput, ModelinferError> {
            if !self.available.load(Ordering::SeqCst) {
                return Err(ModelinferError::new(codes::SSH_CONNECT_FAILED, "mock 不可达"));
            }
            self.calls.lock().unwrap().push(format!("{}:{}", target.host, cmd));
            let ok = |stdout: &str| crate::ssh::SshOutput {
                exit_code: 0,
                stdout: stdout.into(),
                stderr: String::new(),
            };
            let fail = |stdout: &str| crate::ssh::SshOutput {
                exit_code: 1,
                stdout: stdout.into(),
                stderr: "mock fail".into(),
            };
            if cmd.starts_with("uname -m") {
                return Ok(ok(&format!("{}\n", self.arch.lock().unwrap())));
            }
            if cmd.contains("docker image inspect") {
                let q = quoted(cmd);
                let image = q.first().cloned().unwrap_or_default();
                let present = self
                    .images
                    .lock()
                    .unwrap()
                    .get(&target.host)
                    .map(|s| s.contains(&image))
                    .unwrap_or(false);
                return Ok(if present { ok("") } else { fail("") });
            }
            Ok(ok(""))
        }

        async fn upload(
            &self,
            target: &SshTarget,
            _local: &std::path::Path,
            remote: &str,
        ) -> Result<(), ModelinferError> {
            if !self.available.load(Ordering::SeqCst) {
                return Err(ModelinferError::new(codes::SSH_CONNECT_FAILED, "mock 不可达"));
            }
            self.uploads
                .lock()
                .unwrap()
                .push(format!("{}:{}", target.host, remote));
            Ok(())
        }
    }

    struct TestImageHub<'a> {
        lookup: &'a MockImageHubClient,
        node_connection: &'a FakeNodeSsh,
    }

    #[async_trait]
    impl ImageHubClient for TestImageHub<'_> {
        async fn manifest_exists(&self, repository: &str, tag: &str) -> Result<bool, ModelinferError> {
            self.lookup.manifest_exists(repository, tag).await
        }

        async fn deliver_image(&self, _: &dyn SshExec, target: &SshTarget, image: &str) -> Result<(), ModelinferError> {
            let connection = self.node_connection;
            connection.pull_calls
                .lock()
                .unwrap()
                .push((target.host.clone(), image.to_owned()));
            // 并发可观测：进入 pull 即计入活跃数并记录峰值；sleep 让多个节点任务真正重叠
            let active = connection.active_pulls.fetch_add(1, Ordering::SeqCst) + 1;
            connection.max_active_pulls.fetch_max(active, Ordering::SeqCst);
            let delay = {
                let map = connection.pull_delay_ms.lock().unwrap();
                map.get(&target.host)
                    .or_else(|| map.get("*"))
                    .copied()
                    .unwrap_or(0)
            };
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            let failed = connection.pull_fail.load(Ordering::SeqCst);
            if !failed {
                connection.images
                    .lock()
                    .unwrap()
                    .entry(target.host.clone())
                    .or_default()
                    .insert(image.to_owned());
            }
            connection.active_pulls.fetch_sub(1, Ordering::SeqCst);
            if failed {
                return Err(ModelinferError::new(codes::IMAGE_PULL_FAILED, "mock transfer failed"));
            }
            Ok(())
        }
    }

    fn node(id: &str, host: &str) -> DeployNode {
        DeployNode {
            id: id.into(),
            name: id.into(),
            host: host.into(),
            port: 22,
            user: "root".into(),
            auth_method: "password".into(),
            password: "x".into(),
            ssh_key: String::new(),
            sudo_password: String::new(),
            hostname: id.into(),
            socket_ifname: "eth0".into(),
            ib_hca: String::new(),
            arch: "amd64".into(),
            fscache: false,
            role: "head".into(),
        }
    }

    fn runtime(nodes: Vec<DeployNode>, images: Vec<Value>) -> DeployRuntime {
        DeployRuntime {
            deployment_id: "d".into(),
            name: "n".into(),
            nodes,
            head_ip: String::new(),
            nodes_map: String::new(),
            card_id: "c".into(),
            weight_id: "w".into(),
            card_weight_id: String::new(),
            weight_overridden: false,
            weight_source: "hf".into(),
            model_path: "/data/w".into(),
            model_hub_root: "/data".into(),
            local_model_path: "/host/data/w".into(),
            local_model_hub_root: "/host/data".into(),
            serve_port: 8000,
            serve_api_key: "k".into(),
            serve_model_name: "w".into(),
            configs: Default::default(),
            extra_env: Default::default(),
            lifecycle: Default::default(),
            lifecycle_order: Default::default(),
            lifecycle_timeout: Default::default(),
            workdir: "/opt/modelinfer/deployments/d".into(),
            mount_dir: "/mnt/model_hub".into(),
            nfs: crate::nfs::NfsResolveResult::not_mounted(),
            package_path: String::new(),
            manifest_images: images,
            images_source: "card".into(),
            serve_url_prefix: "/v1".into(),
        }
    }

    #[test]
    fn normalize_image_ref_variants() {
        assert_eq!(
            normalize_image_ref("swr.cn-southwest-2.myhuaweicloud.com/ictrek/vllm-openai:glm-5.3-flash-gb10").unwrap(),
            (
                "swr.cn-southwest-2.myhuaweicloud.com/ictrek/vllm-openai".to_string(),
                "glm-5.3-flash-gb10".to_string()
            )
        );
        // 单段名补 library/，缺省 docker.io + latest
        assert_eq!(
            normalize_image_ref("alpine").unwrap(),
            ("docker.io/library/alpine".to_string(), "latest".to_string())
        );
        // 两段名无 registry → docker.io
        assert_eq!(
            normalize_image_ref("vllm/vllm-openai:nightly").unwrap(),
            ("docker.io/vllm/vllm-openai".to_string(), "nightly".to_string())
        );
        // 端口形式的 registry
        assert_eq!(
            normalize_image_ref("127.0.0.1:5000/foo/bar:1").unwrap(),
            ("127.0.0.1:5000/foo/bar".to_string(), "1".to_string())
        );
        // 非法
        assert!(normalize_image_ref("").is_err());
        assert!(normalize_image_ref("a@sha256:deadbeef").is_err());
        assert!(normalize_image_ref("Foo/Bar:tag").is_err());
    }

    #[test]
    fn images_for_arch_filters() {
        let raw = vec![
            json!("docker.io/library/alpine:3"),
            json!({"name": "reg.example/x:arm", "arch": "arm64"}),
            json!({"name": "reg.example/y:amd", "arch": "amd64"}),
        ];
        let arm = images_for_arch(&raw, "aarch64").unwrap();
        assert_eq!(arm.len(), 2);
        assert!(arm.iter().any(|i| i.full() == "docker.io/library/alpine:3"));
        assert!(arm.iter().any(|i| i.full() == "reg.example/x:arm"));

        let amd = images_for_arch(&raw, "x86_64").unwrap();
        assert_eq!(amd.len(), 2);
        assert!(amd.iter().any(|i| i.full() == "reg.example/y:amd"));
    }

    #[test]
    fn effective_images_and_source() {
        let card = vec![json!("a:1"), json!("b:2")];
        let over = vec![json!("c:3")];
        // 空覆盖 → 卡片声明
        assert_eq!(effective_images(&card, &[]), card);
        assert_eq!(images_source(&[]), "card");
        // 非空覆盖 → 整体替换（不合并）
        assert_eq!(effective_images(&card, &over), over);
        assert_eq!(images_source(&over), "override");
        // 空卡片 + 空覆盖
        assert!(effective_images(&[], &[]).is_empty());
    }

    #[test]
    fn manifest_images_parse() {
        assert!(manifest_images(&json!({})).unwrap().is_empty());
        assert_eq!(manifest_images(&json!({"images": ["a"]})).unwrap().len(), 1);
        assert!(manifest_images(&json!({"images": "a"})).is_err());
    }

    #[test]
    fn parse_gateway_plain_and_json() {
        assert_eq!(
            parse_default_gateway("default via 10.10.11.90 dev br0 proto dhcp metric 100\n"),
            Some("10.10.11.90".to_string())
        );
        assert_eq!(
            parse_default_gateway(
                r#"[{"dst":"default","gateway":"192.168.8.254","dev":"wlP9s9","prefsrc":"192.168.8.74"}]"#
            ),
            Some("192.168.8.254".to_string())
        );
        assert_eq!(parse_default_gateway(""), None);
    }

    #[tokio::test]
    async fn preflight_collects_all_missing_images_without_pulling() {
        let nodes = [node("n1", "10.0.0.1"), node("n2", "10.0.0.2")];
        let ssh = FakeNodeSsh::new()
            .with_image("10.0.0.1", "docker.io/library/alpine:latest")
            .with_image("10.0.0.1", "reg.example/local:1")
            .with_image("10.0.0.2", "reg.example/local:1");
        let hub = MockImageHubClient::new().with_existing(&["reg.example/ready:1"]);
        let images = vec![
            json!("alpine"), json!("docker.io/library/alpine:latest"),
            json!("reg.example/local:1"), json!("reg.example/ready:1"),
            json!({"name": "reg.example/arm:1", "arch": "arm64"}),
            json!({"name": "reg.example/amd:1", "arch": "amd64"}),
        ];
        let missing = unavailable_images(&ssh, &hub, &[&nodes[0], &nodes[1]], &images, &ImageHubConfig::new("hub.local", 36113))
            .await.unwrap();
        assert_eq!(missing, ["reg.example/arm:1", "docker.io/library/alpine:latest"]);
        let mut calls = hub.recorded_calls();
        calls.sort();
        assert_eq!(calls, ["docker.io/library/alpine:latest", "reg.example/arm:1", "reg.example/ready:1"]);
        assert!(ssh.pull_calls().is_empty());
        assert!(ssh.uploads.lock().unwrap().is_empty());
        assert!(ssh.calls().iter().all(|c| c.contains("uname -m") || c.contains("docker image inspect")));
    }

    #[tokio::test]
    async fn preflight_accepts_local_images_without_requiring_hub() {
        let n = node("n", "10.0.0.1");
        let ssh = FakeNodeSsh::new().with_image("10.0.0.1", "reg.example/local:1");
        let hub = MockImageHubClient::failing();
        assert!(unavailable_images(&ssh, &hub, &[&n], &[json!("reg.example/local:1")], &ImageHubConfig::default())
            .await.unwrap().is_empty());
        assert!(hub.recorded_calls().is_empty());
        let error = unavailable_images(&ssh, &hub, &[&n], &[json!("reg.example/other:1")], &ImageHubConfig::default())
            .await.unwrap_err();
        assert_eq!(error.code, codes::IMAGE_HUB_UNREACHABLE);
    }

    #[tokio::test]
    async fn ensure_images_all_present_is_noop() {
        let rt = runtime(vec![node("n1", "10.10.11.154")], vec![json!("reg.example/x:1")]);
        let ssh = FakeNodeSsh::new().with_image("10.10.11.154", "reg.example/x:1");
        let hub = MockImageHubClient::new();
        let report = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(report.nodes_missing, 0);
        assert!(report.pulls.is_empty());
        // 未触发 hub 查询与拉取
        assert!(hub.recorded_calls().is_empty());
        assert!(ssh.pull_calls().is_empty());
        assert!(ssh.uploads.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn ensure_images_pulls_only_missing_node() {
        let rt = runtime(
            vec![node("n1", "10.10.11.154"), node("n2", "10.10.11.155")],
            vec![json!("reg.example/x:1")],
        );
        let ssh = FakeNodeSsh::new().with_image("10.10.11.154", "reg.example/x:1");
        let hub = MockImageHubClient::new().with_existing(&["reg.example/x:1"]);
        let report = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(report.nodes_missing, 1);
        let pulls = ssh.pull_calls();
        assert_eq!(pulls.len(), 1);
        assert_eq!(pulls[0].0, "10.10.11.155");
        assert_eq!(pulls[0].1, "reg.example/x:1");
        assert_eq!(report.pulls.len(), 1);
        assert!(report.pulls[0].ok);
        // 已存在的 n1 未被拉取
        assert!(!pulls.iter().any(|(h, _)| h == "10.10.11.154"));
    }

    #[tokio::test]
    async fn preflight_and_delivery_work_with_controller_only_registry() {
        let rt = runtime(vec![node("remote", "10.10.11.199")], vec![json!("reg.example/x:1")]);
        let ssh = FakeNodeSsh::new();
        let registry = MockImageHubClient::new().with_existing(&["reg.example/x:1"]);
        let hub = TestImageHub { lookup: &registry, node_connection: &ssh };
        let cfg = ImageHubConfig::default();
        assert_eq!(cfg.registry_base(), "http://127.0.0.1:19913");

        let missing = unavailable_images(&ssh, &hub, &rt.ordered_nodes(), &rt.manifest_images, &cfg)
            .await.unwrap();
        assert!(missing.is_empty());
        assert!(ssh.pull_calls().is_empty());

        let report = ensure_images(&ssh, &hub, &rt, &cfg).await.unwrap();
        assert_eq!(report.nodes_missing, 1);
        assert_eq!(ssh.pull_calls(), [("10.10.11.199".into(), "reg.example/x:1".into())]);
        assert!(ssh.uploads.lock().unwrap().is_empty());
        assert!(ssh.calls().iter().all(|call| call.contains("uname -m") || call.contains("docker image inspect")));
    }

    #[tokio::test]
    #[ignore = "requires a disposable registry and Docker SSH target"]
    async fn cached_deployment_image_is_loaded_through_real_ssh() {
        let fixture = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
        let image = fixture("V_SCHEDULER_TEST_RELAY_IMAGE");
        let cfg = ImageHubConfig::new("127.0.0.1", fixture("V_SCHEDULER_TEST_RELAY_REGISTRY_PORT").parse().unwrap());
        let mut target = node("relay-fixture", "127.0.0.1");
        target.port = fixture("V_SCHEDULER_TEST_RELAY_SSH_PORT").parse().unwrap();
        target.user = fixture("V_SCHEDULER_TEST_RELAY_SSH_USER");
        target.auth_method = "key".into();
        target.password.clear();
        target.ssh_key = std::fs::read_to_string(fixture("V_SCHEDULER_TEST_RELAY_SSH_KEY_FILE")).unwrap();

        let ssh = crate::ssh::RealSshExec::node_manager();
        let hub = RealImageHubClient::from_config(&cfg);
        let runtime = runtime(vec![target], vec![json!(&image)]);
        let report = ensure_images(&ssh, &hub, &runtime, &cfg).await.unwrap();
        assert_eq!(report.nodes_missing, 1, "provide an absent image tag");
        assert_eq!(report.pulls.len(), 1);
        assert_eq!(report.pulls[0].image, image);
        assert!(report.pulls[0].ok);
    }

    #[tokio::test]
    async fn ensure_images_aborts_when_hub_missing() {
        let rt = runtime(vec![node("n1", "10.10.11.154")], vec![json!("reg.example/x:1")]);
        // 节点缺失（无预置镜像）
        let ssh = FakeNodeSsh::new();
        let hub = MockImageHubClient::new(); // 空 = 不存在
        let err = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, codes::IMAGE_NOT_AVAILABLE);
        // 不发起任何拉取
        assert!(ssh.pull_calls().is_empty());
        assert_eq!(hub.recorded_calls(), vec!["reg.example/x:1".to_string()]);
    }

    #[tokio::test]
    async fn ensure_images_hub_unreachable() {
        let rt = runtime(vec![node("n1", "10.10.11.154")], vec![json!("reg.example/x:1")]);
        let ssh = FakeNodeSsh::new();
        let hub = MockImageHubClient::failing();
        let err = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, codes::IMAGE_HUB_UNREACHABLE);
    }

    #[tokio::test]
    async fn ensure_images_pull_failure_is_20729() {
        let rt = runtime(vec![node("n1", "10.10.11.154")], vec![json!("reg.example/x:1")]);
        let ssh = FakeNodeSsh::new().failing_pull();
        let hub = MockImageHubClient::new().with_existing(&["reg.example/x:1"]);
        let err = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, codes::IMAGE_PULL_FAILED);
    }

    #[tokio::test]
    async fn ensure_images_skips_when_no_images_declared() {
        let rt = runtime(vec![node("n1", "10.10.11.154")], vec![]);
        let ssh = FakeNodeSsh::new();
        let hub = MockImageHubClient::new();
        let report = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(report.node_count, 1);
        assert!(ssh.calls().is_empty());
        assert!(hub.recorded_calls().is_empty());
    }

    #[tokio::test]
    async fn ensure_images_filters_by_node_arch() {
        // 卡片仅声明 arm64 镜像；节点为 x86_64 → 不适用 → 无需拉取
        let rt = runtime(
            vec![node("n1", "10.10.11.154")],
            vec![json!({"name": "reg/arm:1", "arch": "arm64"})],
        );
        let ssh = FakeNodeSsh::new().with_arch("x86_64");
        let hub = MockImageHubClient::new();
        let report = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(report.nodes_missing, 0);
        assert!(ssh.pull_calls().is_empty());
        assert!(hub.recorded_calls().is_empty());
    }

    #[test]
    fn effective_concurrency_branches() {
        assert_eq!(effective_concurrency(4, 8), 4);
        assert_eq!(effective_concurrency(0, 8), 8, "0 = 不限制 → 全部节点");
        assert_eq!(effective_concurrency(4, 2), 2, "不超过节点数");
        assert_eq!(effective_concurrency(1, 2), 1);
        assert_eq!(effective_concurrency(0, 0), 1, "无节点时至少 1");
    }

    /// 多节点缺失 → 节点间并行拉取（峰值并发 = min(节点数, 并发度)）
    #[tokio::test]
    async fn ensure_images_pulls_nodes_in_parallel() {
        let rt = runtime(
            vec![
                node("n1", "10.10.11.154"),
                node("n2", "10.10.11.155"),
                node("n3", "10.10.11.156"),
            ],
            vec![json!("reg.example/x:1")],
        );
        let ssh = FakeNodeSsh::new().with_pull_delay(20);
        let hub = MockImageHubClient::new().with_existing(&["reg.example/x:1"]);
        let report = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(), // 默认并发度 4，节点数 3
        )
        .await
        .unwrap();
        assert_eq!(report.pulls.len(), 3);
        assert_eq!(report.nodes_missing, 3);
        assert_eq!(ssh.max_active_pulls(), 3, "三节点应并行拉取");
    }

    /// 并发度 = 1 → 退化为既有串行行为
    #[tokio::test]
    async fn ensure_images_concurrency_one_is_serial() {
        let rt = runtime(
            vec![
                node("n1", "10.10.11.154"),
                node("n2", "10.10.11.155"),
                node("n3", "10.10.11.156"),
            ],
            vec![json!("reg.example/x:1")],
        );
        let ssh = FakeNodeSsh::new().with_pull_delay(10);
        let hub = MockImageHubClient::new().with_existing(&["reg.example/x:1"]);
        let cfg = ImageHubConfig::default().with_concurrency(1);
        let report = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &cfg,
        )
        .await
        .unwrap();
        assert_eq!(report.pulls.len(), 3);
        assert_eq!(ssh.max_active_pulls(), 1, "并发度 1 应退化为串行");
    }

    /// 单节点内多镜像必须串行（不与自身竞争 SSH / 磁盘 / 带宽）
    #[tokio::test]
    async fn ensure_images_serializes_images_within_node() {
        let rt = runtime(
            vec![node("n1", "10.10.11.154")],
            vec![
                json!("reg.example/a:1"),
                json!("reg.example/b:1"),
                json!("reg.example/c:1"),
            ],
        );
        let ssh = FakeNodeSsh::new().with_pull_delay(10);
        let hub = MockImageHubClient::new().with_existing(&[
            "reg.example/a:1",
            "reg.example/b:1",
            "reg.example/c:1",
        ]);
        let report = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(report.pulls.len(), 3);
        assert_eq!(ssh.max_active_pulls(), 1, "单节点内镜像必须串行");
    }

    /// 并行完成顺序与台账顺序相反时，报告仍按台账顺序输出
    #[tokio::test]
    async fn ensure_images_report_preserves_node_order() {
        let rt = runtime(
            vec![node("n1", "10.10.11.154"), node("n2", "10.10.11.155")],
            vec![json!("reg.example/x:1")],
        );
        let ssh = FakeNodeSsh::new()
            .with_pull_delay_for("10.10.11.154", 25)
            .with_pull_delay_for("10.10.11.155", 2);
        let hub = MockImageHubClient::new().with_existing(&["reg.example/x:1"]);
        let report = ensure_images(
            &ssh,
            &TestImageHub { lookup: &hub, node_connection: &ssh },
            &rt,
            &ImageHubConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(report.pulls.len(), 2);
        assert_eq!(report.pulls[0].node, "10.10.11.154", "报告按台账顺序");
        assert_eq!(report.pulls[1].node, "10.10.11.155");
    }
}
