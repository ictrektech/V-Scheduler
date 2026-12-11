use super::{Labels, State, button, request, values};
use crate::{encode_path_segment as enc, escape_markup as esc, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Weights {
    inventory: Vec<Value>,
    types: Vec<Value>,
    variants: Vec<Value>,
    files: Vec<Value>,
    chosen: Vec<Value>,
    selection: String,
    destination: String,
    link_name: String,
    auto: bool,
    revision: u64,
    remaining: Vec<String>,
    completed: usize,
    failed: Vec<String>,
}

fn read(base: &str, effects: &mut Vec<Value>) {
    effects.push(request(
        &format!("{base}/comfyui/weights"),
        "GET",
        None,
        json!({"type":"weights_inventory"}),
    ));
}

fn valid_type(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('/')
        && text
            .trim_end_matches('/')
            .split('/')
            .all(|part| !part.is_empty() && !matches!(part, "." | ".."))
}

impl Weights {
    fn submit_next(&mut self, base: &str, effects: &mut Vec<Value>) {
        let Some(file) = self.remaining.pop() else {
            return;
        };
        let Some((source, id)) = self.selection.split_once(':') else {
            return;
        };
        let inferred = file
            .split_once('/')
            .map(|(top, _)| top)
            .filter(|top| valid_type(top));
        let target = if self.auto {
            inferred.unwrap_or(&self.destination)
        } else {
            &self.destination
        };
        let mut body =
            json!({"source":source,"weight_id":id,"file_path":file,"target_type":target.trim()});
        if self.chosen.len() == 1 && !self.link_name.trim().is_empty() {
            body["link_name"] = json!(self.link_name.trim());
        }
        effects.push(request(
            &format!("{base}/comfyui/weights"),
            "POST",
            Some(body),
            json!({"type":"weights_added","file":file}),
        ));
    }
}

pub(super) fn handle(
    state: &mut State,
    event: &Value,
    base: &str,
    effects: &mut Vec<Value>,
) -> bool {
    let weights = &mut state.weights;
    let value = &event["value"];
    let ok = event["ok"] == true;
    match field(&event["type"]) {
        "weights_inventory" => {
            if ok {
                weights.inventory = values(&value["weights"]);
                weights.types = values(&value["types"]);
            } else {
                state.failure(event);
            }
        }
        "weights_open" if state.pending.is_empty() => {
            state.modal = "weights".into();
            state.error.clear();
            weights.selection.clear();
            weights.chosen.clear();
            weights.files.clear();
            weights.link_name.clear();
            weights.destination = "checkpoints".into();
            weights.auto = true;
            if weights.variants.is_empty() {
                effects.push(request(
                    "model-hub/info",
                    "GET",
                    None,
                    json!({"type":"weights_variants"}),
                ));
            }
        }
        "weights_variants" => {
            if ok {
                weights.variants = values(&value["models"]);
            } else {
                state.failure(event);
            }
        }
        "weights_select" if state.pending.is_empty() => {
            weights.selection = field(value).into();
            weights.revision += 1;
            weights.chosen.clear();
            weights.files.clear();
            if let Some((source, id)) = weights.selection.split_once(':') {
                effects.push(request(
                    &format!(
                        "model-hub/tree?source={}&weight_id={}",
                        enc(source),
                        enc(id)
                    ),
                    "GET",
                    None,
                    json!({"type":"weights_files","revision":weights.revision}),
                ));
            }
        }
        "weights_files" if event["revision"].as_u64() == Some(weights.revision) => {
            if ok {
                weights.files = values(&value["files"]);
            } else {
                state.failure(event);
            }
        }
        "weights_chosen" if state.pending.is_empty() => weights.chosen = values(value),
        "weights_type" if state.pending.is_empty() => weights.destination = field(value).into(),
        "weights_link" if state.pending.is_empty() => weights.link_name = field(value).into(),
        "weights_auto" if state.pending.is_empty() => weights.auto = *value == true,
        "weights_add" if state.pending.is_empty() => {
            if weights.chosen.is_empty()
                || !valid_type(weights.destination.trim())
                || !weights.selection.contains(':')
            {
                state.error = "weights_required".into();
                return true;
            }
            state.pending = "weights".into();
            state.error.clear();
            weights.completed = 0;
            weights.failed.clear();
            weights.remaining = weights
                .chosen
                .iter()
                .rev()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            weights.submit_next(base, effects);
        }
        "weights_added" => {
            if ok {
                weights.completed += 1;
            } else {
                weights.failed.push(field(&event["file"]).into());
            }
            if weights.remaining.is_empty() {
                state.pending.clear();
                read(base, effects);
                if weights.failed.is_empty() {
                    state.modal.clear();
                } else {
                    weights.chosen = weights.failed.iter().map(|file| json!(file)).collect();
                    state.error = format!(
                        "{}: {}",
                        if weights.completed > 0 {
                            "Partial import"
                        } else {
                            "Import failed"
                        },
                        weights.failed.join(", ")
                    );
                }
            } else {
                weights.submit_next(base, effects);
            }
        }
        "weights_remove" if state.pending.is_empty() => {
            let id = field(value);
            if weights.inventory.iter().any(|item| item["id"] == id) {
                effects.push(json!({"kind":"confirm","text":field(&event["action"]),"event":{"type":"weights_remove_confirmed","id":id}}));
            }
        }
        "weights_remove_confirmed" if ok && state.pending.is_empty() => {
            state.pending = "weights".into();
            effects.push(request(
                &format!("{base}/comfyui/weights/{}", enc(field(&event["id"]))),
                "DELETE",
                None,
                json!({"type":"weights_removed"}),
            ));
        }
        "weights_removed" => {
            state.pending.clear();
            if ok {
                read(base, effects);
            } else {
                state.failure(event);
            }
        }
        _ => return false,
    }
    true
}

pub(super) fn files_read(base: &str, effects: &mut Vec<Value>) {
    read(base, effects);
}

pub(super) fn render(html: &mut String, state: &State, l: Labels) {
    let weights = &state.weights;
    write!(
        html,
        r#"<section class="inference-settings-section"><h3>{}</h3>"#,
        l("ComfyUI 实例权重", "ComfyUI instance weights")
    )
    .unwrap();
    button(
        html,
        &l("添加权重", "Add weights"),
        "weights_open",
        "",
        !state.pending.is_empty(),
    );
    html.push_str("<ul>");
    for item in &weights.inventory {
        write!(html,r#"<li><code>{}</code> · <code>{}</code> <button type="button" class="quiet" data-action="weights_remove" data-value="{}" data-operation="{}">{}</button></li>"#,
            esc(field(&item["target_type"])),esc(field(&item["file_path"])),esc(field(&item["id"])),
            l("删除此实例权重链接？","Remove this instance weight link?"),l("移除","Remove")).unwrap();
    }
    html.push_str("</ul></section>");
}

pub(super) fn modal(html: &mut String, state: &State, l: Labels) {
    let weights = &state.weights;
    let title = l("添加实例权重", "Add instance weights");
    let disabled = if state.pending.is_empty() {
        ""
    } else {
        " disabled"
    };
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-label="{title}"><header><h3>{title}</h3>"#).unwrap();
    button(
        html,
        &l("关闭", "Close"),
        "close",
        "",
        !state.pending.is_empty(),
    );
    html.push_str("</header>");
    state.error_markup(html, l);
    write!(html,r#"<form data-submit="weights_add"><fieldset{disabled}><label>{}<select required data-action="weights_select" data-focus="weight-select"><option value="">–</option>"#,l("模型权重","Model weights")).unwrap();
    for weight in &weights.variants {
        let id = format!(
            "{}:{}",
            field(&weight["source"]),
            field(&weight["model_id"])
        );
        let selected = if id == weights.selection {
            " selected"
        } else {
            ""
        };
        let id = esc(&id);
        write!(html, r#"<option value="{id}"{selected}>{id}</option>"#).unwrap();
    }
    write!(html,r#"</select></label><label>{}<select required multiple size="9" data-action="weights_chosen" data-focus="weight-files">"#,l("选择文件","Select files")).unwrap();
    for file in &weights.files {
        let path = field(&file["rel_path"]);
        let selected = if weights.chosen.iter().any(|file| file == path) {
            " selected"
        } else {
            ""
        };
        let path = esc(path);
        write!(html, r#"<option value="{path}"{selected}>{path}</option>"#).unwrap();
    }
    write!(html,r#"</select></label><label>{}<input list="weight-types" value="{}" required data-action="weights_type" data-event="input" data-focus="weight-type"></label><datalist id="weight-types">"#,
        l("目标类型目录","Target type directory"),esc(&weights.destination)).unwrap();
    for name in &weights.types {
        write!(html, r#"<option value="{}">"#, esc(field(name))).unwrap();
    }
    html.push_str("</datalist>");
    let checked = if weights.auto { " checked" } else { "" };
    write!(
        html,
        r#"<label><input type="checkbox" data-action="weights_auto"{checked}>{}</label>"#,
        l("按文件目录推断类型", "Infer type from path")
    )
    .unwrap();
    if weights.chosen.len() == 1 {
        write!(html,r#"<label>{}<input value="{}" data-action="weights_link" data-event="input" data-focus="weight-link"></label>"#,
            l("链接名称（可选）","Link name (optional)"),esc(&weights.link_name)).unwrap();
    }
    write!(
        html,
        r#"<button type="submit">{}</button></fieldset></form></dialog>"#,
        l("添加", "Add")
    )
    .unwrap();
}
