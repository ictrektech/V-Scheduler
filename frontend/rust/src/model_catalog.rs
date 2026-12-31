use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::field;

const SOURCE_LABELS: &[(&str, &str)] = &[
    ("api", "外部上游"),
    ("registered", "主动注册"),
    ("v-scheduler", "V-Scheduler"),
    ("v-voice", "V-Voice"),
    ("image-studio", "Image Studio"),
    ("ml-server", "ML Server"),
    ("ollama-node", "分节点后端"),
    ("auto", "内置路由"),
    ("v-sub", "V-Sub"),
    ("v-music", "V-Music"),
    ("video-structure", "视频结构化"),
    ("model-hub", "Model Hub"),
    ("modelinfer", "ModelInfer"),
];

fn source_label(source: &str) -> &str {
    SOURCE_LABELS
        .iter()
        .find_map(|(id, label)| (*id == source).then_some(*label))
        .unwrap_or(if source.is_empty() {
            "其他来源"
        } else {
            source
        })
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.is_empty())
}

fn endpoint_root(url: &Value) -> &str {
    let url = field(url).trim_end_matches('/');
    url.strip_suffix("/v1").unwrap_or(url)
}

fn name(node: &Value) -> Option<&str> {
    nonempty(&node["name"])
}

struct Context<'a> {
    nodes: HashMap<&'a str, &'a Value>,
    primary: Option<&'a Value>,
    deployments: HashMap<&'a str, &'a Value>,
    runtime: HashMap<String, &'a Value>,
}

impl<'a> Context<'a> {
    fn new(value: &'a Value) -> Self {
        let inventory = &value["inventory"];
        let configured = rows(&value["configured"]);
        let mut nodes: HashMap<_, _> = configured
            .iter()
            .map(|node| (field(&node["id"]), node))
            .collect();
        nodes.extend(
            rows(&inventory["items"])
                .iter()
                .map(|node| (field(&node["id"]), node)),
        );
        let cluster_nodes = rows(&inventory["cluster_nodes"]);
        for node in cluster_nodes {
            let record = nodes
                .get(field(&node["ssh_node_id"]))
                .copied()
                .unwrap_or(node);
            nodes.insert(field(&node["id"]), record);
        }
        let primary = nodes
            .get(field(&inventory["primary_node_id"]))
            .copied()
            .or_else(|| {
                let local = configured.iter().find(|node| node["primary"] == true)?;
                nodes.get(field(&local["id"])).copied()
            })
            .or_else(|| {
                let entry = cluster_nodes
                    .iter()
                    .find(|node| node["role"] == "primary")?;
                nodes.get(field(&entry["id"])).copied()
            });
        let deployments = rows(&value["deployments"])
            .iter()
            .filter(|row| row["state"] == "running" && nonempty(&row["endpoint"]).is_some())
            .map(|row| (endpoint_root(&row["endpoint"]), row))
            .collect();
        let runtime = rows(&value["runtime"])
            .iter()
            .map(|row| (format!("modelinfer-{}", field(&row["id"])), row))
            .collect();
        Self {
            nodes,
            primary,
            deployments,
            runtime,
        }
    }

    fn display_node(&self, id: &str, placement: &Value, labels: &Value) -> String {
        let record = self.nodes.get(id).copied();
        let primary = matches!(id, "local" | "primary" | "@primary")
            || self
                .primary
                .is_some_and(|p| p["id"] == id || record.is_some_and(|n| std::ptr::eq(n, p)));
        let (title, role) = if primary {
            (self.primary.and_then(name), "本机主节点")
        } else {
            let title = record
                .and_then(name)
                .or_else(|| nonempty(&placement["node_name"]));
            let known_worker = (record.is_some() && self.primary.is_some())
                || field(&placement["executor_id"]).starts_with("app-remote-");
            if title.is_none() || !known_worker {
                return title.unwrap_or_default().to_owned();
            }
            (title, "分节点")
        };
        let role = translated(labels, role);
        match title {
            Some(title) if title != "local" && title != role => {
                if role.is_ascii() {
                    format!("{title} ({role})")
                } else {
                    format!("{title}（{role}）")
                }
            }
            _ => role.to_owned(),
        }
    }

    fn node_label(
        &self,
        upstream: &Value,
        model: &Value,
        placement: &Value,
        hostname: &str,
        labels: &Value,
    ) -> String {
        let id = field(&upstream["id"]);
        let source = field(&upstream["source"]);
        let upstream_name = field(&upstream["name"]);
        let remote_ollama = if source == "ollama-node" {
            id.strip_prefix("ollama-node-")
                .and_then(|suffix| suffix.rsplit_once('-'))
                .and_then(|(node, role)| {
                    matches!(role, "qa" | "embedding" | "rerank").then_some(node)
                })
        } else {
            None
        };
        let lens_target = if upstream_name == "v-lens-managed-ocr" {
            field(&model["id"]).split("--").nth(1)
        } else {
            None
        };
        let node = nonempty(&placement["node_id"])
            .or_else(|| nonempty(&model["execution_placement"]["node_id"]))
            .or(remote_ollama)
            .or(lens_target)
            .or_else(|| {
                self.deployments
                    .get(endpoint_root(&upstream["base_url"]))
                    .and_then(|entry| nonempty(&entry["target_id"]))
            });
        if let Some(node) = node.filter(|node| !node.is_empty()) {
            let target = if nonempty(&placement["node_id"]).is_some() {
                placement
            } else {
                &model["execution_placement"]
            };
            return self.display_node(node, target, labels);
        }
        if let Some(runtime) = self
            .runtime
            .get(id.strip_prefix("registered-").unwrap_or(id))
        {
            let node_ids = rows(&runtime["node_ids"]);
            if !node_ids.is_empty() {
                let mut seen = HashSet::new();
                return node_ids
                    .iter()
                    .map(|id| self.display_node(field(id), &Value::Null, labels))
                    .filter(|name| !name.is_empty() && seen.insert(name.clone()))
                    .collect::<Vec<_>>()
                    .join(" · ");
            }
        }
        if !hostname.is_empty() && upstream["kind"] == "local" {
            let mut matches = self.nodes.values().copied().filter(|node| {
                ["host", "hostname", "address"]
                    .iter()
                    .any(|key| node[*key] == hostname)
            });
            if let Some(first) = matches.next() {
                if matches.all(|node| std::ptr::eq(node, first)) {
                    return self.display_node(field(&first["id"]), &Value::Null, labels);
                }
            }
        }
        if matches!(
            source,
            "v-scheduler"
                | "model-hub"
                | "image-studio"
                | "v-voice"
                | "v-music"
                | "v-sub"
                | "video-structure"
                | "ml-server"
        ) || upstream_name == "v-lens-ocr" && hostname == "v-lens"
        {
            return self.display_node("primary", &Value::Null, labels);
        }
        String::new()
    }

    fn family(&self, upstream: &Value) -> Option<(String, String)> {
        let id = field(&upstream["id"]);
        let source = field(&upstream["source"]);
        if source == "ollama-node"
            || source == "v-scheduler" && id.starts_with("v-scheduler/ollama-")
        {
            return Some(("family:ollama".into(), "Ollama".into()));
        }
        if source == "modelinfer"
            || (source == "registered" && id.starts_with("registered-modelinfer-"))
        {
            return Some(("family:modelinfer".into(), "modelinfer".into()));
        }
        let name = field(&upstream["name"]);
        let legacy_lens = matches!(source, "api" | "registered")
            && (matches!(name, "v-lens-ocr" | "v-lens-managed-ocr")
                || name
                    .strip_prefix("v-lens-ocr-")
                    .is_some_and(|suffix| !suffix.is_empty()));
        let registered = nonempty(&upstream["app_id"])
            .or_else(|| {
                nonempty(&upstream["scheduler"]["app_id"]).filter(|_| source == "registered")
            })
            .or_else(|| {
                nonempty(&upstream["owner"]).filter(|owner| owner.starts_with("com.ictrek."))
            });
        let app = self
            .deployments
            .get(endpoint_root(&upstream["base_url"]))
            .and_then(|deployment| nonempty(&deployment["app_id"]))
            .or(registered);
        let family = if legacy_lens {
            "v-lens"
        } else if let Some(app) = app {
            app.strip_prefix("com.ictrek.").unwrap_or(app)
        } else if !matches!(source, "api" | "registered" | "aliases" | "auto") {
            source
        } else {
            ""
        };
        if family.is_empty() {
            return None;
        }
        let label = if family == "v-lens" {
            "V-Lens OCR"
        } else {
            source_label(family)
        };
        Some((format!("family:{family}"), label.into()))
    }
}

fn translated<'a>(labels: &'a Value, label: &'a str) -> &'a str {
    labels[label].as_str().unwrap_or(label)
}

fn group(input: &Value, ctx: &Context<'_>) -> Value {
    let mut sources: Vec<(Value, Vec<usize>)> = Vec::new();
    let mut positions = HashMap::new();
    for upstream in rows(&input["upstreams"]) {
        let index = *positions
            .entry(field(&upstream["id"]).to_owned())
            .or_insert(sources.len());
        if let Some((entry, _)) = sources.get_mut(index) {
            *entry = upstream.clone();
        } else {
            sources.push((upstream.clone(), Vec::new()));
        }
    }
    let models = rows(&input["models"]);
    for (index, model) in models.iter().enumerate() {
        let auto = model["virtual"] == true && model["upstream_source"] == "auto";
        let id = if auto {
            "virtual:auto"
        } else {
            nonempty(&model["upstream_id"]).unwrap_or("catalog-aliases")
        };
        let position = *positions.entry(id.to_owned()).or_insert_with(|| {
            let pos = sources.len();
            sources.push((json!({"id":id,"name":nonempty(&model["upstream_name"]).unwrap_or("快捷模型"),
                "source":nonempty(&model["upstream_source"]).unwrap_or("aliases"),"base_url":field(&model["upstream_url"]),
                "manageable":false,"virtual":auto}), Vec::new()));
            pos
        });
        sources[position].1.push(index);
    }

    let mode = nonempty(&input["mode"]).unwrap_or("upstream");
    let needle = field(&input["query"]).trim().to_lowercase();
    let labels = &input["labels"];
    let mut group_positions = HashMap::new();
    let mut groups: Vec<Value> = Vec::new();
    for (mut upstream, mut indices) in sources {
        let family = ctx.family(&upstream);
        let id = field(&upstream["id"]);
        let name = nonempty(&upstream["name"]).unwrap_or(id);
        let source = field(&upstream["source"]);
        let label = source_label(source);
        let source_match = needle.is_empty()
            || [
                name,
                translated(labels, name),
                field(&upstream["base_url"]),
                id,
                label,
                translated(labels, label),
                family.as_ref().map_or("", |(_, name)| name.as_str()),
            ]
            .join(" ")
            .to_lowercase()
            .contains(&needle);
        if !source_match {
            indices.retain(|index| {
                let m = &models[*index];
                let hostname = field(&input["hosts"][endpoint_root(&upstream["base_url"])]);
                let node = ctx.node_label(&upstream, m, &Value::Null, hostname, labels);
                let mut terms = vec![
                    field(&m["id"]),
                    field(&m["qualified"]),
                    field(&m["kind"]),
                    translated(labels, &node),
                ];
                for capability in rows(&m["capabilities"]) {
                    let id = field(capability);
                    let label = nonempty(&input["capabilities"][id]).unwrap_or(id);
                    terms.extend([id, label, translated(labels, label)]);
                }
                terms.join(" ").to_lowercase().contains(&needle)
            });
            if indices.is_empty() {
                continue;
            }
        }
        let (key, group_name) = family.unwrap_or_else(|| {
            if mode == "application" {
                let key = if source == "registered" {
                    nonempty(&upstream["app_id"]).unwrap_or(source)
                } else if source.is_empty() {
                    "other"
                } else {
                    source
                };
                (key.to_owned(), source_label(key).to_owned())
            } else {
                (id.to_owned(), name.to_owned())
            }
        });
        let key = format!("{mode}:{key}");
        let position = *group_positions.entry(key.clone()).or_insert_with(|| {
            let position = groups.len();
            groups.push(json!({"key":key,"name":group_name,"upstreams":[],"count":0}));
            position
        });
        let count = groups[position]["count"].as_u64().unwrap_or_default() + indices.len() as u64;
        upstream["catalogModels"] = json!(indices);
        groups[position]["count"] = json!(count);
        groups[position]["upstreams"]
            .as_array_mut()
            .unwrap()
            .push(upstream);
    }
    json!(groups)
}

pub fn operation(raw: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(raw) else {
        return Value::Null;
    };
    let ctx = Context::new(&input["context"]);
    if input["kind"] == "nodes" {
        let names: Vec<_> = rows(&input["placements"])
            .iter()
            .map(|row| {
                let upstream = &row["upstream"];
                let hostname = field(&input["hosts"][endpoint_root(&upstream["base_url"])]);
                ctx.node_label(
                    upstream,
                    &row["model"],
                    &row["placement"],
                    hostname,
                    &input["labels"],
                )
            })
            .collect();
        json!(names)
    } else if input["kind"] == "labels" {
        json!(SOURCE_LABELS.iter().copied().collect::<HashMap<_, _>>())
    } else {
        group(&input, &ctx)
    }
}
