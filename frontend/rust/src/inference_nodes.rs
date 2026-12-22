use crate::{encode_path_segment as enc, escape_markup as esc, field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write;

type Labels = fn(&str, &str) -> String;
fn cn(cn: &str, _: &str) -> String {
    esc(cn)
}
fn en(_: &str, en: &str) -> String {
    esc(en)
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct State {
    rows: Vec<Value>,
    power: std::collections::BTreeMap<String, (String, Value)>,
    node: Value,
    monitors: Vec<Value>,
    mirror_catalog: Vec<Value>,
    mirror_image: String,
    mirror_choice: String,
    mirror_custom: String,
    mirror_task: String,
    mirror_status: String,
    mirror_reading: bool,
    metrics: Value,
    stats: Value,
    form: Value,
    scan: Value,
    query: String,
    condition: String,
    sort: String,
    range: String,
    dialog: String,
    selected: String,
    error: String,
    checking: String,
    busy: bool,
    loading: bool,
    epoch: u64,
    search_epoch: u64,
    page: u64,
    pages: u64,
    size: u64,
    total: u64,
}

fn items(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}
fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn request(path: &str, method: &str, body: Option<Value>, event: Value) -> Value {
    let mut effect = json!({"kind":"request","path":path,"method":method,"event":event});
    if let Some(body) = body {
        effect["body"] = body;
    }
    effect
}
pub(crate) fn power_badge(row: &Value, pending: Option<&str>, checking: bool, l: Labels) -> String {
    let (tone, label) = match field(&row["status"]) {
        _ if checking => (
            "pending",
            l("准备中 · 检测连接", "Preparing · checking connection"),
        ),
        "online" => match pending {
            Some("shutdown") => ("pending", l("关机中", "Shutting down")),
            Some(_) => ("pending", l("重启中", "Restarting")),
            None => ("on", l("已开机 · 在线", "Online")),
        },
        "offline" => ("off", l("离线 / 可能已关机", "Offline / possibly off")),
        "shutdown" | "powered_off" | "off" => ("off", l("已关机", "Powered off")),
        "starting" | "pending" | "preparing" => ("pending", l("准备中", "Preparing")),
        "stopping" | "shutting_down" => ("pending", l("关机中", "Shutting down")),
        "rebooting" => ("pending", l("重启中", "Restarting")),
        "" | "unknown" => ("pending", l("待检测", "Awaiting check")),
        other => ("pending", esc(other)),
    };
    format!(r#"<span class="infer-power infer-power-{tone}">{label}</span>"#)
}
impl State {
    fn reconcile_power(&mut self) {
        self.power.retain(|id, (_, checked)| {
            self.rows
                .iter()
                .chain(std::iter::once(&self.node))
                .filter(|row| row["id"] == id.as_str())
                .all(|row| row["status"] == "online" && &row["last_checked_at"] == checked)
        });
    }
    fn can_power(&self, row: &Value) -> bool {
        row["status"] == "online" && !self.power.contains_key(field(&row["id"]))
    }
    fn badge(&self, row: &Value, l: Labels) -> String {
        power_badge(
            row,
            self.power.get(field(&row["id"])).map(|(op, _)| op.as_str()),
            !self.checking.is_empty() && row["id"] == self.checking,
            l,
        )
    }
    fn page(&self) -> u64 {
        self.page.max(1)
    }
    fn size(&self) -> u64 {
        if self.size == 0 { 20 } else { self.size }
    }
    fn range(&self) -> &str {
        if self.range.is_empty() {
            "1h"
        } else {
            &self.range
        }
    }
    fn load(&mut self, id: &str, effects: &mut Vec<Value>) {
        self.loading = true;
        self.epoch += 1;
        if id.is_empty() {
            let query = format!(
                "nodes?include_primary=true&page_num={}&page_size={}&keyword={}&status={}&sort={}",
                self.page(),
                self.size(),
                enc(self.query.trim()),
                if self.condition.is_empty() {
                    "all"
                } else {
                    &self.condition
                },
                if self.sort.is_empty() {
                    "name"
                } else {
                    &self.sort
                }
            );
            effects.push(request(
                &query,
                "GET",
                None,
                json!({"type":"list","epoch":self.epoch}),
            ));
        } else {
            let base = format!("nodes/{}", enc(id));
            effects.push(json!({"kind":"requests","requests":[{"path":base},{"path":format!("{base}/monitor"),"optional":true},
                {"path":format!("{base}/metrics?range={}",self.range()),"optional":true}],"event":{"type":"node","epoch":self.epoch}}));
        }
    }
    fn find(&self, id: &str) -> Option<&Value> {
        if self.node["id"] == id {
            Some(&self.node)
        } else {
            self.rows.iter().find(|row| row["id"] == id)
        }
    }
    fn open(&mut self, action: &str, id: &str, effects: &mut Vec<Value>) {
        self.dialog = "edit".into();
        self.error.clear();
        self.scan = Value::Null;
        self.selected = id.into();
        self.form = match action {
            "local" => json!({"name":"","host":"","access_mode":"local","ssh_port":22}),
            "edit" => self.find(id).cloned().unwrap_or_default(),
            _ => {
                json!({"name":"","host":"","access_mode":"ssh","ssh_port":22,"ssh_user":"root","auth_method":"password"})
            }
        };
        if action == "local" {
            effects.push(request(
                "nodes/local-info",
                "GET",
                None,
                json!({"type":"local_info"}),
            ));
        }
    }
    fn body(&self) -> Value {
        let mut body = json!({});
        for key in [
            "name",
            "host",
            "access_mode",
            "ssh_port",
            "ssh_user",
            "auth_method",
            "hostname",
            "socket_ifname",
            "ib_hca",
            "fscache",
            "node_exporter_port",
            "nvidia_gpu_exporter_port",
            "ssh_password",
            "ssh_key",
            "sudo_password",
        ] {
            let value = &self.form[key];
            if !value.is_null()
                && value.as_str().is_none_or(|value| {
                    !value.is_empty() || matches!(key, "socket_ifname" | "ib_hca")
                })
            {
                body[key] = value.clone();
            }
        }
        body
    }
    fn failure(&mut self, event: &Value) {
        self.error = event["message"].as_str().unwrap_or("request_failed").into();
    }
}
fn change(state: &mut State, event: &Value, context: &Value, effects: &mut Vec<Value>) {
    let id = field(&context["id"]);
    let action = field(&event["type"]);
    let value = &event["value"];
    let text = field(value);
    let code = field(&event["action"]);
    let ok = event["ok"] == true;
    match action {
        "load" | "refresh" => state.load(id, effects),
        "poll"
            if !state.mirror_task.is_empty()
                && !state.mirror_reading
                && matches!(state.mirror_status.as_str(), "pending" | "running") =>
        {
            state.mirror_reading = true;
            effects.push(request(
                &format!("image-hub:tasks/{}", enc(&state.mirror_task)),
                "GET",
                None,
                json!({"type":"mirror_task"}),
            ));
        }
        "poll" if !state.loading && !state.busy && state.dialog.is_empty() => {
            state.load(id, effects)
        }
        "list" if event["epoch"].as_u64() == Some(state.epoch) => {
            state.loading = false;
            if ok {
                state.rows = items(&value["data"]);
                state.reconcile_power();
                state.stats = value["stats"].clone();
                state.pages = value["pages"].as_u64().unwrap_or(0);
                state.total = value["total"].as_u64().unwrap_or(0);
                if state.pages > 0 && state.page > state.pages {
                    state.page = state.pages;
                    state.load(id, effects);
                }
            } else {
                state.failure(event);
            }
        }
        "node" if event["epoch"].as_u64() == Some(state.epoch) => {
            state.loading = false;
            if ok {
                state.node = value[0].clone();
                state.reconcile_power();
                if value[1].is_object() {
                    state.monitors = items(&value[1]["components"]);
                }
                state.metrics = value[2].clone();
            } else {
                state.failure(event);
            }
        }
        "search" => {
            state.query = text.into();
            state.search_epoch += 1;
            effects.push(json!({"kind":"delay","milliseconds":300,"event":{"type":"search_ready","epoch":state.search_epoch}}));
        }
        "search_ready" if event["epoch"].as_u64() == Some(state.search_epoch) => {
            state.page = 1;
            state.load(id, effects);
        }
        "filter" => {
            match code {
                "condition" => state.condition = text.into(),
                "sort" => state.sort = text.into(),
                "size" => state.size = text.parse().unwrap_or(20),
                "range" => state.range = text.into(),
                _ => return,
            }
            state.page = 1;
            state.load(id, effects);
        }
        "page" => {
            state.page = text
                .parse::<u64>()
                .unwrap_or(1)
                .clamp(1, state.pages.max(1));
            state.load(id, effects);
        }
        "detail" => effects
            .push(json!({"kind":"notify","name":"route","value":format!("/nodes/{}",enc(text))})),
        "back" => effects.push(json!({"kind":"notify","name":"route","value":"/nodes"})),
        "node_management" => effects.push(json!({"kind":"notify","name":"nodes"})),
        "mirror" if !state.busy && !id.is_empty() => {
            state.dialog = "mirror".into();
            state.error.clear();
            state.mirror_image = text.into();
            state.mirror_choice.clear();
            state.mirror_custom.clear();
            state.mirror_task.clear();
            state.mirror_status.clear();
            effects.push(request(
                "image-hub:registry/mirrors",
                "GET",
                None,
                json!({"type":"mirror_catalog"}),
            ));
        }
        "mirror_catalog" if ok => state.mirror_catalog = items(&value["mirrors"]),
        "mirror_catalog" => state.failure(event),
        "mirror_choice" if !state.busy => state.mirror_choice = text.into(),
        "mirror_custom" if !state.busy => state.mirror_custom = text.into(),
        "mirror_submit" if !state.busy && state.dialog == "mirror" => {
            let mirror = if state.mirror_choice == "custom" {
                state.mirror_custom.trim()
            } else {
                &state.mirror_choice
            };
            if (state.mirror_choice == "custom" && mirror.is_empty())
                || !mirror
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
            {
                state.error = "invalid_mirror".into();
                return;
            }
            let arch = match field(&state.node["arch"]) {
                "aarch64" | "arm64" => "linux/arm64",
                "x86_64" | "amd64" => "linux/amd64",
                _ => "all",
            };
            state.busy = true;
            state.error.clear();
            let mirror = if mirror.is_empty() {
                Value::Null
            } else {
                json!(mirror)
            };
            let body = json!({"image":state.mirror_image,"arch":arch,"mirror":mirror,"insecure":false,"timeout_minutes":60,"retry_times":2});
            effects.push(request(
                "image-hub:registry/pull",
                "POST",
                Some(body),
                json!({"type":"mirror_started"}),
            ));
        }
        "mirror_started" => {
            if ok && value["task_id"].is_string() {
                state.mirror_task = field(&value["task_id"]).into();
                state.mirror_status = "pending".into();
            } else {
                state.busy = false;
                state.failure(event);
            }
        }
        "mirror_task" => {
            state.mirror_reading = false;
            if ok {
                state.mirror_status = field(&value["status"]).into();
                match state.mirror_status.as_str() {
                    "succeeded" => {
                        state.dialog.clear();
                        effects.push(request(
                            &format!("nodes/{}/monitor/deploy", enc(id)),
                            "POST",
                            None,
                            json!({"type":"mutated"}),
                        ));
                    }
                    "pending" | "running" => {}
                    _ => {
                        state.busy = false;
                        state.error = value["error"].as_str().unwrap_or("request_failed").into();
                    }
                }
            } else {
                state.busy = false;
                state.mirror_status.clear();
                state.failure(event);
            }
        }
        "new" | "edit" | "local" if !state.busy => state.open(action, text, effects),
        "local_info" if state.dialog == "edit" && state.form["access_mode"] == "local" => {
            if ok {
                for key in ["host", "hostname"] {
                    state.form[key] = value[key].clone();
                }
                if field(&state.form["name"]).is_empty() {
                    state.form["name"] = value["hostname"].clone();
                }
                state.scan = value["scan"].clone();
            } else {
                state.failure(event);
            }
        }
        "form" if !state.busy => state.form[code] = value.clone(),
        "probe"
            if !state.busy
                && !field(&state.form["name"]).trim().is_empty()
                && !field(&state.form["host"]).trim().is_empty() =>
        {
            state.busy = true;
            state.error.clear();
            effects.push(request(
                "nodes/probe",
                "POST",
                Some(state.body()),
                json!({"type":"probed"}),
            ));
        }
        "probed" => {
            state.busy = false;
            if ok {
                state.scan = value.clone();
                for (source, target) in [
                    ("hostname", "hostname"),
                    ("default_socket_ifname", "socket_ifname"),
                    ("suggested_ib_hca", "ib_hca"),
                ] {
                    if field(&state.form[target]).is_empty() {
                        state.form[target] = value[source].clone();
                    }
                }
            } else {
                state.failure(event);
            }
        }
        "save" if !state.busy => {
            if field(&state.form["name"]).trim().is_empty()
                || field(&state.form["host"]).trim().is_empty()
            {
                state.error = "required".into();
                return;
            }
            state.busy = true;
            state.error.clear();
            let (path, method) = if state.selected.is_empty() {
                ("nodes".into(), "POST")
            } else {
                (format!("nodes/{}", enc(&state.selected)), "PUT")
            };
            effects.push(request(
                &path,
                method,
                Some(state.body()),
                json!({"type":"mutated","close":true}),
            ));
        }
        "test" | "rescan" | "monitor" if !state.busy => {
            if state.find(text).is_some() {
                if matches!(action, "test" | "rescan") {
                    state.checking = text.into();
                }
                let operation = if action == "monitor" {
                    "monitor/deploy"
                } else {
                    action
                };
                state.busy = true;
                state.error.clear();
                effects.push(request(
                    &format!("nodes/{}/{operation}", enc(text)),
                    "POST",
                    None,
                    json!({"type":"mutated"}),
                ));
            }
        }
        "delete" | "shutdown" | "reboot" if !state.busy => {
            if let Some(node) = state.find(text) {
                if action != "delete" && !state.can_power(node) {
                    return;
                }
                effects.push(
                    json!({"kind":"confirm","text":format!("{} {}?",code,field(&node["name"])),
                    "event":{"type":"confirmed","operation":action,"id":text,"force":false}}),
                );
            }
        }
        "confirmed" if ok && !state.busy => {
            let node = enc(field(&event["id"]));
            let operation = field(&event["operation"]);
            if operation != "delete"
                && !state
                    .find(field(&event["id"]))
                    .is_some_and(|row| state.can_power(row))
            {
                return;
            }
            let path = format!("nodes/{node}");
            let (path, method, body) = if operation == "delete" {
                (path, "DELETE", None)
            } else {
                (
                    format!("{path}/power"),
                    "POST",
                    Some(json!({"action":operation,"force":event["force"]==true})),
                )
            };
            if matches!(operation, "shutdown" | "reboot") {
                let key = field(&event["id"]);
                let checked = state.find(key).unwrap()["last_checked_at"].clone();
                state.power.insert(key.into(), (operation.into(), checked));
            }
            state.busy = true;
            state.error.clear();
            effects.push(request(&path,method,body,json!({"type":"mutated","operation":operation,"id":event["id"],"force":event["force"]})));
        }
        "mutated" => {
            state.checking.clear();
            state.busy = false;
            if ok {
                if event["close"] == true {
                    state.dialog.clear();
                    state.form = Value::Null;
                }
                if event["operation"] == "delete" && !id.is_empty() {
                    effects.push(json!({"kind":"notify","name":"route","value":"/nodes"}));
                } else {
                    state.load(id, effects);
                }
            } else {
                state.power.remove(field(&event["id"]));
                let operation = field(&event["operation"]);
                if matches!(operation, "shutdown" | "reboot")
                    && event["force"] != true
                    && matches!(field(&event["code"]), "NODE_HAS_SCHEDULER_WORK")
                {
                    let prompt = if field(&context["locale"]).starts_with("zh") {
                        "此节点仍有调度任务，是否强制执行电源操作？"
                    } else {
                        "This node has active Scheduler work. Force the power action?"
                    };
                    effects.push(json!({"kind":"confirm","text":prompt,"event":{"type":"confirmed","operation":operation,"id":event["id"],"force":true}}));
                } else {
                    state.failure(event);
                }
            }
        }
        "close" if !state.busy => {
            state.dialog.clear();
            state.error.clear();
            state.form = Value::Null;
        }
        _ => {}
    }
}

fn button(html: &mut String, label: &str, action: &str, id: &str, extra: &str, disabled: bool) {
    let id = esc(id);
    let disabled = if disabled { " disabled" } else { "" };
    write!(html,r#"<button type="button" class="quiet" data-action="{action}" data-value="{id}" data-operation="{extra}" data-focus="{action}:{id}"{disabled}>{label}</button>"#).unwrap();
}
fn options(
    html: &mut String,
    label: &str,
    action: &str,
    key: &str,
    current: &str,
    values: &[(&str, String)],
) {
    write!(html,r#"<label>{label}<select aria-label="{label}" data-action="{action}" data-operation="{key}" data-focus="{key}">"#).unwrap();
    for (id, name) in values {
        let selected = if *id == current { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{}"{selected}>{name}</option>"#,
            esc(id)
        )
        .unwrap();
    }
    html.push_str("</select></label>");
}
fn error(html: &mut String, state: &State, l: Labels) {
    if state.error.is_empty() {
        return;
    }
    let text = match state.error.as_str() {
        "required" => l(
            "请输入节点名称和主机地址",
            "Enter a node name and host address",
        ),
        "invalid_mirror" => l(
            "请输入有效的镜像源主机名",
            "Enter a valid registry mirror hostname",
        ),
        "request_failed" => l("操作失败，请重试", "Operation failed. Please retry."),
        value => esc(value),
    };
    write!(html, r#"<p class="error" role="alert">{text}</p>"#).unwrap();
}
fn row_buttons(html: &mut String, state: &State, row: &Value, l: Labels) {
    let id = field(&row["id"]);
    for (name, cn, en) in [
        ("test", "测试连接", "Test connection"),
        ("rescan", "重新扫描", "Rescan"),
        ("edit", "编辑", "Edit"),
        ("shutdown", "关机", "Shut down"),
        ("reboot", "重启", "Restart"),
        ("delete", "删除", "Delete"),
    ] {
        if name != "delete" || row["access_mode"] != "local" {
            let text = l(cn, en);
            let blocked = matches!(name, "shutdown" | "reboot") && !state.can_power(row);
            button(html, &text, name, id, &text, state.busy || blocked);
        }
    }
}
fn list(html: &mut String, state: &State, l: Labels) {
    html.push_str(r#"<div class="deployment-filters">"#);
    let search = l("搜索名称或主机", "Search name or host");
    write!(html,r#"<label>{search}<input type="search" value="{}" data-action="search" data-event="input" data-focus="node-search"></label>"#,esc(&state.query)).unwrap();
    let filters = [
        ("all", l("全部节点", "All nodes")),
        ("online", l("在线", "Online")),
        ("offline", l("离线", "Offline")),
        ("busy", l("使用中", "In use")),
        ("fscache", l("启用 FS Cache", "FS Cache enabled")),
    ];
    options(
        html,
        &l("节点状态", "Node state"),
        "filter",
        "condition",
        &state.condition,
        &filters,
    );
    let sort = [
        ("name", l("名称", "Name")),
        ("recent", l("最近更新", "Recently updated")),
        ("status", l("状态", "State")),
    ];
    options(
        html,
        &l("排序", "Sort"),
        "filter",
        "sort",
        &state.sort,
        &sort,
    );
    html.push_str("</div>");
    if state.stats.is_object() {
        write!(
            html,
            "<p>{} {} · {} {} · {} {}</p>",
            l("节点", "Nodes"),
            state.stats["total"],
            l("在线", "Online"),
            state.stats["online"],
            l("使用中", "In use"),
            state.stats["busy"]
        )
        .unwrap();
    }
    html.push_str(r#"<div class="deployment-table"><table><thead><tr>"#);
    for (cn, en) in [
        ("名称", "Name"),
        ("主机", "Host"),
        ("状态", "State"),
        ("架构", "Architecture"),
        ("操作", "Actions"),
    ] {
        write!(html, "<th>{}</th>", l(cn, en)).unwrap();
    }
    html.push_str("</tr></thead><tbody>");
    for row in &state.rows {
        let name = esc(field(&row["name"]));
        html.push_str("<tr><th>");
        button(html, &name, "detail", field(&row["id"]), "", false);
        write!(html,r#"</th><td><code>{}</code><small>{}</small></td><td>{}</td><td>{}</td><td><div class="deployment-actions">"#,
            esc(field(&row["host"])),esc(field(&row["hostname"])),state.badge(row, l),esc(field(&row["arch"]))).unwrap();
        row_buttons(html, state, row, l);
        html.push_str("</div></td></tr>");
    }
    html.push_str("</tbody></table></div>");
    button(
        html,
        &l("上一页", "Previous page"),
        "page",
        &state.page().saturating_sub(1).to_string(),
        "",
        state.page() <= 1,
    );
    write!(
        html,
        " {} / {} · {} ",
        state.page(),
        state.pages.max(1),
        state.total
    )
    .unwrap();
    button(
        html,
        &l("下一页", "Next page"),
        "page",
        &state.page().saturating_add(1).to_string(),
        "",
        state.page() >= state.pages,
    );
}
fn detail(html: &mut String, state: &State, l: Labels) {
    let row = &state.node;
    let id = field(&row["id"]);
    if id.is_empty() {
        return;
    }
    row_buttons(html, state, row, l);
    html.push_str("<dl>");
    for (key, cn, en) in [
        ("name", "名称", "Name"),
        ("host", "主机地址", "Host address"),
        ("hostname", "系统主机名", "System hostname"),
        ("arch", "架构", "Architecture"),
        ("socket_ifname", "NCCL 网卡", "NCCL interface"),
        ("ib_hca", "RDMA 设备", "RDMA device"),
        ("status", "状态", "State"),
        ("monitor_state", "监控状态", "Monitoring state"),
        ("kernel_version", "内核版本", "Kernel version"),
    ] {
        write!(
            html,
            "<div><dt>{}</dt><dd>{}</dd></div>",
            l(cn, en),
            if key == "status" {
                state.badge(row, l)
            } else {
                esc(field(&row[key]))
            }
        )
        .unwrap();
    }
    html.push_str("</dl><ul>");
    for gpu in array(&row["gpu_devices"]) {
        write!(
            html,
            "<li>{} · {}</li>",
            esc(field(&gpu["name"])),
            gpu["memory_total_mib"]
        )
        .unwrap();
    }
    html.push_str("</ul>");
    write!(
        html,
        r#"<section class="inference-settings-section"><h3>{}</h3>"#,
        l("节点监控", "Node monitoring")
    )
    .unwrap();
    button(
        html,
        &l("部署 / 重新部署", "Deploy / Redeploy"),
        "monitor",
        id,
        "",
        state.busy,
    );
    for monitor in &state.monitors {
        let name = esc(field(&monitor["component"]));
        let status = esc(field(&monitor["state"]));
        let reference = esc(field(&monitor["image"]));
        write!(html,r#"<article class="inference-settings-section"><h4>{name} · {status}</h4><dl><div><dt>{}</dt><dd><code>{reference}</code></dd></div><div><dt>{}</dt><dd>{}</dd></div></dl>"#,
            l("镜像","Image"),l("服务 ID","Service ID"),esc(field(&monitor["service_id"]))).unwrap();
        if let Some(error) = monitor["last_error"]
            .as_str()
            .filter(|value| !value.is_empty())
        {
            write!(html, r#"<p class="error" role="alert">{}</p>"#, esc(error)).unwrap();
            button(
                html,
                &l("选择加速镜像源", "Choose a registry mirror"),
                "mirror",
                field(&monitor["image"]),
                "",
                false,
            );
        }
        write!(
            html,
            r#"<details data-disclosure="monitor-{name}"><summary>{}</summary><ol>"#,
            l("部署进度", "Deployment progress")
        )
        .unwrap();
        for step in array(&monitor["steps"]) {
            write!(
                html,
                "<li>{} · {} <small>{}</small></li>",
                esc(field(&step["title"])),
                esc(field(&step["state"])),
                esc(field(&step["detail"]))
            )
            .unwrap();
        }
        html.push_str("</ol></details></article>");
    }
    html.push_str("</section>");
    write!(
        html,
        r#"<section class="inference-settings-section"><div class="metric-heading"><h3>{}</h3>"#,
        l("节点指标", "Node metrics")
    )
    .unwrap();
    let ranges = [
        ("15m", l("15 分钟", "15 minutes")),
        ("1h", l("1 小时", "1 hour")),
        ("6h", l("6 小时", "6 hours")),
        ("24h", l("24 小时", "24 hours")),
    ];
    options(
        html,
        &l("时间范围", "Time range"),
        "filter",
        "range",
        state.range(),
        &ranges,
    );
    html.push_str("</div>");
    crate::inference_detail::metrics::groups(html, &state.metrics, l);
    html.push_str("</section>");
}

fn form(html: &mut String, state: &State, l: Labels) {
    let title = if state.selected.is_empty() {
        l("添加节点", "Add node")
    } else {
        l("编辑节点", "Edit node")
    };
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-label="{title}"><header><h3>{title}</h3>"#).unwrap();
    button(html, &l("关闭", "Close"), "close", "", "", state.busy);
    html.push_str("</header>");
    error(html, state, l);
    let disabled = if state.busy { " disabled" } else { "" };
    write!(html, r#"<form data-submit="save"><fieldset{disabled}>"#).unwrap();
    for (key, cn, en, kind) in [
        ("name", "节点名称", "Node name", "text"),
        ("host", "主机地址", "Host address", "text"),
        ("ssh_port", "SSH 端口", "SSH port", "number"),
        ("ssh_user", "SSH 用户", "SSH user", "text"),
        ("socket_ifname", "NCCL 网卡", "NCCL interface", "text"),
        ("ib_hca", "RDMA 设备", "RDMA device", "text"),
        (
            "node_exporter_port",
            "系统监控端口",
            "System exporter port",
            "number",
        ),
        (
            "nvidia_gpu_exporter_port",
            "GPU 监控端口",
            "GPU exporter port",
            "number",
        ),
    ] {
        if state.form["access_mode"] == "local" && matches!(key, "ssh_port" | "ssh_user") {
            continue;
        }
        let value = if state.form[key].is_number() {
            state.form[key].to_string()
        } else {
            esc(field(&state.form[key]))
        };
        let required = if matches!(key, "name" | "host") {
            " required"
        } else {
            ""
        };
        let limits = if kind == "number" {
            r#" min="1" max="65535""#
        } else {
            ""
        };
        write!(html,r#"<label>{}<input type="{kind}" data-action="form" data-event="input" data-operation="{key}" data-focus="{key}" value="{value}"{required}{limits}></label>"#,l(cn,en)).unwrap();
    }
    if state.form["access_mode"] != "local" {
        let choices = [
            ("password", l("SSH 密码", "SSH password")),
            ("key", l("SSH 私钥", "SSH private key")),
        ];
        options(
            html,
            &l("认证方式", "Authentication"),
            "form",
            "auth_method",
            field(&state.form["auth_method"]),
            &choices,
        );
        if state.form["auth_method"] == "key" {
            let name = l("SSH 私钥", "SSH private key");
            write!(html,r#"<label>{name}<textarea aria-label="{name}" data-action="form" data-event="input" data-operation="ssh_key" data-focus="ssh_key" data-private-field="ssh_key"></textarea></label>"#).unwrap();
        } else {
            let name = l("SSH 密码", "SSH password");
            write!(html,r#"<label>{name}<input type="password" data-action="form" data-event="input" data-operation="ssh_password" data-focus="ssh_password" data-private-field="ssh_password"></label>"#).unwrap();
        }
        let name = l("sudo 密码（可选）", "sudo password (optional)");
        write!(html,r#"<label>{name}<input type="password" data-action="form" data-event="input" data-operation="sudo_password" data-focus="sudo_password" data-private-field="sudo_password"></label>"#).unwrap();
    }
    let checked = if state.form["fscache"] == true {
        " checked"
    } else {
        ""
    };
    write!(html,r#"<label><input type="checkbox" data-action="form" data-operation="fscache"{checked}>{}</label>"#,l("启用 FS Cache","Enable FS Cache")).unwrap();
    if !state.scan.is_null() {
        write!(
            html,
            "<p>{} · {} · {}</p>",
            esc(field(&state.scan["hostname"])),
            esc(field(&state.scan["arch"])),
            esc(field(&state.scan["gpu"]["vendor"]))
        )
        .unwrap();
        for interface in array(&state.scan["interfaces"]) {
            write!(html, "<small>{}</small>", esc(field(&interface["name"]))).unwrap();
        }
    }
    if state.form["access_mode"] != "local" {
        button(
            html,
            &l("扫描环境", "Scan environment"),
            "probe",
            "",
            "",
            state.busy,
        );
    }
    write!(
        html,
        r#"<button type="submit">{}</button></fieldset></form></dialog>"#,
        l("连接并保存", "Connect and save")
    )
    .unwrap();
}
fn mirror_form(html: &mut String, state: &State, l: Labels) {
    let heading = l("选择监控镜像源", "Monitoring image mirror");
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-label="{heading}"><header><h3>{heading}</h3>"#).unwrap();
    button(html, &l("关闭", "Close"), "close", "", "", state.busy);
    write!(
        html,
        r#"</header><p><code>{}</code></p>"#,
        esc(&state.mirror_image)
    )
    .unwrap();
    error(html, state, l);
    let disabled = if state.busy { " disabled" } else { "" };
    write!(
        html,
        r#"<form data-submit="mirror_submit"><fieldset{disabled}>"#
    )
    .unwrap();
    let registry = state
        .mirror_image
        .split_once('/')
        .map_or("docker.io", |(registry, _)| registry);
    let mut choices = vec![
        ("", l("直接访问上游", "Direct upstream")),
        ("custom", l("自定义镜像源", "Custom mirror")),
    ];
    for mirror in state
        .mirror_catalog
        .iter()
        .filter(|mirror| field(&mirror["upstream_registry"]).eq_ignore_ascii_case(registry))
    {
        let host = field(&mirror["host"]);
        choices.push((host, esc(host)));
    }
    options(
        html,
        &l("加速镜像源", "Registry mirror"),
        "mirror_choice",
        "monitor-mirror",
        &state.mirror_choice,
        &choices,
    );
    if state.mirror_choice == "custom" {
        write!(html,r#"<label>{}<input required data-action="mirror_custom" data-event="input" data-focus="monitor-custom-mirror" value="{}"></label>"#,
            l("镜像源主机","Mirror host"),esc(&state.mirror_custom)).unwrap();
    }
    write!(
        html,
        r#"<button type="submit">{}</button></fieldset></form>"#,
        l("下载并重新部署", "Download and redeploy")
    )
    .unwrap();
    if state.busy {
        write!(
            html,
            r#"<p role="status">{}</p>"#,
            l("正在准备镜像", "Preparing image")
        )
        .unwrap();
    }
    html.push_str("</dialog>");
}

fn render(state: &State, context: &Value) -> String {
    let l: Labels = if field(&context["locale"]).starts_with("zh") {
        cn
    } else {
        en
    };
    let id = field(&context["id"]);
    let title = if id.is_empty() {
        l("节点监控", "Node monitoring")
    } else {
        esc(state.node["name"].as_str().unwrap_or(id))
    };
    let mut html = format!(
        r#"<section class="section panel"><div class="section-title"><h2>{title}</h2><div class="deployment-actions">"#
    );
    if id.is_empty() {
        button(
            &mut html,
            &l("添加 SSH 节点", "Add SSH node"),
            "new",
            "",
            "",
            state.busy,
        );
        if !state.rows.iter().any(|row| row["access_mode"] == "local") {
            button(
                &mut html,
                &l("添加主节点", "Add primary node"),
                "local",
                "",
                "",
                state.busy,
            );
        }
        button(
            &mut html,
            &l("节点管理", "Node management"),
            "node_management",
            "",
            "",
            false,
        );
    } else {
        button(
            &mut html,
            &l("返回节点列表", "Back to nodes"),
            "back",
            "",
            "",
            false,
        );
    }
    button(
        &mut html,
        &l("刷新", "Refresh"),
        "refresh",
        "",
        "",
        state.loading,
    );
    html.push_str("</div></div>");
    if state.dialog.is_empty() {
        error(&mut html, state, l);
    }
    if id.is_empty() {
        list(&mut html, state, l);
    } else {
        detail(&mut html, state, l);
    }
    if state.dialog == "edit" {
        form(&mut html, state, l);
    } else if state.dialog == "mirror" {
        mirror_form(&mut html, state, l);
    }
    html.push_str("</section>");
    html
}
pub(crate) fn update(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    if input["event"]["type"] == "labels" {
        return json!([]);
    }
    let mut state = serde_json::from_value(input["state"].clone()).unwrap_or_default();
    let mut effects = Vec::new();
    change(&mut state, &input["event"], &input["context"], &mut effects);
    let html = render(&state, &input["context"]);
    json!({"html":html,"state":state,"effects":effects,"privateFields":{
        "ssh_key":state.form["ssh_key"],"ssh_password":state.form["ssh_password"],"sudo_password":state.form["sudo_password"]
    }})
}

#[cfg(test)]
mod power_tests {
    use super::*;
    #[test]
    fn power_actions_follow_connectivity_and_confirmation() {
        let mut state = State::default();
        let mut effects = vec![];
        let ctx = json!({});
        for (status, tone) in [
            ("online", "on"),
            ("offline", "off"),
            ("preparing", "pending"),
            ("shutdown", "off"),
            ("unknown", "pending"),
        ] {
            state.rows = vec![json!({"id":"n","status":status,"last_checked_at":"t1"})];
            let mut html = String::new();
            list(&mut html, &state, cn);
            assert!(html.contains(&format!("infer-power-{tone}")));
            for op in ["shutdown", "reboot"] {
                let button = html
                    .split(&format!("data-action=\"{op}\""))
                    .nth(1)
                    .unwrap()
                    .split('>')
                    .next()
                    .unwrap();
                assert_eq!(button.contains(" disabled"), status != "online");
                effects.clear();
                change(
                    &mut state,
                    &json!({"type":op,"value":"n"}),
                    &ctx,
                    &mut effects,
                );
                assert_eq!(effects.len(), usize::from(status == "online"));
            }
        }
        change(
            &mut state,
            &json!({"type":"test","value":"n"}),
            &ctx,
            &mut effects,
        );
        assert!(state.badge(&state.rows[0], cn).contains("准备中"));
        change(
            &mut state,
            &json!({"type":"mutated","ok":true}),
            &ctx,
            &mut effects,
        );
        effects.clear();
        let confirm = json!({"type":"confirmed","operation":"shutdown","id":"n","ok":true});
        change(&mut state, &confirm, &ctx, &mut effects);
        assert!(effects.is_empty());
        state.rows[0]["status"] = json!("online");
        change(&mut state, &confirm, &ctx, &mut effects);
        assert!(state.badge(&state.rows[0], en).contains("Shutting down"));
        change(
            &mut state,
            &json!({"type":"mutated","operation":"shutdown","id":"n","ok":false}),
            &ctx,
            &mut effects,
        );
        assert!(state.can_power(&state.rows[0]));
        change(&mut state, &confirm, &ctx, &mut effects);
        state.reconcile_power();
        assert!(!state.can_power(&state.rows[0]));
        state.rows[0]["last_checked_at"] = json!("t2");
        state.reconcile_power();
        assert!(state.can_power(&state.rows[0]));
    }
}
