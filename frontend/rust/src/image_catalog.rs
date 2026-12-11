use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{escape_markup, field};

const PRIMARY: &str = "primary";
const BATCH: usize = 64;

#[derive(Deserialize, Serialize, Default)]
#[serde(default)]
struct State {
    images: Vec<Image>,
    nodes: Vec<Node>,
    node: String,
    primary: Option<String>,
    primary_access: bool,
    can_manage: bool,
    loading: bool,
    selection: u64,
    checking: Option<u64>,
    status: BTreeMap<String, Status>,
    collected_status: BTreeMap<String, Status>,
    catalog_error: Option<String>,
    node_error: Option<String>,
    copied: bool,
    pending: bool,
}

#[derive(Deserialize, Serialize)]
struct Image {
    image_ref: String,
    #[serde(default)]
    date: String,
}

#[derive(Deserialize, Serialize)]
struct Node {
    id: String,
    name: String,
    access_mode: Option<String>,
    profile: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Status {
    #[serde(default)]
    image_ref: String,
    state: String,
    stage: Option<String>,
    error: Option<String>,
    bytes: Option<u64>,
    total: Option<u64>,
}

fn parse<T: for<'de> Deserialize<'de> + Default>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

fn label<'a>(labels: &'a Value, key: &'a str) -> &'a str {
    labels[key].as_str().unwrap_or(key)
}

fn failure(code: &str) -> &str {
    match code {
        "INFERENCE_IMAGE_CATALOG_NOT_CONFIGURED" => "推理镜像目录尚未配置。",
        "INFERENCE_IMAGE_CATALOG_UNAVAILABLE" => "暂时无法读取飞书推理镜像目录。",
        "INFERENCE_IMAGE_NOT_IN_CATALOG" => "镜像版本已变更，请刷新目录。",
        "INFERENCE_NODE_IMAGES_BUSY" => "所选节点正在处理镜像，请稍后再试。",
        "INFERENCE_PRIMARY_HOST_ACCESS_DISABLED" => "主节点的宿主机执行权限未开启。",
        "INFERENCE_NODE_IMAGES_UNAVAILABLE" => "暂时无法读取所选节点的镜像状态。",
        _ => "操作未完成，请刷新后重试。",
    }
}

impl State {
    fn primary_unavailable(&self) -> bool {
        self.node == PRIMARY && !self.primary_access
    }

    fn action_path(&self) -> String {
        format!("inference/images/nodes/{}", self.node)
    }

    fn begin_check(&mut self, effects: &mut Vec<Value>) {
        if self.loading
            || self.pending
            || self.checking.is_some()
            || !self.can_manage
            || self.node.is_empty()
            || self.primary_unavailable()
        {
            return;
        }
        self.collected_status.clear();
        self.checking = Some(self.selection);
        self.batch(0, effects);
    }

    fn batch(&mut self, offset: usize, effects: &mut Vec<Value>) {
        let mut seen = HashSet::new();
        let images: Vec<_> = self
            .images
            .iter()
            .map(|image| &image.image_ref)
            .filter(|image| seen.insert(*image))
            .skip(offset)
            .take(BATCH)
            .collect();
        if images.is_empty() {
            self.checking = None;
            self.status = std::mem::take(&mut self.collected_status);
            self.node_error = None;
        } else {
            effects.push(json!({"kind":"request","path":self.action_path(),
                "body":{"action":"status","images":images},
                "event":{"type":"checked","offset":offset,"selection":self.selection}}));
        }
    }

    fn transition(&mut self, event: &Value, labels: &Value) -> Vec<Value> {
        let mut effects = Vec::new();
        let ok = event["ok"] == true;
        let code = field(&event["code"]);
        let value = &event["value"];
        let selection = event["selection"].as_u64();
        let action = field(&event["action"]);
        let reference = field(&event["image"]);
        match field(&event["type"]) {
            "load" if !self.loading => {
                self.loading = true;
                self.catalog_error = None;
                effects.push(json!({"kind":"request","path":"inference/images/catalog","event":{"type":"catalog"}}));
            }
            "catalog" if ok => {
                self.selection += 1;
                self.status.clear();
                self.images = parse(&value["items"]);
                self.can_manage = value["can_manage"] == true;
                if self.can_manage {
                    effects.push(json!({"kind":"request","path":"managed-nodes","event":{"type":"inventory"}}));
                } else {
                    self.nodes.clear();
                    self.node.clear();
                    self.loading = false;
                }
            }
            "catalog" => {
                self.catalog_error = Some(code.into());
                if matches!(event["status"].as_u64(), Some(401 | 403)) {
                    self.can_manage = false;
                    self.images.clear();
                    self.nodes.clear();
                    self.node.clear();
                    self.status.clear();
                    self.selection += 1;
                }
                self.loading = false;
                self.begin_check(&mut effects);
            }
            "inventory" => {
                if ok {
                    self.nodes = parse(&value["items"]);
                    self.primary = value["primary_node_id"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| {
                            self.nodes
                                .iter()
                                .find(|node| node.access_mode.as_deref() == Some("local"))
                                .map(|node| node.id.clone())
                        });
                    self.primary_access = value["primary_host_access"]
                        .as_bool()
                        .unwrap_or(self.primary.is_some());
                    if self.node != PRIMARY && !self.nodes.iter().any(|node| node.id == self.node) {
                        self.node = PRIMARY.to_owned();
                        self.node_error = None;
                    }
                } else {
                    self.node_error = Some(code.into());
                }
                self.loading = false;
                self.begin_check(&mut effects);
            }
            "select" => {
                let node = field(value);
                if self.can_manage
                    && self.node != node
                    && (node == PRIMARY || self.nodes.iter().any(|item| item.id == node))
                {
                    self.node = node.to_owned();
                    self.selection += 1;
                    self.status.clear();
                    self.node_error = None;
                    self.begin_check(&mut effects);
                }
            }
            "checked" if selection == self.checking => {
                if selection != Some(self.selection) {
                    self.checking = None;
                    self.begin_check(&mut effects);
                } else if ok {
                    let statuses: Vec<Status> = parse(&value["items"]);
                    self.collected_status.extend(
                        statuses
                            .into_iter()
                            .map(|status| (status.image_ref.clone(), status)),
                    );
                    let offset = event["offset"].as_u64().unwrap_or_default() as usize;
                    self.batch(offset.saturating_add(BATCH), &mut effects);
                } else {
                    self.checking = None;
                    self.status.clear();
                    self.node_error = Some(code.into());
                }
            }
            "copy" if self.images.iter().any(|image| image.image_ref == reference) => {
                effects.push(json!({"kind":"copy","text":reference,"event":{"type":"copied"}}));
            }
            "copied" => {
                self.copied = ok;
                if !ok {
                    self.node_error = Some(code.into());
                }
            }
            "act" if self.can_apply(reference, action) => {
                if action == "pull" {
                    self.apply(reference, action, &mut effects);
                } else {
                    let node = self
                        .nodes
                        .iter()
                        .find(|node| node.id == self.node)
                        .map_or(self.node.as_str(), |node| node.name.as_str());
                    let question = if action == "repair" {
                        "重新拉取所选节点的镜像？"
                    } else {
                        "删除所选节点的镜像？"
                    };
                    effects.push(json!({"kind":"confirm","text":format!("{}\n{node} · {reference}",label(labels,question)),
                        "event":{"type":"confirmed","image":reference,"action":action,"selection":self.selection}}));
                }
            }
            "confirmed"
                if ok && selection == Some(self.selection) && self.can_apply(reference, action) =>
            {
                self.apply(reference, action, &mut effects);
            }
            "applied" => {
                self.pending = false;
                if selection == Some(self.selection) {
                    if ok {
                        let items: Vec<Status> = parse(&value["items"]);
                        if let Some(item) = items.into_iter().next() {
                            self.status.insert(reference.to_owned(), item);
                        }
                    } else {
                        self.node_error = Some(code.into());
                    }
                }
                self.begin_check(&mut effects);
            }
            "poll" if self.status.values().any(|status| status.state == "working") => {
                self.begin_check(&mut effects)
            }
            _ => {}
        }
        effects
    }

    fn can_apply(&self, image: &str, action: &str) -> bool {
        self.can_manage
            && !self.loading
            && self.catalog_error.is_none()
            && !self.pending
            && !self.node.is_empty()
            && !self.primary_unavailable()
            && self.status.get(image).is_some_and(|status| {
                status.state != "working"
                    && match action {
                        "pull" => status.state != "ready",
                        "repair" | "remove" => status.state != "missing",
                        _ => false,
                    }
            })
    }

    fn apply(&mut self, image: &str, action: &str, effects: &mut Vec<Value>) {
        self.selection += 1;
        self.pending = true;
        self.node_error = None;
        self.copied = false;
        effects.push(json!({"kind":"request","path":self.action_path(),
            "body":{"action":action,"images":[image]},
            "event":{"type":"applied","image":image,"selection":self.selection}}));
    }
}

fn status_label(status: Option<&Status>, state: &State) -> &'static str {
    let Some(status) = status else {
        return if state.primary_unavailable() {
            "暂不可操作"
        } else if state.checking.is_some() {
            "正在检查镜像"
        } else {
            "未知"
        };
    };
    match status.state.as_str() {
        "ready" => "已准备",
        "missing" => "未准备",
        "damaged" => "镜像需修复",
        "working" => match status.stage.as_deref() {
            Some("queued") => "已排队",
            Some("pulling") => "正在拉取镜像",
            Some("staging") => "正在准备镜像归档",
            Some("sending") => "正在传输镜像",
            Some("removing") => "正在删除镜像",
            _ => "正在处理",
        },
        "failed" => match status.error.as_deref() {
            Some("NODE_IMAGE_IN_USE") => "镜像正在被容器使用",
            Some("NODE_IMAGE_PULL_FAILED") => "拉取失败",
            Some("NODE_IMAGE_REMOVE_FAILED") => "删除失败",
            _ => "操作失败",
        },
        _ => "未知",
    }
}

fn render(state: &State, labels: &Value) -> String {
    let text = |key: &str| escape_markup(label(labels, key));
    let disabled = |value: bool| if value { " disabled" } else { "" };
    let selected = |id: &str| if state.node == id { " selected" } else { "" };
    let mut html = String::from(
        "<section class=\"section panel image-catalog\"><div class=\"catalog-toolbar\">",
    );
    if state.can_manage {
        write!(html,"<label>{}<select data-action=\"select\" data-focus=\"node\"><option value=\"primary\"{}>{}</option>",
            text("目标节点"),selected(PRIMARY),text("主节点（本机）")).unwrap();
        for node in state.nodes.iter().filter(|node| {
            node.access_mode.as_deref() != Some("local") && Some(&node.id) != state.primary.as_ref()
        }) {
            let profile = node
                .profile
                .as_deref()
                .filter(|profile| !profile.is_empty())
                .map_or(String::new(), |profile| {
                    format!(" · {}", escape_markup(profile))
                });
            write!(
                html,
                "<option value=\"{}\"{}>{}{profile}</option>",
                escape_markup(&node.id),
                selected(&node.id),
                escape_markup(&node.name)
            )
            .unwrap();
        }
        html.push_str("</select></label>");
    }
    write!(html,"<button class=\"quiet\" type=\"button\" data-action=\"load\" data-focus=\"refresh\"{}>{}</button></div>",
        disabled(state.loading),text("刷新")).unwrap();
    for code in [state.catalog_error.as_deref(), state.node_error.as_deref()]
        .into_iter()
        .flatten()
    {
        write!(
            html,
            "<p class=\"error\" role=\"alert\">{}</p>",
            text(failure(code))
        )
        .unwrap();
    }
    if state.copied {
        write!(html, "<p role=\"status\">{}</p>", text("已复制")).unwrap();
    }
    if state.can_manage && !state.loading && state.primary_unavailable() {
        write!(html,"<p role=\"status\">{}</p>",text("在 VOS 应用商店安装或升级 V-Scheduler 时，开启「ModelInfer 本机免密访问」，将「ModelInfer 宿主机 PID 模式」设为 host。完成后刷新。")).unwrap();
    }
    if state.images.is_empty() {
        if state.catalog_error.is_none() {
            write!(
                html,
                "<p role=\"status\">{}</p>",
                text(if state.loading {
                    "正在读取推理镜像目录"
                } else {
                    "暂无已登记的镜像"
                })
            )
            .unwrap();
        }
        html.push_str("</section>");
        return html;
    }
    write!(
        html,
        "<div class=\"table-wrap\"><table><thead><tr><th>{}</th><th>{}</th>",
        text("镜像地址"),
        text("最近更新")
    )
    .unwrap();
    if state.can_manage {
        write!(html, "<th>{}</th>", text("状态")).unwrap();
    }
    write!(html, "<th>{}</th></tr></thead><tbody>", text("操作")).unwrap();
    for image in &state.images {
        let status = state.status.get(&image.image_ref);
        let reference = escape_markup(&image.image_ref);
        let date = &image.date;
        let iso = date
            .get(..4)
            .zip(date.get(4..6))
            .zip(date.get(6..8))
            .map_or(String::new(), |((year, month), day)| {
                escape_markup(&format!("{year}-{month}-{day}"))
            });
        write!(
            html,
            "<tr><td><code>{reference}</code></td><td><time datetime=\"{iso}\">{}</time></td>",
            escape_markup(date)
        )
        .unwrap();
        if state.can_manage {
            let kind = status.map_or("", |item| item.state.as_str());
            write!(
                html,
                "<td aria-live=\"polite\"><span class=\"catalog-state {}\">{}</span>",
                escape_markup(kind),
                text(status_label(status, state))
            )
            .unwrap();
            if let Some(status) = status {
                if let Some((bytes, total)) =
                    status.bytes.zip(status.total.filter(|total| *total > 0))
                {
                    let percent = ((100.0 * bytes as f64 / total as f64).floor() as u64).min(100);
                    write!(html,"<div><progress max=\"100\" value=\"{percent}\"></progress> {percent}%</div>").unwrap();
                } else if status.state == "working" {
                    html.push_str("<div><progress></progress>");
                    if let Some(bytes) = status.bytes.filter(|bytes| *bytes > 0) {
                        write!(html, "<small>{:.0} MiB</small>", bytes as f64 / 1048576.0).unwrap();
                    }
                    html.push_str("</div>");
                }
            }
            html.push_str("</td>");
        }
        write!(html,"<td><div class=\"catalog-actions\"><button type=\"button\" class=\"quiet\" data-action=\"copy\" data-image=\"{reference}\" data-focus=\"copy:{reference}\">{}</button>",text("复制地址")).unwrap();
        if let Some(status) = status
            .filter(|entry| state.can_manage && !state.node.is_empty() && entry.state != "working")
        {
            let pull = if status.state == "missing" {
                "拉取镜像"
            } else {
                "继续拉取"
            };
            let stopped = disabled(
                state.pending || state.catalog_error.is_some() || state.primary_unavailable(),
            );
            for (action, key, visible) in [
                ("pull", pull, status.state != "ready"),
                ("repair", "重新拉取", status.state != "missing"),
                ("remove", "删除镜像", status.state != "missing"),
            ] {
                if visible {
                    write!(html,"<button type=\"button\" class=\"quiet\" data-action=\"act\" data-operation=\"{action}\" data-image=\"{reference}\" data-focus=\"{action}:{reference}\"{stopped}>{}</button>",text(key)).unwrap();
                }
            }
        }
        html.push_str("</div></td></tr>");
    }
    html.push_str("</tbody></table></div></section>");
    html
}

pub fn update(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    if input["event"]["type"] == "labels" {
        return json!([
            "目标节点",
            "主节点（本机）",
            "刷新",
            "已复制",
            "在 VOS 应用商店安装或升级 V-Scheduler 时，开启「ModelInfer 本机免密访问」，将「ModelInfer 宿主机 PID 模式」设为 host。完成后刷新。",
            "正在读取推理镜像目录",
            "暂无已登记的镜像",
            "镜像地址",
            "最近更新",
            "状态",
            "操作",
            "暂不可操作",
            "正在检查镜像",
            "未知",
            "已准备",
            "未准备",
            "镜像需修复",
            "已排队",
            "正在拉取镜像",
            "正在准备镜像归档",
            "正在传输镜像",
            "正在删除镜像",
            "正在处理",
            "镜像正在被容器使用",
            "拉取失败",
            "删除失败",
            "操作失败",
            "复制地址",
            "拉取镜像",
            "继续拉取",
            "重新拉取",
            "删除镜像",
            "重新拉取所选节点的镜像？",
            "删除所选节点的镜像？",
            "推理镜像目录尚未配置。",
            "暂时无法读取飞书推理镜像目录。",
            "镜像版本已变更，请刷新目录。",
            "所选节点正在处理镜像，请稍后再试。",
            "主节点的宿主机执行权限未开启。",
            "暂时无法读取所选节点的镜像状态。",
            "操作未完成，请刷新后重试。"
        ]);
    }
    let mut state: State = parse(&input["state"]);
    let effects = state.transition(&input["event"], &input["labels"]);
    json!({"html":render(&state,&input["labels"]), "state":state, "effects":effects})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(state: &mut State, event: Value) -> Vec<Value> {
        state.transition(&event, &Value::Null)
    }

    #[test]
    fn only_managers_can_query_nodes_and_a_stale_result_cannot_cross_nodes() {
        let mut state = State::default();
        let catalog = json!({"items":[{"image_ref":"docker.io/library/alpine:3","date":"20261201"}],"can_manage":false});
        assert_eq!(
            enter(&mut state, json!({"type":"load"}))[0]["path"],
            "inference/images/catalog"
        );
        assert!(
            enter(
                &mut state,
                json!({"type":"catalog","ok":true,"value":catalog})
            )
            .is_empty()
        );
        let read_only = render(&state, &Value::Null);
        assert!(read_only.contains("alpine:3"));
        assert!(!read_only.contains("<select"));

        let mut catalog = catalog;
        catalog["can_manage"] = json!(true);
        enter(&mut state, json!({"type":"load"}));
        assert_eq!(
            enter(
                &mut state,
                json!({"type":"catalog","ok":true,"value":catalog})
            )[0]["path"],
            "managed-nodes"
        );
        let inventory = json!({"items":[{"id":"first","name":"<configured>"},{"id":"second","name":"Second"}],"primary_host_access":false});
        assert!(
            enter(
                &mut state,
                json!({"type":"inventory","ok":true,"value":inventory})
            )
            .is_empty()
        );
        assert!(render(&state, &Value::Null).contains("&lt;configured&gt;"));
        let first = enter(&mut state, json!({"type":"select","value":"first"}));
        assert_eq!(first[0]["path"], "inference/images/nodes/first");
        assert!(enter(&mut state, json!({"type":"select","value":"second"})).is_empty());
        let mut response = first[0]["event"].clone();
        response["ok"] = json!(true);
        response["value"] =
            json!({"items":[{"image_ref":"docker.io/library/alpine:3","state":"ready"}]});
        assert_eq!(
            enter(&mut state, response)[0]["path"],
            "inference/images/nodes/second"
        );
        assert!(state.status.is_empty());
    }

    #[test]
    fn batches_status_and_confirms_destructive_operations() {
        let mut state = State {
            can_manage: true,
            node: "remote".into(),
            images: (0..65)
                .map(|index| Image {
                    image_ref: format!("repo:{index}"),
                    date: "20261201".into(),
                })
                .collect(),
            ..State::default()
        };
        let mut effects = Vec::new();
        state.begin_check(&mut effects);
        assert_eq!(
            effects[0]["body"]["images"].as_array().unwrap().len(),
            BATCH
        );
        let mut first = effects[0]["event"].clone();
        first["ok"] = json!(true);
        first["value"] = json!({"items":[{"image_ref":"repo:0","state":"missing"}]});
        let second = enter(&mut state, first);
        assert_eq!(second[0]["body"]["images"], json!(["repo:64"]));
        let mut response = second[0]["event"].clone();
        response["ok"] = json!(true);
        response["value"] = json!({"items":[{"image_ref":"repo:64","state":"ready"}]});
        assert!(enter(&mut state, response).is_empty());
        assert_eq!(state.status.len(), 2);
        let confirmation = enter(
            &mut state,
            json!({"type":"act","image":"repo:64","action":"remove"}),
        );
        assert_eq!(confirmation[0]["kind"], "confirm");
        let mut accept = confirmation[0]["event"].clone();
        accept["ok"] = json!(true);
        let removed = enter(&mut state, accept);
        assert_eq!(
            removed[0]["body"],
            json!({"action":"remove","images":["repo:64"]})
        );
        assert!(state.pending);
        assert!(
            enter(
                &mut state,
                json!({"type":"act","image":"repo:0","action":"pull"})
            )
            .is_empty()
        );
    }
}
