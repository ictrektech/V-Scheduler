use super::{State, active, editable, missing_nodes, values};
use crate::{escape_markup as esc, field, icons::icon};
use serde_json::Value;
use std::fmt::Write;

type Labels = fn(&str, &str) -> String;
fn zh(cn: &str, _: &str) -> String {
    esc(cn)
}
fn en(_: &str, en: &str) -> String {
    esc(en)
}
fn lang(context: &Value) -> Labels {
    if field(&context["locale"]).starts_with("zh") {
        zh
    } else {
        en
    }
}

pub(super) fn confirm(context: &Value, action: &str, name: &str) -> String {
    let cn = field(&context["locale"]).starts_with("zh");
    let prompt = match (action, cn) {
        ("delete", true) => "删除部署配置",
        ("delete", false) => "Delete deployment",
        ("force_stop", true) => "强制停止部署",
        ("force_stop", false) => "Force stop deployment",
        (_, true) => "停止部署",
        (_, false) => "Stop deployment",
    };
    format!("{prompt} {name}?")
}

fn button(html: &mut String, label: &str, action: &str, value: &str, disabled: bool) {
    let value = esc(value);
    let disabled = if disabled { " disabled" } else { "" };
    write!(html,r#"<button type="button" class="quiet" data-action="{action}" data-value="{value}" data-focus="{action}:{value}"{disabled}>{label}</button>"#).unwrap();
}

fn state_label(l: Labels, status: &str) -> String {
    match status {
        "all" => l("全部状态", "All states"),
        "running" => l("运行中", "Running"),
        "starting" => l("启动中", "Starting"),
        "stopping" => l("停止中", "Stopping"),
        "stopped" => l("已停止", "Stopped"),
        "degraded" => l("降级", "Degraded"),
        "failed" => l("失败", "Failed"),
        "" => "–".into(),
        _ => esc(status),
    }
}

fn option(html: &mut String, value: &str, label: &str, chosen: bool, disabled: bool) {
    let selected = if chosen { " selected" } else { "" };
    let disabled = if disabled { " disabled" } else { "" };
    write!(
        html,
        r#"<option value="{}"{selected}{disabled}>{label}</option>"#,
        esc(value)
    )
    .unwrap();
}

fn select(
    html: &mut String,
    label: &str,
    action: &str,
    name: &str,
    current: &str,
    items: &[(String, String)],
) {
    write!(html,r#"<label>{label}<select aria-label="{label}" data-action="{action}" data-operation="{name}" data-focus="{name}">"#).unwrap();
    for (key, item) in items {
        option(html, key, item, key == current, false);
    }
    html.push_str("</select></label>");
}

fn error(html: &mut String, state: &State, l: Labels) {
    if state.error.is_empty() {
        return;
    }
    let message = match state.error.as_str() {
        "session_write" => l("登录已中断，操作未自动重试。请核对状态后重新提交。", "Sign-in interrupted. Check the current state before resubmitting. The action was not retried."),
        "required" => l(
            "请填写部署名称、卡片版本及主节点",
            "Enter a deployment name, card version and head node",
        ),
        "serve_range" => l("请输入 1–65535 的整数端口", "Enter an integer port from 1 to 65535"),
        "proxy_range" => l("请输入 62000–62019 的整数端口", "Enter an integer port from 62000 to 62019"),
        "weight_required" => l("请选择已下载的模型权重", "Select downloaded model weights"),
        "invalid_images" => l(
            "镜像覆盖需要是有效的镜像数组",
            "Image overrides require a valid image array",
        ),
        "invalid_env" => l(
            "环境变量名称无效或与卡片参数重复",
            "An environment variable name is invalid or duplicates a card parameter",
        ),
        "request_failed" => l("操作失败，请重试", "Operation failed. Please retry."),
        text => esc(text),
    };
    write!(html, r#"<p class="error" role="alert">{message}</p>"#).unwrap();
}

fn notice(html: &mut String, state: &State, l: Labels) {
    let text = match state.notice.as_str() {
        "saved" => l("部署配置已保存", "Deployment saved"),
        "submitted" => l("操作已提交", "Deployment action submitted"),
        "missing_nodes" => l(
            "已移除失效节点，请重新选择执行节点",
            "Unavailable nodes were removed. Select replacement nodes.",
        ),
        "node_limit" => l(
            "节点已按卡片限制裁剪",
            "Node selection was trimmed to the card limit",
        ),
        _ => return,
    };
    write!(html, r#"<p role="status">{text}</p>"#).unwrap();
}

pub(super) fn page(state: &State, context: &Value) -> String {
    let l = lang(context);
    let mut html = format!(
        r#"<section class="section panel inference-deployments"><div class="section-title"><h2>{}</h2><div class="deployment-actions">"#,
        l("部署列表", "Deployments")
    );
    button(
        &mut html,
        &format!("{}{}", icon("refresh"), l("刷新", "Refresh")),
        "refresh",
        "",
        state.reading,
    );
    button(
        &mut html,
        &format!("{}{}", icon("plus"), l("新建部署", "New deployment")),
        "new",
        "",
        !state.pending.is_empty(),
    );
    html.push_str("</div></div>");
    if state.dialog.is_empty() {
        error(&mut html, state, l);
        notice(&mut html, state, l);
    }
    if state.stats.is_object() {
        html.push_str(r#"<div class="deployment-stats">"#);
        for (key, glyph, cn, en) in [
            ("total", "layers", "部署总数", "Deployments"),
            (
                "running",
                "activity",
                "启动中及已启动",
                "Starting or started",
            ),
            ("stopped", "pause", "已停止", "Stopped"),
            ("failed", "alert", "失败", "Failed"),
        ] {
            write!(
                html,
                r#"<div data-state="{key}">{}<span>{}</span><strong>{}</strong></div>"#,
                icon(glyph),
                l(cn, en),
                state.stats[key].as_u64().unwrap_or_default()
            )
            .unwrap();
        }
        html.push_str("</div>");
    }
    let search = l("搜索部署", "Search deployments");
    write!(html,r#"<div class="deployment-filters deployment-search"><label>{}<input type="search" placeholder="{search}" aria-label="{search}" value="{}" data-action="search" data-event="input" data-focus="deployment-search"></label>"#,icon("search"),esc(&state.query)).unwrap();
    let statuses = [
        "all", "running", "starting", "stopping", "stopped", "degraded", "failed",
    ]
    .map(|key| (key.into(), state_label(l, key)));
    select(
        &mut html,
        &l("运行状态", "State"),
        "filter",
        "status",
        &state.status,
        &statuses,
    );
    let mut cards = vec![("all".into(), l("全部卡片", "All model cards"))];
    for card in &state.cards {
        let id = field(&card["model_id"]);
        let name = field(&card["name"]);
        cards.push((id.into(), esc(if name.is_empty() { id } else { name })));
    }
    select(
        &mut html,
        &l("模型卡片", "Model card"),
        "filter",
        "card",
        &state.card_filter,
        &cards,
    );
    let sorts = [
        ("name".into(), l("名称", "Name")),
        ("recent".into(), l("最近更新", "Recently updated")),
        ("state".into(), l("运行状态", "State")),
    ];
    select(
        &mut html,
        &l("排序", "Sort"),
        "filter",
        "sort",
        &state.sort,
        &sorts,
    );
    html.push_str("</div>");
    if !state.rows.is_empty() {
        table(&mut html, state, l);
    } else {
        write!(
            html,
            "<p>{}</p>",
            if state.reading {
                l("正在读取部署…", "Loading deployments…")
            } else {
                l("没有符合条件的部署", "No matching deployments")
            }
        )
        .unwrap();
    }
    html.push_str(r#"<div class="deployment-filters deployment-pager">"#);
    button(
        &mut html,
        &l("上一页", "Previous page"),
        "page",
        &state.page.saturating_sub(1).to_string(),
        state.page <= 1,
    );
    write!(
        html,
        "<span>{} / {} · {} {}</span>",
        state.page,
        state.pages.max(1),
        state.total,
        l("个部署", "deployments")
    )
    .unwrap();
    button(
        &mut html,
        &l("下一页", "Next page"),
        "page",
        &state.page.saturating_add(1).to_string(),
        state.page >= state.pages,
    );
    let sizes = [10, 20, 50, 100].map(|size| (size.to_string(), size.to_string()));
    select(
        &mut html,
        &l("每页数量", "Page size"),
        "filter",
        "page_size",
        &state.page_size.to_string(),
        &sizes,
    );
    html.push_str("</div>");
    if state.dialog == "form" {
        form(&mut html, state, context, l);
    }
    if state.dialog == "resources" {
        resources(&mut html, state, l);
    }
    html.push_str("</section>");
    html
}

pub(crate) fn version_badge(row: &Value) -> String {
    field(&row["plaza_model_id"])
        .split_once('@')
        .filter(|(key, version)| !key.is_empty() && !version.is_empty())
        .map(|(_, version)| {
            format!(
                r#"<span class="model-version">v{}</span>"#,
                esc(version.trim_start_matches('v'))
            )
        })
        .unwrap_or_default()
}

pub(crate) fn status_badges(row: &Value, l: Labels) -> String {
    // Keep the controller lifecycle intact for stop, cleanup and auto-recovery.
    let unhealthy = row["state"] == "running" && row["health_status"] == "unhealthy";
    let detail = field(&row["last_error"]);
    let missing = unhealthy
        && ((detail.contains("容器") && detail.contains("未运行"))
            || detail
                .to_ascii_lowercase()
                .contains("container is not running"));
    let status = if missing {
        l("推理容器未运行", "Inference container down")
    } else if unhealthy {
        l("健康检查失败", "Health check failed")
    } else {
        state_label(l, field(&row["state"]))
    };
    let phase = if unhealthy {
        "degraded".into()
    } else {
        esc(field(&row["state"]))
    };
    let health_key = esc(field(&row["health_status"]));
    let health = match field(&row["health_status"]) {
        "unhealthy" if missing && row["auto_restart_policy"] == "never" => l(
            "自动重启已关闭，停止后可重新启动",
            "Auto restart off. Stop, then start again.",
        ),
        "unhealthy" if missing && row["auto_restart_policy"] == "unless-stop" => l(
            "已启用自动恢复，请查看部署进度",
            "Auto recovery enabled. Check deployment progress.",
        ),
        "healthy" => l("健康", "Healthy"),
        "unhealthy" => l("异常", "Unhealthy"),
        "unknown" => l("健康状态未知", "Health unknown"),
        other => esc(other),
    };
    format!(
        r#"<div class="deployment-badges"><span class="deploy-status" data-state="{phase}">{status}</span><span class="deploy-health" data-health="{health_key}">{health}</span></div>"#
    )
}

fn table(html: &mut String, state: &State, l: Labels) {
    html.push_str(r#"<div class="deployment-table"><table><thead><tr>"#);
    for (cn, en) in [
        ("部署与模型", "Deployment / model"),
        ("主节点", "Head node"),
        ("状态", "State"),
        ("更新时间", "Updated"),
        ("操作", "Actions"),
    ] {
        write!(html, "<th scope=\"col\">{}</th>", l(cn, en)).unwrap();
    }
    html.push_str("</tr></thead><tbody>");
    for row in &state.rows {
        let id = field(&row["id"]);
        let nodes = values(&row["nodes"]);
        let head = nodes
            .iter()
            .find(|node| node["role"] == "head")
            .or_else(|| nodes.first())
            .unwrap_or(&Value::Null);
        let head_name = head["name"]
            .as_str()
            .filter(|text| !text.is_empty())
            .or_else(|| head["host"].as_str())
            .unwrap_or("–");
        let name = esc(field(&row["name"]));
        let node_count = values(&row["node_ids"]).len();
        let timestamp = esc(field(&row["updated_at"]));
        let card = esc(field(&row["card_name"]));
        let model = esc(field(&row["effective_weight_id"]));
        let avatar = crate::icons::model_avatar(field(&row["family"]));
        let badges = status_badges(row, l);
        let version = version_badge(row);
        let host = esc(field(&head["host"]));
        let address = if host == esc(head_name) {
            String::new()
        } else {
            host
        };
        write!(html, r#"<tr class="deployment-row"><th scope="row"><div class="deployment-identity">{avatar}<div>"#).unwrap();
        button(html, &name, "detail", id, false);
        write!(
            html,
            r#"<small>{card} {version}</small><small>{model}</small></div></div></th>
            <td>{}<small>{address}</small><small>{node_count} {}</small></td>
            <td>{badges}</td>
            <td><time datetime="{timestamp}" data-local-date>{timestamp}</time></td>
            <td><div class="deployment-actions">"#,
            esc(head_name),
            l("个节点", "nodes")
        )
        .unwrap();
        let busy = !state.pending.is_empty();
        if active(row) {
            button(html, &l("停止", "Stop"), "stop", id, busy);
            button(html, &l("强制停止", "Force stop"), "force_stop", id, busy);
        } else {
            button(
                html,
                &l("启动", "Start"),
                "start",
                id,
                busy || missing_nodes(row),
            );
        }
        if editable(row) {
            button(html, &l("编辑", "Edit"), "edit", id, busy);
            button(html, &l("删除", "Delete"), "delete", id, busy);
        }
        button(html, &l("详情", "Details"), "detail", id, false);
        if missing_nodes(row) {
            write!(
                html,
                r#"<small>{}</small>"#,
                l(
                    "需替换已删除节点",
                    "Replace unavailable nodes before starting"
                )
            )
            .unwrap();
        }
        html.push_str("</div></td></tr>");
        if matches!(field(&row["state"]), "failed" | "degraded")
            || !field(&row["diagnosis"]).trim().is_empty()
            || !field(&row["last_error"]).trim().is_empty()
        {
            html.push_str(r#"<tr class="deployment-problem"><td colspan="5">"#);
            super::diagnostic(html, row, l);
            html.push_str("</td></tr>");
        }
    }
    html.push_str("</tbody></table></div>");
}

fn input(
    html: &mut String,
    label: &str,
    action: &str,
    name: &str,
    value: &Value,
    kind: &str,
    limits: &str,
) {
    let checked = if kind == "checkbox" && *value == true {
        " checked"
    } else {
        ""
    };
    let extra = if kind == "password" {
        r#" data-private-field="serve-api-key" autocomplete="off""#
    } else {
        ""
    };
    let value = if value.is_number() {
        value.to_string()
    } else if matches!(kind, "password" | "checkbox") {
        String::new()
    } else {
        esc(field(value))
    };
    let event = if kind == "checkbox" {
        "change"
    } else {
        "input"
    };
    write!(html,r#"<label>{label}<input type="{kind}" value="{value}" data-action="{action}" data-event="{event}" data-operation="{}" data-focus="{}"{checked}{extra} {limits}></label>"#,esc(name),esc(name)).unwrap();
}

fn form(html: &mut String, state: &State, context: &Value, l: Labels) {
    let f = &state.form;
    let disabled = if state.pending.is_empty() {
        ""
    } else {
        " disabled"
    };
    let name = if state.selected.is_empty() {
        l("新建部署", "New deployment")
    } else {
        l("编辑部署", "Edit deployment")
    };
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" data-scroll="deployment-form" aria-labelledby="inference-form-title"><header><h3 id="inference-form-title">{name}</h3>"#).unwrap();
    button(
        html,
        &l("关闭", "Close"),
        "close",
        "",
        !state.pending.is_empty(),
    );
    html.push_str("</header>");
    error(html, state, l);
    notice(html, state, l);
    write!(html, r#"<form data-submit="save"><fieldset{disabled}>"#).unwrap();
    write!(
        html,
        r#"<h4 class="deploy-step"><span>1</span>{}</h4>"#,
        l("模型与权重", "Model and weights")
    )
    .unwrap();
    input(
        html,
        &l("部署名称", "Deployment name"),
        "form",
        "name",
        &f["name"],
        "text",
        "required",
    );
    let mut cards = vec![(String::new(), l("选择卡片", "Select card"))];
    for card in state.cards.iter().filter(|card| {
        card["model_id"] == f["card_id"]
            || values(&card["versions"])
                .iter()
                .any(|version| version["state"] == "available")
    }) {
        let id = field(&card["model_id"]);
        let label = card["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .unwrap_or(id);
        cards.push((id.into(), esc(label)));
    }
    select(
        html,
        &l("部署卡片", "Deployment card"),
        "form",
        "card_id",
        field(&f["card_id"]),
        &cards,
    );
    let card = state.card();
    let versions = values(&card["versions"])
        .iter()
        .filter(|version| version["state"] == "available" || version["version"] == f["version"])
        .map(|version| {
            let value = field(&version["version"]);
            (value.into(), esc(value))
        })
        .collect::<Vec<_>>();
    select(
        html,
        &l("卡片版本", "Card version"),
        "form",
        "version",
        field(&f["version"]),
        &versions,
    );
    if !field(&card["model"]).is_empty() {
        let mut variants = vec![(String::new(), l("选择权重来源", "Select weight source"))];
        variants.extend(state.variants.iter().map(|variant| {
            let value = field(&variant["source"]);
            (value.into(), esc(value))
        }));
        select(
            html,
            &l("权重来源", "Weight source"),
            "form",
            "hub_source",
            field(&f["hub_source"]),
            &variants,
        );
    }
    write!(
        html,
        r#"<h4 class="deploy-step"><span>2</span>{}</h4>"#,
        l("执行节点", "Execution nodes")
    )
    .unwrap();
    let nodes = l("执行节点", "Execution nodes");
    write!(html,r#"<label>{nodes}<select multiple required aria-label="{nodes}" data-action="form" data-operation="node_ids" data-focus="deployment-nodes">"#).unwrap();
    let label = |node: &Value| {
        if node["access_mode"] == "local" {
            l("主节点（本机）", "Primary node (local)")
        } else {
            let name = node["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| field(&node["hostname"]));
            format!("{} · {}", esc(name), esc(field(&node["host"])))
        }
    };
    let chosen = values(&f["node_ids"]);
    for node in &state.nodes {
        let id = field(&node["id"]);
        option(
            html,
            id,
            &label(node),
            chosen.contains(&node["id"]),
            node["access_mode"] == "local" && state.primary_access == Some(false),
        );
    }
    html.push_str("</select></label>");
    let head = state
        .nodes
        .iter()
        .filter(|node| chosen.contains(&node["id"]))
        .map(|node| (field(&node["id"]).into(), label(node)))
        .collect::<Vec<_>>();
    select(
        html,
        &l("主执行节点", "Head node"),
        "form",
        "head_node_id",
        field(&f["head_node_id"]),
        &head,
    );
    write!(
        html,
        r#"<h4 class="deploy-step"><span>3</span>{}</h4>"#,
        l("服务接入", "Service access")
    )
    .unwrap();
    for (key, cn, en, kind, limits) in [
        (
            "serve_model_name",
            "接入模型名",
            "Served model name",
            "text",
            "",
        ),
        (
            "serve_api_key",
            "服务 API Key（留空保留）",
            "Service API key (leave empty to keep)",
            "password",
            "",
        ),
        (
            "serve_url_prefix",
            "请求路径前缀",
            "Request path prefix",
            "text",
            "",
        ),
        (
            "serve_port",
            "推理端口",
            "Inference port",
            "text",
            r#"inputmode="numeric" pattern="[0-9]{1,5}""#,
        ),
        (
            "register_gateway",
            "注册到「模型与上游」的 modelinfer 分组",
            "Register in Models & Upstreams under modelinfer",
            "checkbox",
            "",
        ),
        (
            "local_proxy_enabled",
            "开启本地反代",
            "Enable local reverse proxy",
            "checkbox",
            "",
        ),
    ] {
        input(html, &l(cn, en), "form", key, &f[key], kind, limits);
    }
    let manual = f["proxy_mode"] == "manual";
    select(html, &l("反代端口","Proxy port"), "form", "proxy_mode",
        if manual { "manual" } else { "auto" }, &[
            ("auto".into(), l("自动分配（62000–62019）","Automatic (62000–62019)")),
            ("manual".into(), l("手动指定","Manual")),
        ]);
    if !manual {
        let label = match f["suggested_port"].as_u64() {
            Some(0) => l("暂无可用端口，请检查端口占用", "No free port detected. Check listeners."),
            Some(port) => format!("{} {port}", l("预计监听端口（启动时复查）", "Suggested port (checked again on start)")),
            None => l("启动时检查空闲端口", "Checked on start"),
        };
        write!(html, "<small>{label}</small>").unwrap();
    }
    if manual {
        input(html, &l("监听端口（62000–62019）","Listening port (62000–62019)"),
            "form", "local_proxy_port", &f["local_proxy_port"], "text", r#"inputmode="numeric" pattern="620[01][0-9]" required"#);
    }
    write!(
        html,
        r#"<h4 class="deploy-step"><span>4</span>{}</h4>"#,
        l("自动重启", "Auto restart")
    )
    .unwrap();
    let policies = [
        ("never".into(), l("不重启", "Never")),
        (
            "unless-stop".into(),
            l("除非手动停止", "Unless manually stopped"),
        ),
    ];
    select(
        html,
        &l("自动重启策略", "Restart policy"),
        "form",
        "auto_restart_policy",
        field(&f["auto_restart_policy"]),
        &policies,
    );
    input(
        html,
        &l("连续探活失败阈值", "Consecutive probe failures"),
        "form",
        "auto_restart_fail_count",
        &f["auto_restart_fail_count"],
        "number",
        "min=\"1\" max=\"100\"",
    );
    write!(
        html,
        r#"<h4 class="deploy-step"><span>5</span>{}</h4>"#,
        l("高级设置", "Advanced settings")
    )
    .unwrap();
    let manifest = state.manifest();
    let stages = [
        "init-env", "fetch-data", "pre-start", "start", "wait-ready", "health-probe",
        "pre-stop", "stop", "cleanup-data", "teardown-env",
    ];
    if stages.iter().any(|stage| manifest["lifecycle"].get(*stage).is_some()) {
        write!(html, r#"<details data-disclosure="deployment-order"><summary>{}</summary><p>{}</p><div class="deployment-orders">"#,
            l("阶段节点顺序", "Node order by stage"),
            l("并行时，主节点和工作节点同时开始，全部结束后才进入下一阶段。若工作节点依赖主节点生成的文件，请使用主节点优先。",
              "Parallel runs the head and workers together and waits for all nodes before continuing. Use head first if workers need files produced by the head.")).unwrap();
        let choices = [
            ("head-first", l("主节点优先", "Head first")),
            ("worker-first", l("工作节点优先（正序）", "Workers first (ascending)")),
            ("worker-first-reverse", l("工作节点优先（逆序）", "Workers first (descending)")),
            ("parallel", l("全部节点并行", "All nodes in parallel")),
        ];
        for stage in stages {
            if manifest["lifecycle"].get(stage).is_none() { continue; }
            let inherited = choices.iter().find(|(key, _)| manifest["lifecycle-order"][stage] == *key)
                .unwrap_or(&choices[0]);
            let mut options = vec![(String::new(), format!("{} · {}", l("跟随卡片", "Use card"), inherited.1))];
            options.extend(choices.iter().map(|(key, label)| (key.to_string(), label.clone())));
            select(html, stage, "stage-order", stage, field(&f["lifecycle_order"][stage]), &options);
        }
        html.push_str("</div></details>");
    }
    write!(
        html,
        r#"<details data-disclosure="deployment-card"><summary>{} <small>{}</small></summary><div class="card-fields">"#,
        l("卡片参数", "Model card parameters"),
        values(&manifest["configs"]).len()
    )
    .unwrap();
    let configs = values(&manifest["configs"]);
    let (fields, switches): (Vec<_>, Vec<_>) =
        configs.iter().partition(|spec| spec["type"] != "boolean");
    for spec in fields.into_iter().chain(switches) {
        let name = field(&spec["name"]);
        let locale = field(&context["locale"]);
        let title = spec["title"]
            .as_str()
            .or_else(|| spec["title"].get(locale).and_then(Value::as_str))
            .unwrap_or(name);
        let kind = match field(&spec["type"]) {
            "integer" | "number" => "number",
            "boolean" => "checkbox",
            _ => "text",
        };
        input(
            html,
            &esc(title),
            "config",
            name,
            &f["configs"][name],
            kind,
            if spec["type"] == "number" {
                "step=\"any\""
            } else {
                ""
            },
        );
    }
    html.push_str("</div></details>");
    write!(
        html,
        r#"<details data-disclosure="deployment-overrides"><summary>{}</summary>"#,
        l(
            "权重、镜像与环境覆盖",
            "Weight, image and environment overrides"
        )
    )
    .unwrap();
    let mut weights = vec![(String::new(), l("卡片默认权重", "Default card weights"))];
    for weight in &state.weights {
        let id = format!(
            "{}:{}",
            field(&weight["source"]),
            field(&weight["model_id"])
        );
        weights.push((id.clone(), esc(&id)));
    }
    let weight = if f["weight_override"].is_null() {
        String::new()
    } else {
        format!(
            "{}:{}",
            field(&f["weight_override"]["source"]),
            field(&f["weight_override"]["model_id"])
        )
    };
    select(
        html,
        &l("权重覆盖", "Weight override"),
        "form",
        "weight_override",
        &weight,
        &weights,
    );
    if let Some(images) = super::versions::current(f, &manifest) {
        if !images.is_empty() {
            button(html,&l("查看同列镜像版本","Find image versions in the same column"),"load_images","",state.catalog=="loading");
            let hint = match state.catalog.as_str() {
                Some("loading") => l("正在读取镜像版本…","Loading image versions…"),
                Some("failed") => l("无法读取镜像表，可保留当前版本或手动填写。","Catalog unavailable. Keep the current image or edit it manually."),
                _ => l("仅修改本次部署。请确认所选版本已在目标节点可用。","Changes apply to this deployment only. Verify availability on target nodes."),
            };
            write!(html,"<p class=muted>{hint}</p>").unwrap();
            if state.catalog.is_array() {
                for (i, original) in values(&manifest["images"]).iter().enumerate() {
                    let current = super::versions::reference(&images[i]);
                    let (column, refs) = super::versions::choices(&state.catalog, original);
                    let mut options = vec![(current.to_string(),esc(current))];
                    for item in refs {
                        if item != current { options.push((item.to_owned(),esc(item))); }
                    }
                    let label = if column.is_empty() {l("未唯一匹配镜像列","No unique image column")} else {format!("{} · {}",l("镜像版本","Image version"),esc(column))};
                    select(html,&label,"choose_image",&i.to_string(),current,&options);
                }
            }
        }
    }
    for (id, cn, en) in [
        (
            "image_overrides_text",
            "镜像覆盖（JSON 数组）",
            "Image overrides (JSON array)",
        ),
        (
            "extra_environment_text",
            "额外环境变量（JSON 对象）",
            "Extra environment variables (JSON object)",
        ),
    ] {
        write!(html,r#"<label>{}<textarea rows="4" data-action="form" data-operation="{id}" data-event="input" data-focus="{id}">{}</textarea></label>"#,l(cn,en),esc(field(&f[id]))).unwrap();
    }
    html.push_str("</details>");
    let saving = if state.references || !state.pending.is_empty() {
        " disabled"
    } else {
        ""
    };
    write!(
        html,
        r#"<button type="submit"{saving}>{}</button></fieldset></form></dialog>"#,
        l("保存部署", "Save deployment")
    )
    .unwrap();
}

fn resources(html: &mut String, state: &State, l: Labels) {
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-labelledby="missing-resources-title"><header><h3 id="missing-resources-title">{}</h3>"#,l("启动所需资源","Required startup resources")).unwrap();
    button(
        html,
        &l("关闭", "Close"),
        "close",
        "",
        !state.pending.is_empty(),
    );
    html.push_str("</header>");
    let weights = values(&state.resource_error["weights"]);
    let images = values(&state.resource_error["images"]);
    if !weights.is_empty() {
        write!(html, "<h4>{}</h4><ul>", l("缺少模型权重", "Missing model weights")).unwrap();
        for weight in weights {
            write!(
                html,
                "<li><code>{}:{}</code></li>",
                esc(field(&weight["source"])),
                esc(field(&weight["model_id"]))
            )
            .unwrap();
        }
        html.push_str("</ul>");
        button(html, &l("打开权重管理", "Open Model Weights"), "weights", "", false);
    }
    if !images.is_empty() {
        write!(html, "<h4>{}</h4><ul>", l("缺少推理镜像", "Missing inference images")).unwrap();
        for image in images {
            write!(html, "<li><code>{}</code></li>", esc(field(image))).unwrap();
        }
        html.push_str("</ul>");
        button(html, &l("打开镜像仓库", "Open Image Registry"), "images", "", false);
    }
    button(
        html,
        &l("重试启动", "Retry start"),
        "start",
        &state.selected,
        !state.pending.is_empty(),
    );
    html.push_str("</dialog>");
}

#[cfg(test)]
mod badge_tests {
    use super::*;
    #[test]
    fn resource_links_follow_the_missing_inventory() {
        for (weights, images) in [(false, true), (true, false), (true, true), (false, false)] {
            let mut state = State::default();
            state.resource_error = serde_json::json!({
                "weights": if weights { vec![serde_json::json!({"source":"hf","model_id":"a/b"})] } else { vec![] },
                "images": if images { vec!["example.org/server:v1"] } else { vec![] }
            });
            for (labels, weight, image) in [
                (zh as Labels, "打开权重管理", "打开镜像仓库"),
                (en as Labels, "Open Model Weights", "Open Image Registry"),
            ] {
                let mut html = String::new();
                resources(&mut html, &state, labels);
                assert_eq!(html.contains(weight), weights);
                assert_eq!(html.contains(image), images);
                assert_eq!(html.contains("hf:a/b"), weights);
                assert_eq!(html.contains("example.org/server:v1"), images);
                assert!(!html.contains("Model Hub"));
            }
        }
    }
    #[test]
    fn failed_probe_does_not_advertise_a_running_service() {
        let mut row = serde_json::json!({"state":"running","health_status":"unhealthy","last_error":"[error] 容器 abc 未运行","auto_restart_policy":"never"});
        let html = status_badges(&row, zh);
        assert!(html.contains("推理容器未运行") && html.contains("自动重启已关闭"));
        assert!(!html.contains("运行中"));
        row["last_error"] = serde_json::json!("timeout");
        assert!(status_badges(&row, en).contains("Health check failed"));
        row["health_status"] = serde_json::json!("healthy");
        assert!(status_badges(&row, en).contains("Running"));
    }
}
