use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum UpstreamAuth {
    #[default]
    Auto,
    Bearer,
    XApiKey,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Upstream {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub role: String,
    pub base_url: String,
    pub model_prefix: String,
    pub api_key: String,
    pub auth_mode: UpstreamAuth,
    pub detected_auth_mode: Option<UpstreamAuth>,
    pub protocol: String,
    pub provider: String,
    pub provider_credentials: Value,
    pub visibility: String,
    pub owner: String,
    pub healthy: bool,
    pub last_error: String,
    pub source: String,
    pub created_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub scheduler: Option<Value>,
    pub async_task: Option<Value>,
}
impl Upstream {
    pub fn effective_auth_mode(&self) -> Option<UpstreamAuth> {
        if self.api_key.is_empty() { return None; }
        Some(match self.auth_mode {
            UpstreamAuth::Auto => self.detected_auth_mode.unwrap_or(if self.protocol == "anthropic" {
                UpstreamAuth::XApiKey
            } else { UpstreamAuth::Bearer }),
            mode => mode,
        })
    }
    pub fn detects_auth(&self) -> bool {
        self.protocol == "anthropic" && !self.api_key.is_empty() && self.auth_mode == UpstreamAuth::Auto
    }

    pub fn is_modelinfer(&self) -> bool {
        self.source == "modelinfer"
            || (self.source == "registered" && self.id.starts_with("registered-modelinfer-"))
    }

    pub fn display_prefix(&self) -> String {
        if self.kind == "cloud" {
            if let Ok(url) = reqwest::Url::parse(&self.base_url) {
                if let Some(host) = url.host_str() {
                    let legacy = host.trim_start_matches("www.").rsplit('.').collect::<Vec<_>>().join(".");
                    if self.prefix() == legacy {
                        return host.to_owned();
                    }
                }
            }
        }
        self.prefix().to_owned()
    }
    pub fn prefix(&self) -> &str {
        if !self.model_prefix.is_empty() {
            &self.model_prefix
        } else if [
            "model-hub",
            "image-studio",
            "v-voice",
            "v-music",
            "ml-server",
        ]
        .contains(&self.source.as_str())
        {
            &self.source
        } else if !self.kind.is_empty() {
            &self.kind
        } else {
            "manual"
        }
    }
    pub fn visible(&self, id: &Identity) -> bool {
        self.visibility != "private"
            || id.admin
            || (!self.owner.is_empty() && self.owner == id.owner)
    }
    pub fn manageable(&self, id: &Identity) -> bool {
        id.admin || (self.source != "ollama-node" && (self.owner.is_empty() || self.owner == id.owner))
    }
    pub fn live(&self) -> bool {
        self.healthy && (self.source=="api" || self.expires_at.is_none_or(|at| at > Utc::now()))
    }
    pub fn converts_chat_endpoint(&self, path: &str) -> bool {
        match path {
            "/messages" => self.chat_only() || self.protocol == "openai",
            "/responses" => self.chat_only(),
            _ => false,
        }
    }
    pub fn chat_only(&self) -> bool {
        ["chat_completions", "ollama", "pi"].contains(&self.protocol.as_str())
            || self.protocol.is_empty() && self.source == "model-hub"
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReasoningControl {
    format: String,
    efforts: std::collections::BTreeMap<String, Option<String>>,
    #[serde(rename = "default", skip_serializing_if = "Option::is_none")]
    default_level: Option<String>,
}

impl ReasoningControl {
    pub fn parse(value: &Value) -> Option<Self> {
        let control: Self = serde_json::from_value(value.clone()).ok()?;
        const FORMATS: &[&str] = &["openai", "deepseek", "openrouter", "together",
            "baseten", "zai", "qwen", "chat-template", "qwen-chat-template", "string-thinking", "ant-ling"];
        const LEVELS: &[&str] = &["off", "on", "minimal", "low", "medium", "high", "xhigh", "max"];
        (FORMATS.contains(&control.format.as_str())
            && control.efforts.keys().any(|level| level != "off")
            && control.efforts.iter().all(|(level, wire)| {
                LEVELS.contains(&level.as_str()) && match wire {
                    Some(value) => (1..=32).contains(&value.len()) && !value.chars().any(|c| c.is_whitespace() || c.is_control()),
                    None => level == "off",
                }
            })
            && control.default_level.as_ref().is_none_or(|level| control.efforts.contains_key(level)))
            .then_some(control)
    }
    pub fn from_ollama(thinking: &Value) -> Option<Self> {
        let levels = thinking["values"].as_array()?;
        fn wire(level: &Value) -> Option<(&str, &str)> {
            match level.as_bool() {
                Some(false) => Some(("off", "none")),
                Some(true) => Some(("on", "medium")),
                None => level.as_str().map(|value| (value, value)),
            }
        }
        let efforts = levels.iter().filter_map(wire)
            .filter(|(level, _)| ["off", "on", "minimal", "low", "medium", "high", "xhigh", "max"].contains(level))
            .collect::<std::collections::BTreeMap<_, _>>();
        let default = wire(&thinking["default"]).map(|(level, _)| level).filter(|level| efforts.contains_key(level));
        Self::parse(&json!({"format":"openai","efforts":efforts,"default":default}))
    }

    pub fn chat_effort(&self, effort: &str) -> Api<Option<&str>> {
        if self.format != "openai" {
            return Err(Failure::new(400, "model requires provider-specific thinking settings through Chat Completions"));
        }
        self.efforts.get(if effort == "none" { "off" } else { effort })
            .or_else(|| self.efforts.values().find(|value| value.as_deref() == Some(effort)))
            .map(Option::as_deref)
            .ok_or_else(|| Failure::new(400, "selected model does not support this reasoning effort"))
    }

}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Model {
    pub id: String,
    pub qualified: String,
    pub upstream_id: String,
    pub kind: String,
    #[serde(deserialize_with = "null_default")]
    pub capabilities: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub endpoints: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_control: Option<ReasoningControl>,
    pub owned_by: String,
    pub metadata_override: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
}
impl Model {
    pub fn display_name(&self, upstream: &Upstream, identity: &Identity) -> String {
        if upstream.visible(identity) && self.qualified == format!("{}/{}", upstream.prefix(), self.id) {
            return format!("{}/{}", upstream.display_prefix(), self.id);
        }
        self.qualified.clone()
    }

    pub fn visible(&self, upstream: &Upstream, identity: &Identity) -> bool {
        if let Some(models) = &identity.key_models {
            if self.visibility.as_deref().unwrap_or(&upstream.visibility)=="private" {
                return (identity.admin || upstream.owner==identity.owner) && models.contains(&format!("{}/{}",upstream.id,self.id));
            }
        }
        match self.visibility.as_deref() {
            Some("public") => true,
            Some("private") => identity.admin || (!upstream.owner.is_empty() && upstream.owner == identity.owner),
            _ => upstream.visible(identity),
        }
    }
}
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct ModelMetadata {
    kind: String,
    pub capabilities: Vec<String>,
    pub endpoints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reasoning_control: Option<ReasoningControl>,
    owned_by: String,
}
pub(super) fn managed_model_metadata(upstream: &Upstream) -> bool {
    matches!(upstream.source.as_str(), "v-voice" | "v-scheduler" | "ollama-node" | "modelinfer" | "image-studio")
}

impl ModelMetadata {
    pub fn from_model(model: &Model) -> Self {
        Self {
            kind: model.kind.clone(),
            capabilities: model.capabilities.clone(),
            endpoints: model.endpoints.clone(),
            reasoning_control: model.reasoning_control.clone(),
            owned_by: model.owned_by.clone(),
        }
    }

    pub fn apply(&self, model: &mut Model, overridden: bool) {
        model.kind.clone_from(&self.kind);
        model.capabilities.clone_from(&self.capabilities);
        model.endpoints.clone_from(&self.endpoints);
        model.reasoning_control.clone_from(&self.reasoning_control);
        model.owned_by.clone_from(&self.owned_by);
        model.metadata_override = overridden;
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Routing {
    pub weight: i64,
    pub max_inflight: usize,
    pub disabled: bool,
    pub direct: bool,
}
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct ModelRouting {
    pub direct: bool,
}
impl Default for Routing {
    fn default() -> Self {
        Self {
            weight: 1,
            max_inflight: 0,
            disabled: false,
            direct: false,
        }
    }
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Disk {
    pub auto: auto::Config,
    pub version: u32,
    pub shares: sharing::Shares,
    pub registration_owners: BTreeMap<String,String>,
    #[serde(deserialize_with = "null_default")]
    pub upstreams: Vec<Upstream>,
    #[serde(deserialize_with = "null_default")]
    pub models: BTreeMap<String, Vec<Model>>,
    #[serde(deserialize_with = "null_default")]
    pub routing: BTreeMap<String, Routing>,
    #[serde(deserialize_with = "null_default")]
    pub model_routing: BTreeMap<String, ModelRouting>,
    pub domain_catalog: BTreeMap<String, String>,
    pub model_domains: BTreeMap<String, Vec<String>>,
    pub registered_metadata: BTreeMap<String, BTreeMap<String, ModelMetadata>>,
    #[serde(deserialize_with = "null_default")]
    pub resources: Vec<Value>,
}
#[derive(Default, Clone)]
pub(super) struct Registry {
    // Trusted runtime snapshot only. Never populate this from registration payloads or disk.
    pub live_deployments: BTreeMap<String, super::ModelinferService>,
    pub auto: auto::Config,
    pub upstreams: BTreeMap<String, Upstream>,
    pub models: BTreeMap<String, Vec<Model>>,
    pub routing: BTreeMap<String, Routing>,
    pub model_routing: BTreeMap<String, ModelRouting>,
    pub domain_catalog: BTreeMap<String, String>,
    pub model_domains: BTreeMap<String, Vec<String>>,
    pub registered_metadata: BTreeMap<String, BTreeMap<String, ModelMetadata>>,
    pub registered_metadata_defaults: BTreeMap<String, BTreeMap<String, ModelMetadata>>,
    pub inflight: BTreeMap<String, usize>,
    pub fair: BTreeMap<String, BTreeMap<String, i64>>,
    pub breaker: BTreeMap<String, (u32, DateTime<Utc>)>,
    pub resources: Vec<Value>,
    pub services: BTreeMap<String, String>,
    pub builtin_unavailable: std::collections::BTreeSet<String>,
    pub shares: sharing::Shares,
    pub registration_owners: BTreeMap<String,String>,
}
impl Registry {
    pub fn matches_live_deployment(&self, u: &Upstream, model: &str) -> bool {
        u.source == "registered" && u.protocol == "chat_completions" && u.scheduler.is_none()
            && self.live_deployments.get(&u.id).is_some_and(|service| {
                service.base_url.trim_end_matches('/') == u.base_url.trim_end_matches('/')
                    && service.model == model && service.api_key == u.api_key
            })
    }

    pub fn open(path: &std::path::Path) -> anyhow::Result<Self> {
        let disk: Disk = match std::fs::read(path) {
            Ok(raw) => serde_json::from_slice(&raw)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Disk::default(),
            Err(e) => return Err(e.into()),
        };
        let mut result = Self {
            auto: disk.auto,
            shares: disk.shares,
            registration_owners: disk.registration_owners,
            models: disk.models,
            routing: disk.routing,
            model_routing: disk.model_routing,
            domain_catalog: disk.domain_catalog,
            model_domains: disk.model_domains,
            registered_metadata: disk.registered_metadata,
            resources: disk.resources,
            ..Self::default()
        };
        for mut u in disk.upstreams {
            if u.source=="api" || u.expires_at
                .is_some_and(|at| at.timestamp() <= -62135596800)
            {
                u.expires_at = None;
            }
            result.canonicalize_registration_direct(&mut u);
            result.upstreams.insert(u.id.clone(), u);
        }
        for p in result.routing.values_mut() {
            anyhow::ensure!(
                (0..=1000).contains(&p.weight) && p.max_inflight <= 100000,
                "invalid persisted routing policy"
            );
            p.weight = p.weight.max(1);
        }
        for (id, models) in &mut result.models {
            if let Some(u) = result.upstreams.get(id) {
                for model in models { normalize_upstream_model(model, u); }
            }
        }
        Ok(result)
    }
    pub fn persist(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let upstreams: Vec<_> = self
            .upstreams
            .values()
            .filter(|u| u.source == "api")
            .cloned()
            .collect();
        let disk = Disk {
            version: 2,
            shares: self.shares.clone(),
            registration_owners: self.registration_owners.clone(),
            auto: self.auto.clone(),
            models: self
                .models
                .iter()
                .filter(|(id, _)| upstreams.iter().any(|u| &u.id == *id))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            upstreams,
            routing: self.routing.clone(),
            model_routing: self.model_routing.clone(),
            domain_catalog: self.domain_catalog.clone(),
            model_domains: self.model_domains.clone(),
            registered_metadata: self.registered_metadata.clone(),
            resources: self.resources.clone(),
        };
        let parent = path.parent().unwrap_or(std::path::Path::new("."));
        std::fs::create_dir_all(parent)?;
        let temp = path.with_extension("json.tmp");
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(&disk)?)?;
        file.sync_all()?;
        std::fs::rename(temp, path)?;
        Ok(())
    }
    /// Catalog liveness only: running exchanges, routing policy, reservations
    /// and stop evidence are owned elsewhere and must survive service loss.
    pub fn prune_services(&mut self, now: DateTime<Utc>) {
        let gone=self.upstreams.values().filter(|u|u.source!="api" &&
            (!u.healthy || u.expires_at.is_some_and(|at|at<=now))).map(|u|(u.id.clone(),u.source.clone())).collect::<Vec<_>>();
        for (id,source) in gone {
            if source=="v-scheduler" {self.builtin_unavailable.insert(id.clone());}
            self.upstreams.remove(&id);self.models.remove(&id);
            self.registered_metadata_defaults.remove(&id);
        }
    }
    // Registration's legacy scheduler.mode=direct is an input alias, never a
    // second admission policy. The UI and API both read routing.direct.
    fn canonicalize_registration_direct(&mut self, u: &mut Upstream) {
        if u.source == "registered" && u.scheduler.as_ref().is_some_and(|p|
            p["mode"] == "direct" && text(p, "upstream_url").trim_end_matches('/') == u.base_url.trim_end_matches('/')) {
            self.routing.entry(u.id.clone()).or_default().direct = true;
            u.scheduler = None;
        }
    }
    pub fn put(&mut self, mut u: Upstream, mut models: Vec<Model>) {
        // Keep the leased upstream ID (keys, ownership and routing use it).
        // Both writers hold the registry lock, so either arrival order is safe.
        if u.is_modelinfer() {
            // Discovery already sets modelinfer. Keep explicitly named legacy
            // discovery sources addressable by their existing keys.
            if u.source == "registered" || u.id.starts_with("modelinfer-") {
                u.model_prefix = "modelinfer".into();
            }
            if u.source == "modelinfer" && self.upstreams.values().any(|old| {
                old.id != u.id && old.live() && matches!(old.source.as_str(), "registered" | "api")
                    && (old.id == format!("registered-{}", u.id)
                        || old.base_url.trim_end_matches('/') == u.base_url.trim_end_matches('/'))
            }) {
                self.upstreams.remove(&u.id);
                self.models.remove(&u.id);
                return;
            }
        }
        if matches!(u.source.as_str(), "registered" | "api") {
            let stale: Vec<_> = self.upstreams.values().filter(|old| {
                old.source == "modelinfer" && (u.id.strip_prefix("registered-") == Some(old.id.as_str())
                    || old.base_url.trim_end_matches('/') == u.base_url.trim_end_matches('/'))
            }).map(|old| old.id.clone()).collect();
            for id in stale {
                self.upstreams.remove(&id);
                self.models.remove(&id);
                self.registered_metadata_defaults.remove(&id);
            }
        }
        self.canonicalize_registration_direct(&mut u);
        if u.healthy {self.builtin_unavailable.remove(&u.id);}
        if u.source=="registered" {self.registration_owners.insert(u.id.clone(),u.owner.clone());}
        if u.source != "registered" {
            self.breaker.remove(&u.id);
        }
        u.created_at = self
            .upstreams
            .get(&u.id)
            .and_then(|old| old.created_at)
            .or(Some(Utc::now()));
        let previous = self.models.get(&u.id);
        let mut defaults = BTreeMap::new();
        for m in &mut models {
            if u.source == "api" && m.visibility.is_none() {
                m.visibility = previous.and_then(|rows| rows.iter().find(|old| old.id == m.id))
                    .and_then(|old| old.visibility.clone());
            }
            normalize_upstream_model(m, &u);
            if u.source == "registered" || managed_model_metadata(&u) {
                defaults.insert(m.id.clone(), ModelMetadata::from_model(m));
                if let Some(metadata) = self.registered_metadata.get(&u.id).and_then(|rows| rows.get(&m.id)) {
                    if managed_model_metadata(&u) {
                        let mandatory_ocr = ocr::only(m);
                        m.capabilities.retain(|capability| (mandatory_ocr && capability == "ocr")
                            || metadata.capabilities.contains(capability));
                        m.metadata_override = true;
                    } else {
                        metadata.apply(m, true);
                        normalize_upstream_model(m, &u);
                    }
                }
            }
            m.upstream_id = u.id.clone();
            m.qualified = format!("{}/{}", u.prefix(), m.id);
        }
        if u.source == "registered" || managed_model_metadata(&u) {
            self.registered_metadata_defaults.insert(u.id.clone(), defaults);
        }
        self.models.insert(u.id.clone(), models);
        self.upstreams.insert(u.id.clone(), u);
    }
    pub fn result(&mut self, id: &str, success: bool) {
        if success {
            self.breaker.remove(id);
            return;
        }
        let b = self.breaker.entry(id.into()).or_insert((0, Utc::now()));
        b.0 += 1;
        if b.0 >= 3 {
            b.1 = Utc::now() + chrono::Duration::seconds((30i64 << (b.0 - 3).min(4)).min(300));
        }
    }
    pub fn status(&self, u: &Upstream) -> Value {
        let p = self.routing.get(&u.id).cloned().unwrap_or_default();
        let state = if p.disabled {
            "paused"
        } else if u.source!="api" && u.expires_at.is_some_and(|at| at <= Utc::now()) {
            "lease_expired"
        } else if let Some((n, until)) = self
            .breaker
            .get(&u.id)
            .filter(|(_, until)| !p.direct && *until > Utc::now())
        {
            return json!({"state":"circuit_open","failures":n,"circuit_open_until":until});
        } else if !u.healthy {
            if u.last_error.contains("401") || u.last_error.contains("403") {
                "auth_failed"
            } else {
                "discovery_failed"
            }
        } else if !p.direct
            && p.max_inflight > 0
            && self.inflight.get(&u.id).copied().unwrap_or(0) >= p.max_inflight
        {
            "full"
        } else if self.models.get(&u.id).is_none_or(Vec::is_empty) {
            "no_models"
        } else {
            "healthy"
        };
        json!({"state":state,"detail":u.last_error})
    }
    pub fn catalog_id(&self, model: &Model, upstream: &Upstream, identity: &Identity) -> String {
        if ocr::v_lens_auto(upstream, &model.id) {
            return ocr::V_LENS_AUTO_MODEL.into();
        }
        let name = model.display_name(upstream, identity);
        // An existing exact ID keeps its meaning even if another host's alias collides.
        if name != model.qualified && self.models.values().flatten().any(|row| row.qualified == name) {
            return model.qualified.clone();
        }
        name
    }
    pub fn model_by_id(&self, upstream: &Upstream, requested: &str, identity: &Identity) -> Option<&Model> {
        self.models.get(&upstream.id)?.iter().find(|model| {
            model.visible(upstream, identity)
                && (model.qualified == requested || self.catalog_id(model, upstream, identity) == requested
                    || (upstream.is_modelinfer()
                        && requested.strip_prefix("registered/") == Some(model.id.as_str())
                        && !self.models.iter().any(|(id, rows)| {
                            id != &upstream.id && rows.iter().any(|m| m.qualified == requested)
                        })))
        })
    }
    pub fn catalog_ref(&self, upstream_id: &str, requested: &str, identity: &Identity) -> String {
        self.upstreams.get(upstream_id)
            .and_then(|u| self.model_by_id(u, requested, identity).map(|m| self.catalog_id(m, u, identity)))
            .unwrap_or_else(|| requested.to_owned())
    }
    pub fn list_models(&self, identity: &Identity) -> Vec<Model> {
        let mut models: BTreeMap<String, Model> = BTreeMap::new();
        for u in self
            .upstreams
            .values()
            .filter(|u| u.live())
        {
            for m in self.models.get(&u.id).into_iter().flatten().filter(|m| m.visible(u, identity)) {
                models
                    .entry(self.catalog_id(m, u, identity))
                    .or_insert_with(|| m.clone());
            }
        }
        models.into_values().collect()
    }
    pub fn acquire(
        &mut self,
        requested: &str,
        path: &str,
        pinned: &str,
        id: &Identity,
    ) -> Result<(Upstream, String), Failure> {
        self.acquire_from(requested, path, pinned, id, None)
    }
    pub fn acquire_from(&mut self, requested: &str, path: &str, pinned: &str, id: &Identity, selected_upstream: Option<&str>) -> Result<(Upstream, String), Failure> {
        self.prune_services(Utc::now());
        let mut choices: Vec<(Upstream, String)> = vec![];
        let (mut found, mut live, mut compatible) = (false, false, false);
        for u in self.upstreams.values() {
            if selected_upstream.is_some_and(|key| u.id != key) { continue; }
            if u.source=="ollama-node" && !crate::controller::ollama_nodes::routable(&u.id) { continue; }
            if !pinned.is_empty() && u.id != pinned {
                continue;
            }
            let model = if !pinned.is_empty() {
                let listed=self.model_by_id(u,requested,id).or_else(||self.models.get(&u.id)?.iter().find(|m|m.id==requested && m.visible(u,id)));
                if let Some(model)=listed { Some(model.clone()) } else {
                    // Legacy pinned calls may name an undiscovered model only
                    // with full upstream visibility; scoped keys never may.
                    if u.source=="ollama-node" || id.key_models.is_some() || !u.visible(id) || self.models.get(&u.id).is_some_and(|models| models.iter().any(|m| !m.visible(u, id))) {
                        continue;
                    }
                    Some(Model {id:requested.into(),..Model::default()})
                }
            } else {
                self.model_by_id(u, requested, id).cloned()
            };
            let Some(model) = model else {
                continue;
            };
            found = true;
            let policy = self.routing.get(&u.id).cloned().unwrap_or_default();
            if !u.live()
                || policy.disabled
                || pinned.is_empty()
                    && !policy.direct
                    && self
                        .breaker
                        .get(&u.id)
                        .is_some_and(|(_, until)| *until > Utc::now())
            {
                continue;
            }
            live = true;
            if (pinned.is_empty() || path == "/ocr" || u.protocol == "paddleocr" || u.source=="ollama-node"
                || ocr::only(&model) || ocr::ollama_ocr_name(u, &model.id)) && !supports(u, &model, path) {
                continue;
            }
            compatible = true;
            if !policy.direct
                && policy.max_inflight > 0
                && self.inflight.get(&u.id).copied().unwrap_or(0) >= policy.max_inflight
            {
                continue;
            }
            choices.push((u.clone(), model.id));
        }
        if choices.is_empty() {
            return Err(Failure::new(
                if !found {
                    404
                } else if !live {
                    503
                } else if !compatible {
                    400
                } else {
                    429
                },
                if !found {
                    "unknown model or upstream"
                } else if !live {
                    "upstream is not ready"
                } else if !compatible {
                    "no matching upstream supports this endpoint"
                } else {
                    "all matching upstreams are at their concurrency limit"
                },
            ));
        }
        let direct: std::collections::BTreeSet<String> = choices
            .iter()
            .filter(|(u, _)| {
                self.routing
                    .get(&u.id)
                    .is_some_and(|policy| policy.direct)
            })
            .map(|(u, _)| u.id.clone())
            .collect();
        if !direct.is_empty() {
            choices.retain(|(u, _)| direct.contains(&u.id));
            choices.sort_by(|(a, _), (b, _)| a.id.cmp(&b.id));
            let chosen = choices.swap_remove(0);
            *self.inflight.entry(chosen.0.id.clone()).or_default() += 1;
            return Ok(chosen);
        }
        choices.sort_by(|(a, _), (b, _)| {
            let load_a = self.inflight.get(&a.id).copied().unwrap_or(0) as i64;
            let load_b = self.inflight.get(&b.id).copied().unwrap_or(0) as i64;
            let weight_a = self.routing.get(&a.id).map_or(1, |p| p.weight.max(1));
            let weight_b = self.routing.get(&b.id).map_or(1, |p| p.weight.max(1));
            (load_a * weight_b)
                .cmp(&(load_b * weight_a))
                .then(a.id.cmp(&b.id))
        });
        let first = &choices[0].0;
        let first_load = self.inflight.get(&first.id).copied().unwrap_or(0) as i64;
        let first_weight = self.routing.get(&first.id).map_or(1, |p| p.weight.max(1));
        choices.retain(|(u, _)| {
            self.inflight.get(&u.id).copied().unwrap_or(0) as i64 * first_weight
                == first_load * self.routing.get(&u.id).map_or(1, |p| p.weight.max(1))
        });
        let pool = format!("{requested}\0{path}");
        let fair = self.fair.entry(pool).or_default();
        let mut total = 0;
        for (u, _) in &choices {
            let weight = self.routing.get(&u.id).map_or(1, |p| p.weight.max(1));
            total += weight;
            *fair.entry(u.id.clone()).or_default() += weight;
        }
        let index = choices
            .iter()
            .enumerate()
            .max_by_key(|(_, (u, _))| fair.get(&u.id).copied().unwrap_or(0))
            .map(|(i, _)| i)
            .unwrap_or(0);
        let chosen = choices.swap_remove(index);
        *fair.entry(chosen.0.id.clone()).or_default() -= total;
        *self.inflight.entry(chosen.0.id.clone()).or_default() += 1;
        Ok(chosen)
    }
}
pub(super) fn supports(u: &Upstream, m: &Model, path: &str) -> bool {
    if ocr::ollama_ocr_name(u, &m.id) || ocr::only(m) {
        return path == "/ocr" && ocr::backend(u, m).is_some();
    }
    if path == "/ocr" || u.protocol == "paddleocr" {
        return path == "/ocr" && ocr::backend(u, m).is_some();
    }
    if path == "/decisions" || u.protocol == "openai_decisions" {
        return u.protocol == "openai_decisions" && ["/decisions", "/systemone"].contains(&path);
    }
    if u.protocol == "typesafe" && path != "/systemone" { return false; }
    if ["v-scheduler", "model-hub"].contains(&u.source.as_str()) {
        if u.role == "rerank" && path != "/rerank" {
            return false;
        }
        if path == "/rerank" && ["generate", "embedding", "embed"].contains(&u.role.as_str()) {
            return false;
        }
        if ["embedding", "embed"].contains(&u.role.as_str())
            && [
                "/chat/completions",
                "/responses",
                "/messages",
                "/completions",
            ]
            .contains(&path)
        {
            return false;
        }
        if u.role == "generate" && path == "/embeddings" {
            return false;
        }
    }
    if path == "/messages" && u.protocol == "openai" {
        return supports(u, m, "/chat/completions");
    }
    if path == "/messages"
        && !(u.chat_only() || ["anthropic", "offline_asr"].contains(&u.protocol.as_str()))
    {
        return false;
    }
    if path == "/chat/completions" && u.protocol == "anthropic" {
        return supports(u, m, "/messages");
    }
    if path != "/messages" && u.protocol == "anthropic" {
        return false;
    }
    if !m.endpoints.is_empty() {
        let wanted = endpoint(path);
        return m.endpoints.iter().any(|v| {
            endpoint(v) == wanted
                || endpoint(v) == "chat_completions"
                    && u.chat_only()
                    && ["/responses", "/messages"].contains(&path)
        });
    }
    let needed: &[&str] = match path {
        "/chat/completions" | "/responses" | "/messages" | "/completions" => &[
            "chat",
            "completion",
            "completions",
            "generate",
            "generation",
            "tools",
            "thinking",
        ],
        "/embeddings" => &["embedding", "embeddings"],
        "/rerank" => &["rerank", "reranking"],
        "/images/generations" => &["image", "images", "image_generation"],
        "/images/edits" => &["image_edit"],
        "/images/variations" => &["image_variation"],
        "/videos/generations" => &["video", "videos", "video_generation"],
        "/audio/speech" => &["tts", "speech"],
        "/audio/transcriptions" => &["asr", "transcription", "transcriptions"],
        "/audio/translations" => &["translation", "translations"],
        "/audio/music/generations" => &["music", "text-to-music", "instrumental"],
        "/moderations" => &["moderation", "moderations"],
        "/systemone" => &["decision"],
        "/ml/predictions" => &[
            "vision",
            "image_embedding",
            "face_recognition",
            "person_reid",
            "ocr",
        ],
        "/ml/video/structure" | "/ml/video/structure/tasks" => &["video_structure"],
        _ => &[],
    };
    if !m.capabilities.is_empty() && !needed.is_empty() {
        return m
            .capabilities
            .iter()
            .any(|c| needed.contains(&c.to_ascii_lowercase().as_str()));
    }
    match path {
        "/chat/completions" | "/responses" | "/messages" | "/completions" => m.kind != "embedding",
        "/embeddings" => m.kind != "chat",
        _ => !u.chat_only(),
    }
}
pub(super) fn endpoint(v: &str) -> String {
    let value = v.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    let value = value.trim_start_matches('/').trim_start_matches("v1/");
    match value {
        "chat" | "chat_completions" | "chat/completions" => "chat_completions",
        "response" | "responses" => "responses",
        "message" | "messages" | "anthropic_messages" | "anthropic/messages" => "messages",
        "completion" | "completions" => "completions",
        "embedding" | "embeddings" => "embeddings",
        "image" | "images" | "images/generations" | "image_generation" => "images/generations",
        "images/edits" | "image_edit" => "images/edits",
        "images/variations" | "image_variation" => "images/variations",
        "video" | "videos" | "videos/generations" | "video_generation" => "videos/generations",
        "audio/speech" | "speech" | "tts" => "audio/speech",
        "audio/transcriptions" | "transcriptions" | "asr" => "audio/transcriptions",
        "audio/translations" | "translations" => "audio/translations",
        "audio/music/generations" | "music" | "music_generation" | "text_to_music" => {
            "audio/music/generations"
        }
        "moderation" | "moderations" => "moderations",
        "ml/predictions" | "ml_prediction" | "ml_predictions" => "ml/predictions",
        "ml/video/structure" | "ml_video_structure" => "ml/video/structure",
        "ml/video/structure/tasks" | "ml_video_structure_tasks" => "ml/video/structure/tasks",
        "rerank" | "reranking" => "rerank",
        "systemone" | "system_one" => "systemone",
        _ => value,
    }
    .into()
}
pub(super) fn normalize_model(model: &mut Model) {
    model.endpoints = model
        .endpoints
        .iter()
        .map(|e| endpoint(e))
        .filter(|s| !s.is_empty())
        .collect();
    model.endpoints.sort();
    model.endpoints.dedup();
    for ep in &model.endpoints {
        let cap = match ep.as_str() {
            "chat_completions" | "responses" | "messages" | "completions" => "completion",
            "embeddings" => "embedding",
            "images/generations" => "image_generation",
            "images/edits" => "image_edit",
            "images/variations" => "image_variation",
            "videos/generations" => "video_generation",
            "audio/speech" => "tts",
            "audio/transcriptions" => "asr",
            "audio/translations" => "translation",
            "audio/music/generations" => "text-to-music",
            "moderations" => "moderation",
            "rerank" => "rerank",
            "systemone" | "decisions" => "decision",
            "ml/predictions" => "vision",
            "ml/video/structure" | "ml/video/structure/tasks" => "video_structure",
            _ => "",
        };
        if !cap.is_empty() {
            model.capabilities.push(cap.into());
        }
    }
    model.capabilities = model
        .capabilities
        .iter()
        .map(|c| c.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    model.capabilities.sort();
    model.capabilities.dedup();
    let chat = model.capabilities.iter().any(|c| {
        [
            "chat",
            "completion",
            "completions",
            "generate",
            "generation",
            "tools",
            "thinking",
        ]
        .contains(&c.as_str())
    });
    let embed = model
        .capabilities
        .iter()
        .any(|c| ["embedding", "embeddings"].contains(&c.as_str()));
    if model.kind.is_empty() {
        model.kind = if chat && !embed {
            "chat"
        } else if embed && !chat {
            "embedding"
        } else {
            "unknown"
        }
        .into();
    }
}

/// Publish useful, conservative defaults for catalogs without metadata. Never
/// advertise tools, vision or native Responses support merely from a provider name.
pub(super) fn normalize_upstream_model(model: &mut Model, u: &Upstream) {
    if super::provider_runtime::token_images::normalize(u,model){return;}
    if ocr::ollama_ocr_name(u, &model.id) {
        ocr::set_only(model);
    } else if u.protocol == "paddleocr" {
        model.endpoints = vec!["ocr".into()];
        model.capabilities = vec!["ocr".into(), "vision".into()];
        model.kind = "unknown".into();
    } else if u.protocol == "openai_decisions" {
        model.endpoints = vec!["decisions".into(), "systemone".into()];
        model.capabilities = vec!["decision".into()];
        model.kind = "unknown".into();
    } else if u.protocol == "typesafe" || model.capabilities.iter().any(|c|c=="decision") {
        model.endpoints = vec!["systemone".into()];
        if u.protocol == "typesafe" { model.capabilities = vec!["decision".into()]; }
        model.kind = "unknown".into();
    } else if model.endpoints.is_empty() {
        for cap in &model.capabilities {
            let endpoint = match cap.trim().to_ascii_lowercase().as_str() {
                "embedding" | "embeddings" => "embeddings",
                "rerank" | "reranking" => "rerank",
                "image_generation" => "images/generations",
                "image_edit" => "images/edits",
                "image_variation" => "images/variations",
                "video_generation" => "videos/generations",
                "asr" | "transcription" => "audio/transcriptions",
                "tts" | "speech" => "audio/speech",
                "translation" => "audio/translations",
                "moderation" => "moderations",
                "image_embedding" | "face_recognition" | "person_reid" | "ocr" => "ml/predictions",
                "video_structure" => "ml/video/structure",
                "decision" => "systemone",
                _ => "",
            };
            if !endpoint.is_empty() { model.endpoints.push(endpoint.into()); }
        }
        if model.endpoints.is_empty() && model.kind == "embedding" {
            model.endpoints.push("embeddings".into());
        }
        if model.endpoints.is_empty() && ["openai", "chat_completions", "anthropic", "ollama", "pi"].contains(&u.protocol.as_str()) {
            // Unknown non-chat extensions must not become chat models implicitly.
            if model.capabilities.is_empty() || model.capabilities.iter().any(|c| ["chat", "completion", "completions", "generate", "generation", "tools", "thinking", "vision"].contains(&c.as_str())) {
                model.endpoints.push(if u.protocol == "anthropic" { "messages" } else { "chat_completions" }.into());
            }
        }
    }
    normalize_model(model);
    if ocr::backend(u, model).is_some() && !model.endpoints.iter().any(|e| e=="ocr") {
        model.endpoints.push("ocr".into());
        model.endpoints.sort();
    }
    if model.endpoints.iter().any(|e| ["chat_completions", "responses", "messages", "completions"].contains(&e.as_str())) {
        if !model.capabilities.iter().any(|c| c == "chat") { model.capabilities.push("chat".into()); }
        if model.kind.is_empty() || model.kind == "unknown" { model.kind = "chat".into(); }
    }
    model.capabilities.sort();
    model.capabilities.dedup();
}
