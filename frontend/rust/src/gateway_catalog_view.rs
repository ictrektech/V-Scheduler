use crate::{escape_markup as esc, field, gateway_overview::table};
use serde_json::{Value, json};
use std::fmt::Write;

const LABELS: &[&str] = &[
    "分享到 VOS", "如何调用", "服务接口不单独分享，仅模型可开启 VOS 分享", "自定义协议",
    "配置候选与策略",
    "由所属应用管理",
    "只读",
    "放行与路由",
    "编辑上游",
    "刷新模型",
    "更多操作",
    "删除上游",
    "注销",
    "管理推理服务",
    "个来源",
    "个模型",
    "个上游",
    "来源未提供地址",
    "直接放行",
    "路由权重",
    "并发上限",
    "不限",
    "Auto 根据候选模型与策略选型，无需独立服务地址。候选留空时自动选择；指定后仅使用已选模型。",
    "尚未发现模型，可编辑上游或刷新模型列表。",
    "没有匹配的来源或模型",
    "先连接一个模型来源",
    "一处配置，VOS 内应用按权限共享使用。",
    "添加上游",
    "模型与能力",
    "类型",
    "位置",
    "执行节点",
    "上游",
    "资源预算",
    "操作",
    "编辑元数据",
    "适用领域",
    "模型访问 Key",
    "取消放行",
    "恢复默认",
    "校准预算",
    "短名",
    "对话",
    "由上游决定",
    "服务接口",
    "未确认",
    "可调用",
    "最近一次测试",
    "直接放行（部署）",
    "由部署决定",
    "模型级设置，所有部署共享",
    "未绑定调度执行器",
    "部署设置",
    "执行耗时",
    "暂无成功执行记录",
    "测试",
    "调用方式",
    "速度趋势",
    "模型设置",
    "直接放行（上游）",
    "直接放行（模型）",
    "服务直通",
    "自动（默认）",
    "显存",
    "手动",
    "本地",
    "云端",
    "注册后端",
    "虚拟模型",
    "名称",
    "来源",
    "模型",
    "状态",
    "进行中",
    "权重",
    " · 已暂停",
    "云端 API",
    "手动添加",
    "后端注册",
    "视频结构化",
    "调度",
    "仅",
    "管理员可操作",
    "编辑",
    "刷新",
    "删除",
    "服务心跳注册",
    "自动发现",
    "内置后端",
    "由",
    "自动管理",
    "暂无上游",
    "内置路由",
    "目录就绪",
    "健康",
    "已暂停",
    "心跳中断",
    "熔断中",
    "发现失败",
    "鉴权失败",
    "无模型",
    "满载",
    "异常",
    "恢复",
    "尚未测试",
    "其他来源",
];
type Localizer<'a> = &'a dyn Fn(&str) -> String;

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn lit(value: &Value, default: &str) -> String {
    if value.is_number() {
        value.to_string()
    } else {
        value
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap_or(default)
            .to_owned()
    }
}
fn default<'a>(value: &'a str, default: &'a str) -> &'a str {
    if value.is_empty() { default } else { value }
}
fn action(name: &str, label: &str, args: Value, class: &str) -> String {
    format!(
        r#"<button type="button" class="btn {class}" data-gateway-action="{name}" data-gateway-args="{}">{label}</button>"#,
        esc(&args.to_string())
    )
}
fn pill(class: &str, content: &str) -> String {
    format!(r#"<span class="pill {class}">{content}</span>"#)
}
fn kind_label(kind: &str, l: Localizer<'_>) -> String {
    l(match kind {
        "virtual" => "虚拟模型",
        "registered" => "注册后端",
        "local" => "本地",
        "manual" => "手动",
        "cloud" => "云端",
        other => other,
    })
}
fn status_pill(value: &Value, l: Localizer<'_>) -> String {
    if value["virtual"] == true {
        return pill("kind", &l("内置路由"));
    }
    let status = &value["status"];
    let state = default(
        field(&status["state"]),
        if value["healthy"] == true {
            "healthy"
        } else {
            "discovery_failed"
        },
    );
    let (label, class) = match state {
        "healthy" if value["protocol"] == "pi" || !field(&value["provider"]).is_empty() => {
            ("目录就绪", "ok")
        }
        "healthy" => ("健康", "ok"),
        "paused" => ("已暂停", "warn"),
        "lease_expired" => ("心跳中断", "bad"),
        "circuit_open" => ("熔断中", "bad"),
        "discovery_failed" => ("发现失败", "bad"),
        "auth_failed" => ("鉴权失败", "bad"),
        "no_models" => ("无模型", "warn"),
        "full" => ("满载", "warn"),
        _ => ("异常", "bad"),
    };
    let label = l(label);
    let hint = default(field(&status["detail"]), field(&value["last_error"]));
    let title = if hint.is_empty() {
        label.clone()
    } else {
        esc(hint)
    };
    let until = field(&value["circuit_display"]);
    let recovery = if state == "circuit_open" && !until.is_empty() {
        format!(" · {} {}", esc(until), l("恢复"))
    } else {
        String::new()
    };
    format!(r#"<span class="pill {class}" title="{title}">{label}{recovery}</span>"#)
}

fn resource_summary(resources: &Value, l: Localizer<'_>) -> String {
    let mut result = format!(
        "{} mCPU · {} MiB",
        lit(&resources["cpu_millicores"], "0"),
        lit(&resources["memory_mib"], "0")
    );
    if resources["gpu_slots"]
        .as_f64()
        .is_some_and(|value| value != 0.0)
    {
        write!(result, " · {} GPU", resources["gpu_slots"]).unwrap();
    }
    if resources["gpu_memory_mib"]
        .as_f64()
        .is_some_and(|value| value != 0.0)
    {
        write!(
            result,
            " · {} MiB {}",
            resources["gpu_memory_mib"],
            l("显存")
        )
        .unwrap();
    }
    result
}
fn budget_cell(model: &Value, budget: &Value, l: Localizer<'_>) -> String {
    if model["virtual"] == true {
        return r#"<span class="muted">Auto</span>"#.into();
    }
    if model["upstream_direct"] == true {
        return pill("warn", &l("直接放行（上游）"));
    }
    if model["direct"] == true {
        return pill("warn", &l("直接放行（模型）"));
    }
    if budget["mode"] == "direct" {
        return pill("warn", &l("直接放行"));
    }
    if model["kind"] == "service" || budget.is_null() || budget["mode"] == "automatic" {
        let label = l(if model["kind"] == "service" {
            "服务直通"
        } else {
            "自动（默认）"
        });
        return format!(r#"<span class="muted">{label}</span>"#);
    }
    format!(
        r#"{}<div class="hint mono">{}</div>"#,
        pill("kind", &l("手动")),
        resource_summary(&budget["resources"], l)
    )
}

fn model_actions(
    model: &Value,
    budget: &Value,
    admin: bool,
    deployed: bool,
    l: Localizer<'_>,
) -> String {
    let qualified = &model["qualified"];
    let id = &model["id"];
    let upstream = &model["upstream_id"];
    let source = field(&model["upstream_source"]);
    let mut html = String::new();
    if model["kind"] == "service" && source != "registered" {
        return html;
    }
    if model["short"] != true
        && (matches!(source, "api" | "registered") && model["upstream_manageable"] != false
            || model["metadata_manageable"] == true)
    {
        html.push_str(&action(
            "openModelDialog",
            &l("编辑元数据"),
            json!([qualified, upstream]),
            "",
        ));
    }
    if model["virtual"] != true && source != "api" && model["upstream_manageable"] == true {
        html.push_str(&action(
            "openModelDomains",
            &l("适用领域"),
            json!([qualified, upstream]),
            "",
        ));
    }
    if model["visibility_manageable"] == true {
        let key = default(field(&model["key_model_id"]), field(id));
        html.push_str(&action(
            "openModelKey",
            &l("模型访问 Key"),
            json!([upstream, key]),
            "",
        ));
    }
    if model["upstream_direct"] == true
        && model["short"] != true
        && model["upstream_manageable"] == true
        && (admin || source == "api")
    {
        html.push_str(&action(
            "openRouting",
            &l("放行与路由"),
            json!([upstream]),
            "",
        ));
    }
    let direct = model["direct"] == true;
    let label = l(if direct {
        "取消放行"
    } else {
        "直接放行"
    });
    if deployed && model["deployment_direct_manageable"] == true && budget.is_null() {
        html.push_str(&action(
            "setDeploymentDirect",
            &label,
            json!([qualified, !direct]),
            "",
        ));
    }
    if admin && !deployed && model["virtual"] != true && model["upstream_direct"] != true {
        if direct {
            html.push_str(&action(
                "setModelDirect",
                &label,
                json!([upstream, id, false]),
                "",
            ));
        } else if budget["mode"] != "direct" {
            html.push_str(&action(
                "setModelDirect",
                &label,
                json!([upstream, id, true]),
                "",
            ));
            html.push_str(&action(
                "openBudgetDialog",
                &l("校准预算"),
                json!([qualified, upstream]),
                "",
            ));
        }
        if !direct && !budget.is_null() && budget["mode"] != "automatic" {
            html.push_str(&action(
                "restoreBudget",
                &l("恢复默认"),
                json!([qualified, upstream]),
                "",
            ));
        }
    }
    html
}
fn row(
    model: &Value,
    entry: &Value,
    placement: &Value,
    node: &str,
    context: &Value,
    l: Localizer<'_>,
) -> Vec<String> {
    let id = &model["id"];
    let qualified = &model["qualified"];
    let upstream = &model["upstream_id"];
    let budget = &entry["budget"];
    let short = model["short"] == true;
    let service = model["kind"] == "service";
    let deployed = !field(&model["execution_placement"]["deployment_id"]).is_empty()
        && model["virtual"] != true;
    let placed = !placement.is_null();
    let mut name = format!(
        r#"<span class="mono model-identifier">{}</span><div class="model-capability-tags">"#,
        esc(if short {
            field(id)
        } else {
            default(field(&model["name"]), field(qualified))
        })
    );
    for capability in items(&model["capabilities"]).iter().take(4).map(field) {
        write!(
            name,
            r#"<span class="capability-tag">{}</span>"#,
            l(default(
                field(&context["capabilities"][capability]),
                capability
            ))
        )
        .unwrap();
    }
    let domains = if model["domains"].is_null() {
        vec!["general"]
    } else {
        items(&model["domains"]).iter().map(field).collect()
    };
    let domain_names = domains
        .into_iter()
        .map(|domain| {
            let display = items(&context["domains"])
                .iter()
                .find(|row| row["id"] == domain)
                .map_or(domain, |row| default(field(&row["name"]), domain));
            l(display)
        })
        .collect::<Vec<_>>()
        .join(" · ");
    write!(name, r#"</div><div class="hint">{domain_names}</div>"#).unwrap();
    if let Some(target) = model["vos_target"].as_str() {
        let shared = model["vos_shared"] == true;
        let disabled = if !shared && model["vos_can_enable"] != true {
            r#" disabled aria-describedby="vosBindingInfo""#
        } else { "" };
        write!(name, r#"<div class="vos-share-actions"><button type="button" role="switch" aria-checked="{shared}" class="vos-switch"{disabled} data-gateway-action="setVosShare" data-gateway-args="{}"><span></span>{}</button>"#,
            esc(&json!([target,!shared]).to_string()),l("分享到 VOS")).unwrap();
        if shared { name.push_str(&action("openVosShare",&l("如何调用"),json!([target]),"")); }
        if model["vos_standard"] == false {name.push_str(&pill("warn",&l("自定义协议")));}
        name.push_str("</div>");
    } else if service {
        write!(name, r#"<div class="hint">{}</div>"#, l("服务接口不单独分享，仅模型可开启 VOS 分享")).unwrap();
    }
    if short {
        write!(name, " {}", pill("kind", &l("短名"))).unwrap();
    }
    let kind = match field(&model["kind"]) {
        "embedding" => "Embedding",
        "chat" => "对话",
        "unknown" => "由上游决定",
        "service" => "服务接口",
        kind => kind,
    };
    let upstream_kind = field(&model["upstream_kind"]);
    let node = l(default(
        node,
        if upstream_kind == "local" {
            "未确认"
        } else {
            "—"
        },
    ));
    let callable = if placed || deployed {
        format!(r#" <small class="pill local">{}</small>"#, l("可调用"))
    } else {
        String::new()
    };
    let mut source = l(field(&model["upstream_name"]));
    if !placed && !short && model["virtual"] != true && !service {
        let evidence = field(&entry["test"]);
        let evidence = if evidence.is_empty() {
            l("尚未测试")
        } else {
            esc(evidence)
        };
        write!(
            source,
            r#"<div class="hint">{} · {evidence}</div>"#,
            l("最近一次测试")
        )
        .unwrap();
    }
    let target = if placed {
        placement
    } else {
        &model["execution_placement"]
    };
    // Delegated registrations are approved by an administrator. Never infer a
    // binding from a display name, owner, or matching model on another node.
    let delegated = &entry["delegated_executor"];
    let remote = placed || deployed || !field(delegated).is_empty();
    let policy = items(&context["deployment_policies"]).iter().find(|p| {
        !placed
            && !deployed
            && !field(delegated).is_empty()
            && p["executor_id"] == *delegated
            && p["model_id"] == *id
            || remote
                && p["deployment_id"] == target["deployment_id"]
                && p["executor_id"] == target["executor_id"]
                && p["model_id"] == *id
                && p["node_id"] == target["node_id"]
    });
    let direct = policy
        .and_then(|p| p["direct"].as_bool())
        .unwrap_or(deployed && model["direct"] == true);
    let budget_html = if remote && direct {
        pill("warn", &l("直接放行（部署）"))
    } else if let Some(p) = policy {
        resource_summary(&p["resources"], l)
    } else if remote {
        l("由部署决定")
    } else {
        budget_cell(model, budget, l)
    };
    let deployment_id = field(&placement["deployment_id"]);
    let args = json!([qualified, upstream, deployment_id]);
    let mut actions = String::from(r#"<div class="model-row-actions">"#);
    if !short && !service && !(placed && *upstream == "app-v-voice") {
        actions.push_str(&action("tryModel", &l("测试"), args.clone(), ""));
    }
    actions.push_str(&action("openModelCall", &l("调用方式"), args, ""));
    if let Some(p) = policy {
        actions.push_str(&action(
            "deploymentSpeed",
            &l("速度趋势"),
            json!([p["executor_id"]]),
            "",
        ));
    } else if !remote && !short && (!service || upstream_kind == "registered") {
        actions.push_str(&action(
            "openModelSpeed",
            &l("速度趋势"),
            json!([
                id,
                default(field(upstream), "auto"),
                default(field(&model["name"]), field(qualified))
            ]),
            "",
        ));
    }
    let admin = context["admin"] == true;
    let mut settings = model_actions(
        model,
        if remote {
            policy.unwrap_or(&Value::Null)
        } else {
            budget
        },
        admin,
        remote,
        l,
    );
    if placed && !settings.is_empty() {
        settings = format!(
            r#"<small class="hint">{}</small>{settings}<small class="hint">{}</small>"#,
            l("模型级设置，所有部署共享"),
            l("部署设置")
        );
    }
    if let Some(p) = policy.filter(|_| admin) {
        let key = &p["executor_id"];
        settings.push_str(&action(
            "deploymentDirect",
            &l(if direct {
                "取消放行"
            } else {
                "直接放行"
            }),
            json!([key, !direct]),
            "",
        ));
        settings.push_str(&action(
            "deploymentBudget",
            &l("校准预算"),
            json!([key]),
            "",
        ));
        if p["mode"] == "calibrated" {
            settings.push_str(&action(
                "deploymentRestore",
                &l("恢复默认"),
                json!([key]),
                "",
            ));
        }
    } else if remote && admin {
        write!(
            settings,
            r#"<small class="hint">{}</small>"#,
            l("未绑定调度执行器")
        )
        .unwrap();
    }
    if !settings.is_empty() {
        let key = if placed {
            format!("{}@deployment-{deployment_id}", field(qualified))
        } else {
            field(qualified).to_owned()
        };
        let open = if items(&context["open_actions"]).iter().any(|v| v == &key) {
            " open"
        } else {
            ""
        };
        write!(actions,r#"<details class="catalog-actions" data-toggle="action" data-key="{}"{open}><summary>{}</summary><div>{settings}</div></details>"#,esc(&key),l("模型设置")).unwrap();
    }
    actions.push_str("</div>");
    vec![
        name,
        l(kind),
        pill(&esc(upstream_kind), &kind_label(upstream_kind, l)),
        format!(r#"<div class="model-execution-node">{node}{callable}</div>"#),
        source,
        budget_html,
        actions,
    ]
}
fn upstream_actions(upstream: &Value, l: Localizer<'_>) -> String {
    if upstream["virtual"] == true {
        return action(
            "openAutoRouting",
            &l("配置候选与策略"),
            json!([]),
            "primary",
        );
    }
    if upstream["manageable"] == false {
        return format!(
            r#"<span class="hint">{} · {}</span>"#,
            l("由所属应用管理"),
            l("只读")
        );
    }
    let id = &upstream["id"];
    let name = &upstream["name"];
    let mut html = String::new();
    if upstream["known"] == true {
        html.push_str(&action("openRouting", &l("放行与路由"), json!([id]), ""));
    }
    match field(&upstream["source"]) {
        "api" => {
            html.push_str(&action(
                "openUpstreamDialog",
                &l("编辑上游"),
                json!([id]),
                "",
            ));
            html.push_str(&action("refreshUpstream", &l("刷新模型"), json!([id]), ""));
            write!(
                html,
                r#"<details class="catalog-actions"><summary>{}</summary><div>{}</div></details>"#,
                l("更多操作"),
                action(
                    "deleteUpstream",
                    &l("删除上游"),
                    json!([id, name]),
                    "danger"
                )
            )
            .unwrap();
        }
        "registered" => write!(
            html,
            r#"<details class="catalog-actions"><summary>{}</summary><div>{}</div></details>"#,
            l("更多操作"),
            action("unregisterService", &l("注销"), json!([id, name]), "danger")
        )
        .unwrap(),
        "v-scheduler" | "model-hub" => html.push_str(&action(
            "openWeightManagement",
            &l("管理推理服务"),
            json!([]),
            "",
        )),
        _ => write!(html, r#"<span class="hint">{}</span>"#, l("由所属应用管理")).unwrap(),
    }
    html
}
fn group_detail(html: &mut String, group: &Value, context: &Value, l: Localizer<'_>) {
    let upstreams = items(&group["upstreams"]);
    let group_key = &group["key"];
    let open = if items(&context["open_groups"]).contains(group_key)
        || !field(&context["query"]).trim().is_empty()
    {
        " open"
    } else {
        ""
    };
    let label = l(field(&group["name"]));
    let mark = esc(label
        .chars()
        .next()
        .unwrap_or(' ')
        .to_uppercase()
        .collect::<String>()
        .as_str());
    let source = if upstreams.len() == 1 {
        let upstream = &upstreams[0];
        if field(&upstream["base_url"]).is_empty() {
            l(field(&upstream["source_label"]))
        } else {
            esc(field(&upstream["base_url"]))
        }
    } else {
        format!("{} {}", upstreams.len(), l("个上游"))
    };
    let health = if upstreams.len() == 1 {
        status_pill(&upstreams[0], l)
    } else {
        String::new()
    };
    write!(html,r#"<details class="catalog-group" data-group="{}" data-toggle="group" data-key="{}"{open}><summary><span class="source-mark">{mark}</span><span class="source-heading"><strong>{label}</strong><small>{source}</small></span><span class="source-count">{} {}</span>{health}</summary><div class="catalog-group-body">"#,
        esc(field(group_key)),esc(field(group_key)),group["count"],l("个模型")).unwrap();
    for upstream in upstreams {
        html.push_str(r#"<section class="catalog-upstream"><div class="source-toolbar"><div>"#);
        let name = l(default(field(&upstream["name"]), field(&upstream["id"])));
        let kind = l(field(&upstream["source_label"]));
        let single = upstreams.len() == 1;
        if !single || name != label {
            write!(html, "<strong>{name}</strong>").unwrap();
        }
        if !kind.is_empty() && kind != name && (!single || (kind != label && kind != source)) {
            html.push_str(&pill("", &kind));
        }
        if upstream["virtual"] == true {
            write!(html,r#"<p class="hint">{}</p>"#,l("Auto 根据候选模型与策略选型，无需独立服务地址。候选留空时自动选择；指定后仅使用已选模型。")).unwrap();
        } else {
            let routing = &upstream["routing"];
            let address = field(&upstream["base_url"]);
            let address = if address.is_empty() {
                l("来源未提供地址")
            } else {
                esc(address)
            };
            let status = if routing["direct"] == true {
                l("直接放行")
            } else {
                format!(
                    "{} {} · {} {}",
                    l("路由权重"),
                    lit(&routing["weight"], "1"),
                    l("并发上限"),
                    if routing["max_inflight"].as_u64().unwrap_or_default() == 0 {
                        l("不限")
                    } else {
                        routing["max_inflight"].to_string()
                    }
                )
            };
            if !single || address != source {
                write!(html, "<code>{address}</code>").unwrap();
            }
            write!(
                html,
                "<small>{} · {status}</small>",
                esc(field(&upstream["protocol"]))
            )
            .unwrap();
        }
        write!(
            html,
            r#"</div><div class="source-actions">{}</div></div>"#,
            upstream_actions(upstream, l)
        )
        .unwrap();
        let mut rows = Vec::new();
        for entry in items(&upstream["catalogModels"]) {
            let model = &entry["model"];
            let nodes = &entry["nodes"];
            rows.push(row(
                model,
                entry,
                &Value::Null,
                field(&nodes[0]),
                context,
                l,
            ));
            for (index, placement) in items(&entry["placements"]).iter().enumerate() {
                rows.push(row(
                    model,
                    entry,
                    placement,
                    field(&nodes[index + 1]),
                    context,
                    l,
                ));
            }
        }
        let headings = [
            "模型与能力",
            "类型",
            "位置",
            "执行节点",
            "上游",
            "资源预算",
            "操作",
        ]
        .map(l);
        for cells in &mut rows {
            for (heading, cell) in headings.iter().zip(cells).skip(1) {
                *cell = format!(
                    r#"<span class="compact-heading" aria-hidden="true">{heading}</span>{cell}"#
                );
            }
        }
        html.push_str(&table(
            headings.to_vec(),
            rows,
            &[],
            &l("尚未发现模型，可编辑上游或刷新模型列表。"),
        ));
        html.push_str("</section>");
    }
    html.push_str("</div></details>");
}

fn upstream_table(values: &Value, l: Localizer<'_>) -> String {
    let rows=items(values).iter().map(|upstream|{
        let id=&upstream["id"];
        let name=&upstream["name"];
        let source=field(&upstream["source"]);
        let kind=field(&upstream["kind"]);
        let routing=&upstream["routing"];
        let manual=source=="api";
        let registered=source=="registered";
        let editable=upstream["manageable"]!=false;
        let address=esc(field(&upstream["base_url"]));
        let protocol=esc(default(field(&upstream["protocol"]),if source=="model-hub"{"chat_completions"}else{"openai"}));
        let mut headline=format!(r#"<span class="mono" title="{address}">{}</span><div class="hint mono">ID: {} · {protocol}"#,esc(field(name)),esc(field(id)));
        if !address.is_empty(){write!(headline," · {address}").unwrap();}
        let owner=field(&upstream["owner"]);
        if !owner.is_empty()||upstream["visibility"]=="private"{
            let visibility=if upstream["visibility"]=="private"{"Private"}else{"Shared"};
            write!(headline," · {visibility}").unwrap();
            if !owner.is_empty(){write!(headline," · owner {}",esc(owner)).unwrap();}
        }else if registered{headline.push_str(" · Public");}
        write!(headline,r#"</div><div class="hint">{} {}"#,l("进行中"),lit(&upstream["inflight"],"0")).unwrap();
        let direct=routing["direct"]==true;
        if direct{write!(headline," · {}",l("直接放行")).unwrap();}
        else{
            let maximum=routing["max_inflight"].as_u64().unwrap_or_default();
            let maximum=if maximum==0{l("不限")}else{maximum.to_string()};
            write!(headline," / {maximum} · {} {}",l("权重"),lit(&routing["weight"],"1")).unwrap();
        }
        if routing["disabled"]==true{headline.push_str(&l(" · 已暂停"));}
        headline.push_str("</div>");
        let mut actions=if editable{action("openRouting",&l("调度"),json!([id]),"")}else{
            format!(r#"<span class="muted">{} owner/{}</span>"#,l("仅"),l("管理员可操作"))
        };
        if manual&&editable{
            write!(actions,r#"<div class="actions">{}{}{}</div>"#,
                action("openUpstreamDialog",&l("编辑"),json!([id]),""),
                action("refreshUpstream",&l("刷新"),json!([id]),""),
                action("deleteUpstream",&l("删除"),json!([id,name]),"danger")).unwrap();
        }else if registered{
            if editable{write!(actions,r#"<div class="actions">{}</div>"#,action("unregisterService",&l("注销"),json!([id,name]),"danger")).unwrap();}
            let extra=if direct{format!(" · {}",l("直接放行"))}else{String::new()};
            write!(actions,r#"<span class="muted">{}{extra}</span>"#,l("服务心跳注册")).unwrap();
        }else{
            let note=match source{
                "video-structure"=>format!("{} · {}",l("自动发现"),l("只读")),
                "v-scheduler"=>format!("V-Scheduler · {}",l("内置后端")),
                _=>format!("{} Model Hub {}",l("由"),l("自动管理")),
            };
            write!(actions,r#"<span class="muted">{note}</span>"#).unwrap();
        }
        let label=match source{
            "api" if kind=="cloud"=>"云端 API","api"=>"手动添加","registered"=>"后端注册",
            "video-structure"=>"视频结构化","v-scheduler"=>"V-Scheduler",_=>"Model Hub",
        };
        vec![headline,pill(&esc(kind),&kind_label(kind,l)),l(label),lit(&upstream["models"],"0"),status_pill(upstream,l),actions]
    }).collect();
    table(
        ["名称", "类型", "来源", "模型", "状态", "操作"]
            .map(l)
            .to_vec(),
        rows,
        &[3],
        &l("暂无上游"),
    )
}

pub(crate) fn render(input: &[u8]) -> Value {
    let input: Value = serde_json::from_slice(input).unwrap_or_default();
    if input["operation"] == "labels" {
        return json!(LABELS);
    }
    let labels = &input["labels"];
    let l = |key: &str| esc(labels[key].as_str().unwrap_or(key));
    if input["operation"] == "upstreams" {
        return json!({"html":upstream_table(&input["upstreams"],&l)});
    }
    if input["operation"] == "deployment_history" {
        let points = items(&input["points"]);
        let mut html = format!("<h3>{}</h3>", l("执行耗时"));
        if points.is_empty() {
            html.push_str(&l("暂无成功执行记录"));
        }
        let max = points
            .iter()
            .filter_map(|p| p["duration_ms"].as_u64())
            .max()
            .unwrap_or(1)
            .max(1);
        for point in points {
            let ms = point["duration_ms"].as_u64().unwrap_or_default();
            write!(
                html,
                r#"<p>{} · <progress max="{max}" value="{ms}"></progress> {ms} ms</p>"#,
                esc(field(&point["display_time"]))
            )
            .unwrap();
        }
        return json!({"html":html});
    }
    let groups = items(&input["groups"]);
    let count = groups
        .iter()
        .filter_map(|group| group["count"].as_u64())
        .sum::<u64>();
    let mut html = String::new();
    if groups.is_empty() {
        let message = if field(&input["query"]).is_empty() {
            "先连接一个模型来源"
        } else {
            "没有匹配的来源或模型"
        };
        write!(
            html,
            r#"<div class="catalog-empty"><h3>{}</h3><p>{}</p>{}</div>"#,
            l(message),
            l("一处配置，VOS 内应用按权限共享使用。"),
            action("openUpstreamDialog", &l("添加上游"), json!([]), "primary")
        )
        .unwrap();
    } else {
        for group in groups {
            group_detail(&mut html, group, &input, &l);
        }
    }
    let count = format!(
        "{} {} · {count} {}",
        groups.len(),
        labels["个来源"].as_str().unwrap_or("个来源"),
        labels["个模型"].as_str().unwrap_or("个模型")
    );
    json!({"html":html,"count":count})
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    #[test]
    fn sharing_requires_permission_only_when_enabling() {
        for (shared, allowed, disabled) in [(false,false,true),(false,true,false),(true,false,false)] {
            let model = json!({"id":"demo","qualified":"group/demo","vos_target":"demo","vos_shared":shared,"vos_can_enable":allowed});
            let html = row(&model,&Value::Null,&Value::Null,"worker",&json!({"admin":true}),&|s| s.to_owned()).join("");
            assert!(html.contains("vos-switch"));
            assert_eq!(html.contains(r#"class="vos-switch" disabled"#), disabled);
        }
    }
    #[test]
    fn placement_actions_are_scoped_even_for_new_backends() {
        let model = json!({"upstream_id":"registered-new","upstream_source":"registered","upstream_manageable":true,"visibility_manageable":true,"qualified":"new/demo","id":"demo"});
        let binding = json!({"deployment_id":"dep","executor_id":"app-remote-x","model_id":"demo","node_id":"worker","resources":{"memory_mib":1024},"mode":"calibrated"});
        let ctx = json!({"admin":true,"deployment_policies":[binding]});
        let render = |m: &Value, e: &Value, p: &Value| {
            row(m, e, p, "worker", &ctx, &|s| s.to_owned())
                .pop()
                .unwrap()
        };
        for html in [
            render(&model, &Value::Null, &binding),
            render(
                &model,
                &json!({"delegated_executor":"app-remote-x"}),
                &Value::Null,
            ),
        ] {
            for name in [
                "openModelDialog",
                "openModelDomains",
                "openModelKey",
                "deploymentDirect",
                "deploymentSpeed",
                "deploymentBudget",
                "deploymentRestore",
            ] {
                assert!(html.contains(name), "{name}: {html}");
            }
            assert!(!html.contains("setModelDirect"));
        }
        let mut other = binding.clone();
        other["node_id"] = json!("different");
        assert!(!render(&model, &Value::Null, &other).contains("deploymentBudget"));
        assert!(render(&model, &Value::Null, &Value::Null).contains("setModelDirect"));
    }
}
