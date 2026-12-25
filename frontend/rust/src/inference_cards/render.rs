use super::{State, list};
use crate::{escape_markup as esc, field, icons::icon};
use serde_json::Value;
use std::fmt::Write;

type Labels = fn(&str, &str) -> String;
fn cn(cn: &str, _: &str) -> String {
    esc(cn)
}
fn en(_: &str, en: &str) -> String {
    esc(en)
}

fn display<'a>(value: &'a Value, locale: &str) -> &'a str {
    value
        .as_str()
        .or_else(|| value.get(locale).and_then(Value::as_str))
        .or_else(|| value["zh-CN"].as_str())
        .or_else(|| {
            value
                .as_object()
                .and_then(|value| value.values().find_map(Value::as_str))
        })
        .unwrap_or_default()
}

fn button(html: &mut String, label: &str, action: &str, value: &str, disabled: bool) {
    let value = esc(value);
    let disabled = if disabled { " disabled" } else { "" };
    write!(html,r#"<button type="button" class="quiet" data-action="{action}" data-value="{value}" data-focus="{action}:{value}"{disabled}>{label}</button>"#).unwrap();
}
fn select(
    html: &mut String,
    label: &str,
    action: &str,
    name: &str,
    current: &str,
    choices: &[(&str, String)],
) {
    write!(html,r#"<label>{label}<select aria-label="{label}" data-action="{action}" data-operation="{name}" data-focus="{name}">"#).unwrap();
    for (value, name) in choices {
        let selected = if *value == current { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{}"{selected}>{name}</option>"#,
            esc(value)
        )
        .unwrap();
    }
    html.push_str("</select></label>");
}
fn error(html: &mut String, state: &State, l: Labels) {
    let message = match state.error.as_str() {
        "" => return,
        "request_failed" => l("操作失败，请重试", "Operation failed. Please retry."),
        "catalog_unavailable" => l(
            "无法连接在线仓库或读取目录。请检查网络和来源地址后刷新，仍可使用本地卡片。",
            "Cannot load the online catalog. Check the network and source URL, then refresh. Local cards are still available.",
        ),
        "source_invalid" => l(
            "请输入来源名称和 HTTP 或 HTTPS 地址",
            "Enter a source name and an HTTP or HTTPS address",
        ),
        error => esc(error),
    };
    write!(html, r#"<p role="alert" class="error">{message}</p>"#).unwrap();
}
pub(super) fn page(state: &State, context: &Value) -> String {
    let locale = field(&context["locale"]);
    let l: Labels = if locale.starts_with("zh") { cn } else { en };
    let remote = context["operation"] == "inference_plaza";
    let mut html = String::from(r#"<section class="section panel card-library"><div class="library-switch">"#);
    for (path, title, selected) in [
        ("/cards", l("本地卡片", "Local cards"), !remote),
        ("/plaza", l("在线卡片", "Online cards"), remote),
    ] {
        let disabled = if state.busy { " disabled" } else { "" };
        write!(html, r#"<button type="button" aria-pressed="{selected}" data-action="library" data-value="{path}"{disabled}>{title}</button>"#).unwrap();
    }
    write!(html, r#"</div><div class="library-heading"><div><h2>{}</h2>"#,
        if remote {
            l("在线模型卡片", "Online model cards")
        } else {
            l("本地模型卡片", "Local model cards")
        }
    ).unwrap();
    if state.statistics.is_object() {
        write!(
            html,
            "<p>{} {} · {} {}</p>",
            l("卡片", "Cards"),
            state.statistics["cards"].as_u64().unwrap_or_default(),
            if remote {
                l("已下载", "Downloaded")
            } else {
                l("版本", "Versions")
            },
            state.statistics[if remote { "downloaded" } else { "versions" }].as_u64().unwrap_or_default()
        )
        .unwrap();
    }
    html.push_str(r#"</div><div class="deployment-actions">"#);
    if remote {
        button(
            &mut html,
            &l("管理来源", "Manage sources"),
            "manage",
            "",
            false,
        );
    } else {
        button(
            &mut html,
            &format!("{}{}", icon("upload"), l("上传卡片", "Upload card")),
            "upload",
            "",
            state.busy,
        );
    }
    button(
        &mut html,
        &format!("{}{}", icon("refresh"), l("刷新", "Refresh")),
        "refresh",
        "",
        state.loading,
    );
    html.push_str("</div></div>");
    if state.modal.is_empty() {
        error(&mut html, state, l);
    }
    if !state.notice.is_empty() {
        write!(
            html,
            r#"<p role="status">{}</p>"#,
            if state.notice == "register" {
                l("已下载到本地卡片。新建部署时可调整节点、兼容镜像和参数，不影响已有部署。", "Saved to Local cards. Choose nodes, a compatible image and parameters when creating a deployment. Existing deployments are unchanged.")
            } else { l("操作已完成", "Change saved") }
        )
        .unwrap();
    }
    let search = l("搜索卡片", "Search cards");
    write!(html,r#"<div class="deployment-filters"><label class="library-search">{search}{}<input type="search" aria-label="{search}" value="{}" data-action="search" data-event="input" data-focus="cards-search"></label>"#,icon("search"),esc(&state.query)).unwrap();
    if remote {
        let entries = state
            .sources
            .iter()
            .filter(|source| source["enabled"] != false)
            .map(|source| (field(&source["id"]), esc(field(&source["name"]))))
            .collect::<Vec<_>>();
        select(
            &mut html,
            &l("卡片仓库", "Card repository"),
            "source_select",
            "plaza-source",
            &state.source,
            &entries,
        );
        let checked = if state.registered { " checked" } else { "" };
        write!(html,r#"<label><input type="checkbox" data-action="filter" data-operation="registered"{checked}>{}</label>"#,l("只看已下载","Downloaded only")).unwrap();
    } else {
        let mut families = vec![("all", l("全部家族", "All families"))];
        families.extend(
            list(&state.statistics["families"])
                .iter()
                .filter_map(Value::as_str)
                .map(|name| (name, esc(name))),
        );
        select(
            &mut html,
            &l("模型家族", "Model family"),
            "filter",
            "family",
            &state.family,
            &families,
        );
        let origin = [
            ("all", l("全部来源", "All sources")),
            ("local", l("本地上传", "Local upload")),
            ("plaza", l("在线模型卡片", "Online model cards")),
        ];
        select(
            &mut html,
            &l("来源", "Source"),
            "filter",
            "source",
            &state.origin,
            &origin,
        );
        let sort = [
            ("name", l("名称", "Name")),
            ("recent", l("最近更新", "Recently updated")),
            ("size", l("大小", "Size")),
        ];
        select(
            &mut html,
            &l("排序", "Sort"),
            "filter",
            "sort",
            &state.sort,
            &sort,
        );
    }
    html.push_str("</div>");
    if state.cards.is_empty() && state.error.is_empty() {
        write!(
            html,
            "<p>{}</p>",
            if state.loading {
                l("正在读取卡片…", "Loading cards…")
            } else {
                if remote && state.source.is_empty() {
                    l("暂无已启用的仓库。请在「管理来源」添加或启用可信仓库。", "No active repository. Add or enable a trusted repository in Manage sources.")
                } else if remote && state.query.is_empty() && !state.registered {
                    l("此仓库尚未发布卡片。", "This repository has no published cards yet.")
                } else { l("暂无符合条件的卡片", "No matching model cards") }
            }
        )
        .unwrap();
    }
    html.push_str(if remote {
        r#"<div class="model-card-list online-library">"#
    } else {
        r#"<div class="model-card-list">"#
    });
    for card in &state.cards {
        let id = State::card_id(card, remote);
        let name = display(&card["name"], locale);
        let name = esc(if name.is_empty() { id } else { name });
        let version = esc(field(&card["latest_version"]));
        write!(html, r#"<article><div class="card-identity">{}<div><h3>{name}</h3><code>{}</code></div>"#, crate::icons::model_avatar(field(&card["family"])), esc(id)).unwrap();
        if !version.is_empty() {
            write!(html, r#"<span class="card-version">{version}</span>"#).unwrap();
        }
        if remote {
            let installed = card["registered_count"].as_u64().unwrap_or_default();
            let latest = list(&card["versions"]).iter().any(|v| v["version"] == card["latest_version"] && v["registered"] == true);
            let status = if latest { l("已下载", "Downloaded") } else if installed > 0 { l("有新版本", "Update available") } else { l("可下载", "Available") };
            write!(html, r#"<span class="library-status">{status}</span>"#).unwrap();
        }
        html.push_str("</div>");
        let description = display(&card["description"], locale);
        if !description.is_empty() {
            write!(html, "<p>{}</p>", esc(description)).unwrap();
        }
        if remote {
            html.push_str(r#"<div class="online-actions">"#);
            button(&mut html, &format!("{}{}", l("版本与下载", "Versions & downloads"), icon("arrow")), "versions", id, false);
            write!(html, r#"<details><summary><span>{}</span><span>{}</span></summary>"#,
                l("展开详情", "Show details"), l("收起详情", "Hide details")).unwrap();
            if !description.is_empty() {
                write!(html, r#"<p class="online-full">{}</p>"#, esc(description)).unwrap();
            }
        }
        let model = field(&card["model"]);
        if !model.is_empty() {
            write!(
                html,
                r#"<div class="card-reference"><strong>{}</strong><code>{}</code></div>"#,
                l("模型权重", "Model weights"),
                esc(model)
            )
            .unwrap();
        }
        for image in list(&card["images"]) {
            let entry = image.as_str().unwrap_or_else(|| field(&image["name"]));
            write!(
                html,
                r#"<div class="card-reference"><strong>{}</strong><code>{} {}</code></div>"#,
                l("推理镜像", "Inference image"),
                esc(entry),
                esc(field(&image["arch"]))
            )
            .unwrap();
        }
        html.push_str("<footer>");
        for tag in list(&card["tags"]) {
            write!(html, "<small>{}</small> ", esc(field(tag))).unwrap();
        }
        if remote {
            html.push_str("</footer></details></div></article>");
        } else {
            button(&mut html, &format!("{}{}", l("版本", "Versions"), icon("arrow")), "versions", id, false);
            html.push_str("</footer></article>");
        }
    }
    html.push_str("</div>");
    let sizes = [
        ("10", "10".into()),
        ("20", "20".into()),
        ("50", "50".into()),
        ("100", "100".into()),
    ];
    html.push_str(r#"<div class="deployment-actions">"#);
    button(
        &mut html,
        &l("上一页", "Previous page"),
        "page",
        &state.page().saturating_sub(1).to_string(),
        state.page() <= 1,
    );
    write!(
        html,
        "<span>{} / {} · {}</span>",
        state.page(),
        state.pages.max(1),
        state.total
    )
    .unwrap();
    button(
        &mut html,
        &l("下一页", "Next page"),
        "page",
        &state.page().saturating_add(1).to_string(),
        state.page() >= state.pages,
    );
    select(
        &mut html,
        &l("每页数量", "Page size"),
        "filter",
        "size",
        &state.size().to_string(),
        &sizes,
    );
    html.push_str("</div>");
    if !state.modal.is_empty() {
        dialog(&mut html, state, remote, l);
    }
    html.push_str("</section>");
    html
}
fn dialog(html: &mut String, state: &State, remote: bool, l: Labels) {
    let title = match state.modal.as_str() {
        "manage" => l("广场来源管理", "Manage plaza sources"),
        "source" => l("配置广场来源", "Plaza source settings"),
        "upload" => l("上传模型卡片", "Upload model card"),
        "manifest" => l("卡片清单", "Card manifest"),
        _ => l("卡片版本", "Model card versions"),
    };
    write!(html,r#"<dialog class="inference-dialog" data-modal data-cancel="close" aria-label="{title}"><header><h3>{title}</h3>"#).unwrap();
    button(html, &l("关闭", "Close"), "close", "", state.busy);
    html.push_str("</header>");
    error(html, state, l);
    let disabled = if state.busy { " disabled" } else { "" };
    match state.modal.as_str() {
        "manage" => {
            button(
                html,
                &l("添加来源", "Add source"),
                "source_new",
                "",
                state.busy,
            );
            html.push_str("<ul>");
            for source in &state.sources {
                let id = field(&source["id"]);
                write!(
                    html,
                    r#"<li><strong>{}</strong> · <code>{}</code> "#,
                    esc(field(&source["name"])),
                    esc(field(&source["base_url"]))
                )
                .unwrap();
                button(html, &l("选择", "Select"), "source_select", id, state.busy || source["enabled"] == false);
                button(html, &l("编辑", "Edit"), "source_edit", id, state.busy);
                button(html, &l("删除", "Delete"), "delete_source", id, state.busy);
                html.push_str("</li>");
            }
            html.push_str("</ul>");
        }
        "source" => {
            write!(
                html,
                r#"<form data-submit="source_save"><fieldset{disabled}>"#
            )
            .unwrap();
            for (key, cn, en, kind) in [
                ("name", "名称", "Name", "text"),
                ("base_url", "广场地址", "Plaza URL", "url"),
            ] {
                write!(html,r#"<label>{}<input type="{kind}" required value="{}" data-action="form" data-event="input" data-operation="{key}" data-focus="{key}"></label>"#,
                    l(cn,en),esc(field(&state.form[key]))).unwrap();
            }
            let checked = if state.form["enabled"] == true {
                " checked"
            } else {
                ""
            };
            write!(html,r#"<label><input type="checkbox" data-action="form" data-operation="enabled"{checked}>{}</label><button type="submit">{}</button></fieldset></form>"#,
                l("启用来源","Enable source"),l("保存","Save")).unwrap();
        }
        "upload" => {
            write!(html,r#"<form data-submit="upload_submit"><fieldset{disabled}><label>{}<input type="file" required data-file="card_archive" data-action="archive" data-focus="card-archive"></label><button type="submit">{}</button></fieldset></form>"#,
                l("本地卡片归档","Local card archive"),l("上传","Upload")).unwrap();
            if let Some(progress) = state.progress {
                write!(
                    html,
                    r#"<progress max="100" value="{progress}">{progress}%</progress>"#
                )
                .unwrap();
            }
        }
        "manifest" => {
            write!(
                html,
                r#"<h4>{}</h4><pre data-scroll="card-manifest">{}</pre>"#,
                esc(&state.manifest_title),
                esc(&state.manifest)
            )
            .unwrap();
            button(
                html,
                &l("复制清单", "Copy manifest"),
                "copy_manifest",
                "",
                state.manifest.is_empty(),
            );
        }
        _ => {
            write!(html, "<h4><code>{}</code></h4>", esc(&state.active_card)).unwrap();
            let versions = list(&state.current(remote)["versions"]);
            if remote {
                let choices = versions
                    .iter()
                    .map(|version| {
                        let id = field(&version["version"]);
                        (
                            id,
                            if version["registered"] == true {
                                format!("{} · {}", esc(id), l("已下载", "Downloaded"))
                            } else {
                                esc(id)
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                select(
                    html,
                    &l("待下载版本", "Version to download"),
                    "version",
                    "card-version",
                    &state.active_version,
                    &choices,
                );
                let registered = versions.iter().any(|version| {
                    version["version"] == state.active_version && version["registered"] == true
                });
                button(
                    html,
                    &l("下载并登记", "Download and register"),
                    "register",
                    "",
                    state.busy || registered,
                );
            }
            html.push_str("<ul>");
            for version in versions {
                let id = field(&version["version"]);
                write!(html, "<li>{} ", esc(id)).unwrap();
                button(
                    html,
                    &l("查看清单", "View manifest"),
                    "manifest",
                    id,
                    state.busy,
                );
                if !remote {
                    button(
                        html,
                        &l("删除版本", "Delete version"),
                        "delete_card",
                        field(&version["id"]),
                        state.busy,
                    );
                }
                html.push_str("</li>");
            }
            html.push_str("</ul>");
        }
    }
    html.push_str("</dialog>");
}
