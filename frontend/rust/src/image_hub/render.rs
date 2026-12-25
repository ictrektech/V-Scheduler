use super::{State, active, items, transfer};
use crate::{escape_markup as esc, field};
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

pub(super) fn confirm_text(context: &Value, kind: &str, subject: &str, tag: &str) -> String {
    let cn = field(&context["locale"]).starts_with("zh");
    let question = match (kind, cn) {
        ("host_import", true) => "用所选节点镜像替换仓库中的同名标签",
        ("host_import", false) => "Replace the registry tag with the selected node image",
        ("remove", true) if tag.is_empty() => "删除此仓库的全部标签",
        ("remove", false) if tag.is_empty() => "Delete all tags in this repository",
        ("remove", true) => "删除镜像标签",
        ("remove", false) => "Delete this image tag",
        ("cancel_task", true) => "停止此任务",
        ("cancel_task", false) => "Stop this task",
        ("delete_task", true) => "删除任务记录",
        ("delete_task", false) => "Remove this task record",
        ("remove_credential", true) => "删除此仓库的认证信息",
        ("remove_credential", false) => "Remove credentials for this registry",
        (_, true) => "执行镜像仓库垃圾回收",
        (_, false) => "Run registry garbage collection",
    };
    if tag.is_empty() {
        format!("{question} {subject}?")
    } else {
        format!("{question} {subject}:{tag}?")
    }
}

fn button(
    html: &mut String,
    label: &str,
    action: &str,
    mode: &str,
    value: &str,
    tag: &str,
    disabled: bool,
) {
    let disabled = if disabled { " disabled" } else { "" };
    write!(html, r#"<button type="button" class="quiet" data-action="{action}" data-operation="{mode}" data-value="{}" data-image="{}" data-focus="{action}:{mode}:{}:{}"{disabled}>{label}</button>"#,
        esc(value),esc(tag),esc(value),esc(tag)).unwrap();
}

fn select_html(
    html: &mut String,
    label: &str,
    name: &str,
    selected: &str,
    choices: &[(&str, &str)],
) {
    write!(
        html,
        r#"<label>{label}<select data-action="form" data-operation="{name}" data-focus="{name}" aria-label="{label}">"#
    )
    .unwrap();
    for (id, name) in choices {
        let state = if *id == selected { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{}"{state}>{}</option>"#,
            esc(id),
            esc(name)
        )
        .unwrap();
    }
    html.push_str("</select></label>");
}

fn input(html: &mut String, label: &str, name: &str, value: &Value, kind: &str, constraints: &str) {
    let attr = match kind {
        "checkbox" if *value == true => " checked".into(),
        "checkbox" => String::new(),
        "password" => r#" data-private-field="registry-password" autocomplete="off""#.into(),
        _ if value.is_number() => format!(r#" value="{value}""#),
        _ => format!(r#" value="{}""#, esc(field(value))),
    };
    let event = if kind == "checkbox" {
        "change"
    } else {
        "input"
    };
    write!(html,r#"<label>{label}<input type="{kind}" data-action="form" data-event="{event}" data-operation="{name}" data-focus="{name}"{attr} {constraints}></label>"#).unwrap();
}

fn bytes(value: Option<u64>) -> String {
    let Some(value) = value else {
        return "–".into();
    };
    if value < 1024 {
        return format!("{value} B");
    }
    let units = ["KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut amount = value as f64 / 1024.0;
    let mut index = 0;
    while amount >= 1024.0 && index < units.len() - 1 {
        amount /= 1024.0;
        index += 1;
    }
    let precision = if amount >= 100.0 {
        0
    } else if amount >= 10.0 {
        1
    } else {
        2
    };
    format!("{amount:.precision$} {}", units[index])
}

fn time(html: &mut String, value: &Value) {
    if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
        let text = esc(text);
        write!(
            html,
            r#"<time datetime="{text}" data-local-date>{text}</time>"#
        )
        .unwrap();
    } else {
        html.push('–');
    }
}

fn errors(html: &mut String, state: &State, l: Labels) {
    if !state.error.is_null() {
        let text = if let Some(label) = state.error["label"].as_str() {
            match label {
                "Choose an image archive" => l("请选择镜像归档", label),
                "Select at least one platform" => l("请至少选择一个平台", label),
                "Enter a valid tagged image reference" => l("请输入有效的镜像引用", label),
                "Select a different repository or tag" => l("请选择不同的仓库或标签", label),
                "Enter a valid repository and tag" => l("请输入有效的仓库和标签", label),
                "Enter the registry host and username" => l("请输入仓库主机和用户名", label),
                _ => l("请输入不含协议的镜像源主机名", label),
            }
        } else {
            let message = field(&state.error["message"]);
            let code = state.error["code"]
                .as_u64()
                .map(|code| code.to_string())
                .unwrap_or_else(|| field(&state.error["code"]).to_owned());
            format!(
                "{} {} {}",
                l("操作失败", "Operation failed"),
                esc(&code),
                esc(message)
            )
        };
        write!(html, r#"<p class="error" role="alert">{text}</p>"#).unwrap();
    }
}

pub(super) fn page(state: &State, context: &Value) -> String {
    let l = lang(context);
    let mut html = format!(
        r#"<section class="section panel registry-console"><div class="section-title"><h2>{}</h2><div class="registry-actions">"#,
        l("镜像仓库", "Image registry")
    );
    for (mode, cn, en) in [
        ("pull", "拉取镜像", "Pull image"),
        ("import", "导入归档", "Import archive"),
        ("gc", "垃圾回收", "Garbage collection"),
        ("settings", "仓库设置", "Registry settings"),
        ("guide", "访问指南", "Access guide"),
        ("tasks", "任务", "Tasks"),
    ] {
        let mut label = l(cn, en);
        if mode == "tasks" && !state.tasks.is_empty() {
            write!(label, " ({})", state.tasks.len()).unwrap();
        }
        button(&mut html, &label, "open", mode, "", "", state.busy);
    }
    button(
        &mut html,
        &l("刷新", "Refresh"),
        "refresh",
        "",
        "",
        "",
        state.loading,
    );
    html.push_str("</div></div>");
    if state.dialog.is_empty() {
        errors(&mut html, state, l);
    }
    if !state.notice.is_empty() {
        let message = match state.notice.as_str() {
            "Saved" => l("操作已提交", "Change submitted"),
            "Copied" => l("已复制", "Copied"),
            _ => l("复制失败", "Copy failed"),
        };
        write!(html, r#"<p role="status">{message}</p>"#).unwrap();
    }
    if state.repository.is_empty() && state.error.is_null() && !state.loading {
        let tags = state
            .images
            .iter()
            .map(|row| items(&row["tags"]).len())
            .sum();
        let host = state.host["items"]
            .as_array()
            .filter(|_| state.host["enabled"] == true)
            .map(Vec::len);
        crate::workspace::metrics(
            &mut html,
            &[
                (
                    &l("已入库", "Managed repositories"),
                    Some(state.images.len()),
                    "total",
                ),
                (&l("镜像标签", "Image tags"), Some(tags), "success"),
                (&l("来源节点镜像", "Source images"), host, "muted"),
            ],
        );
    }
    address(&mut html, state, l);
    if state.repository.is_empty() {
        list(&mut html, state, l);
        host_list(&mut html, state, l);
    } else {
        detail(&mut html, state, l);
    }
    if !state.dialog.is_empty() {
        dialog(&mut html, state, context, l);
    }
    html.push_str("</section>");
    html
}

fn address(html: &mut String, state: &State, l: Labels) {
    if state.address().is_empty() {
        return;
    }
    write!(html,r#"<div class="registry-address"><label>{}<select data-action="address" data-focus="registry-address">"#,l("镜像仓库地址","Registry address")).unwrap();
    for ip in &state.addresses {
        let selected = if *ip == state.selected_ip {
            " selected"
        } else {
            ""
        };
        let ip = esc(ip);
        write!(html, r#"<option value="{ip}"{selected}>{ip}</option>"#).unwrap();
    }
    write!(
        html,
        r#"</select></label><code>http://{}</code>"#,
        esc(&state.address())
    )
    .unwrap();
    button(
        html,
        &l("复制地址", "Copy address"),
        "copy",
        "address",
        "",
        "",
        false,
    );
    if state
        .selected_ip
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
    {
        write!(
            html,
            r#"<small>{}</small>"#,
            l(
                "仓库仅监听本机。跨节点导入请在下方选择来源节点，或打开访问指南使用 SSH 隧道。",
                "Loopback only. Choose a source node below or use the SSH tunnel in Access guide."
            )
        )
        .unwrap();
    }
    html.push_str("</div>");
}

fn headers(html: &mut String, names: &[String]) {
    html.push_str(r#"<div class="registry-table"><table><thead><tr>"#);
    for name in names {
        write!(html, r#"<th scope="col">{name}</th>"#).unwrap();
    }
    html.push_str("</tr></thead><tbody>");
}

fn list(html: &mut String, state: &State, l: Labels) {
    let search = l(
        "搜索仓库和宿主机镜像",
        "Search repositories and host images",
    );
    write!(html,r#"<label class="registry-search">{search}<input type="search" data-action="query" data-event="input" data-focus="registry-search" value="{}"></label>"#,esc(&state.query)).unwrap();
    let query = state.query.trim().to_lowercase();
    write!(
        html,
        "<h3>{} ({})</h3>",
        l("已入库", "Managed repositories"),
        state.images.len()
    )
    .unwrap();
    let repositories: Vec<_> = state
        .images
        .iter()
        .filter(|row| field(&row["repository"]).to_lowercase().contains(&query))
        .collect();
    if repositories.is_empty() {
        let empty = if state.loading {
            l("正在读取镜像…", "Loading images…")
        } else {
            l("没有符合条件的镜像仓库", "No matching image repositories")
        };
        write!(html, "<p>{empty}</p>").unwrap();
        return;
    }
    headers(
        html,
        &[
            l("仓库", "Repository"),
            l("标签", "Tags"),
            l("大小", "Size"),
            l("创建时间", "Created"),
            l("操作", "Actions"),
        ],
    );
    for row in repositories {
        let repository = field(&row["repository"]);
        let tags = items(&row["tags"]);
        html.push_str("<tr><th scope=\"row\">");
        button(html, &esc(repository), "detail", "", repository, "", false);
        write!(
            html,
            "<small>{} {}</small></th><td>",
            tags.len(),
            l("个标签", "tags")
        )
        .unwrap();
        for tag in tags.iter().take(6) {
            write!(html, "<code>{}</code> ", esc(field(&tag["tag"]))).unwrap();
        }
        if tags.len() > 6 {
            write!(html, "+{}", tags.len() - 6).unwrap();
        }
        let mut sizes = tags
            .iter()
            .filter_map(|tag| tag["size_bytes"].as_u64())
            .peekable();
        let size = if sizes.peek().is_some() {
            Some(sizes.fold(0u64, u64::saturating_add))
        } else {
            None
        };
        write!(html, "</td><td>{}</td><td>", bytes(size)).unwrap();
        if let Some(date) = tags
            .iter()
            .map(|tag| &tag["created"])
            .filter(|date| date.is_string())
            .max_by_key(|date| field(date))
        {
            time(html, date);
        } else {
            html.push('–');
        }
        html.push_str(r#"</td><td class="registry-actions">"#);
        button(
            html,
            &l("详情", "Details"),
            "detail",
            "",
            repository,
            "",
            false,
        );
        row_actions(html, state, l, repository, "");
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table></div>");
}

fn detail(html: &mut String, state: &State, l: Labels) {
    button(
        html,
        &l("返回镜像列表", "Back to images"),
        "back",
        "",
        "",
        "",
        false,
    );
    write!(html, "<h3>{}</h3>", esc(&state.repository)).unwrap();
    headers(
        html,
        &[
            l("标签", "Tag"),
            l("摘要和平台", "Digest and platforms"),
            l("大小", "Size"),
            l("创建时间", "Created"),
            l("操作", "Actions"),
        ],
    );
    for tag in &state.detail {
        let id = field(&tag["tag"]);
        write!(
            html,
            r#"<tr><th scope="row"><code>{}</code></th><td><code>{}</code>"#,
            esc(id),
            esc(field(&tag["digest"]))
        )
        .unwrap();
        for platform in items(&tag["platforms"]) {
            write!(
                html,
                r#"<div><code>{}/{}</code> {} <code>{}</code></div>"#,
                esc(field(&platform["os"])),
                esc(field(&platform["architecture"])),
                esc(field(&platform["variant"])),
                esc(field(&platform["digest"]))
            )
            .unwrap();
        }
        write!(
            html,
            "</td><td>{}</td><td>",
            bytes(tag["size_bytes"].as_u64())
        )
        .unwrap();
        time(html, &tag["created"]);
        html.push_str(r#"</td><td class="registry-actions">"#);
        button(
            html,
            &l("分发命令", "Distribution commands"),
            "open",
            "commands",
            &state.repository,
            id,
            false,
        );
        row_actions(html, state, l, &state.repository, id);
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table></div>");
}

fn row_actions(html: &mut String, state: &State, l: Labels, repository: &str, tag: &str) {
    for (mode, cn, en) in [
        ("sync", "同步", "Sync"),
        ("clone", "克隆", "Clone"),
        ("rename", "改名", "Rename"),
    ] {
        button(html, &l(cn, en), "open", mode, repository, tag, state.busy);
    }
    button(
        html,
        &l("删除", "Delete"),
        "remove",
        "",
        repository,
        tag,
        state.busy,
    );
}

fn dialog(html: &mut String, state: &State, context: &Value, l: Labels) {
    let title = match state.dialog.as_str() {
        "pull" => l("拉取镜像", "Pull image"),
        "sync" => l("同步镜像", "Sync image"),
        "clone" => l("克隆镜像", "Clone image"),
        "rename" => l("重命名镜像", "Rename image"),
        "import" => l("导入镜像归档", "Import image archive"),
        "gc" => l("仓库垃圾回收", "Registry garbage collection"),
        "settings" => l("镜像仓库设置", "Registry settings"),
        "tasks" => l("镜像任务", "Image tasks"),
        _ => l("镜像分发命令", "Image distribution commands"),
    };
    write!(html,r#"<dialog class="registry-dialog" data-scroll="registry-dialog" data-modal data-cancel="close" aria-labelledby="registry-dialog-title"><header><h3 id="registry-dialog-title">{title}</h3>"#).unwrap();
    button(html, &l("关闭", "Close"), "close", "", "", "", state.busy);
    html.push_str("</header>");
    errors(html, state, l);
    match state.dialog.as_str() {
        "pull" | "sync" | "clone" | "rename" | "import" => transfer_form(html, state, l),
        "tasks" => tasks(html, state, l),
        "settings" => settings_form(html, state, l),
        "gc" => gc_form(html, state, l),
        _ => {
            if state.dialog_repository.is_empty() {
                input(html,&l("镜像名与标签","Image and tag"),"command_image",
                    state.form.get("command_image").unwrap_or(&Value::Null),"text",r#"placeholder="docker.io/library/alpine:latest""#);
                if let Some(value)=state.form.get("command_image") {
                    if transfer::parse_image(field(value)).is_none() {
                        write!(html,"<p>{}</p>",l("请填写有效镜像名称。","Enter a valid image reference.")).unwrap();
                    }
                }
            }
            if state.loopback() {
                let local = state.form.get("connection").and_then(Value::as_str)==Some("local");
                write!(html,r#"<label>{}<select data-action="form" data-operation="connection"><option value="ssh">{}</option><option value="local"{}>{}</option></select></label><p>{}</p>"#,
                    l("执行位置","Run on"),l("其他节点 · SSH 隧道","Other node · SSH tunnel"),if local {" selected"} else {""},
                    l("主节点本机","Primary host"),l("仓库仅监听本机。跨机命令使用 SSH 登录主节点，默认使用当前用户名，可先设置 IH_SSH_TARGET=user@host。也可直接在来源节点列表中导入。","The registry listens on loopback. Remote commands use SSH to the primary as the current user. Set IH_SSH_TARGET=user@host to override, or import from the source list.")).unwrap();
            }
            for (mode, cn, en) in [
                ("pull", "拉取镜像", "Pull image"),
                ("push", "上传镜像", "Push image"),
            ] {
                let cmd =
                    transfer::command(state, context, mode, &state.dialog_repository, &state.tag);
                if !cmd.is_empty() {
                    write!(html, "<h4>{}</h4><pre>{}</pre>", l(cn, en), esc(&cmd)).unwrap();
                    button(
                        html,
                        &l("复制命令", "Copy command"),
                        "copy",
                        mode,
                        &state.dialog_repository,
                        &state.tag,
                        false,
                    );
                }
            }
        }
    }
    html.push_str("</dialog>");
}

fn transfer_form(html: &mut String, state: &State, l: Labels) {
    let get = |name| state.form.get(name).unwrap_or(&Value::Null);
    let pending = if state.busy { " disabled" } else { "" };
    write!(html, r#"<form data-submit="submit"><fieldset{pending}>"#).unwrap();
    if !state.dialog_repository.is_empty() {
        write!(
            html,
            "<p><code>{}{}</code></p>",
            esc(&state.dialog_repository),
            if state.tag.is_empty() {
                String::new()
            } else {
                format!(":{}", esc(&state.tag))
            }
        )
        .unwrap();
    }
    match state.dialog.as_str() {
        "pull" | "sync" => {
            if state.dialog == "pull" {
                input(
                    html,
                    &l("上游镜像", "Upstream image"),
                    "image",
                    get("image"),
                    "text",
                    "required placeholder=\"docker.io/library/alpine:latest\"",
                );
            }
            let all = l("全部架构", "All architectures");
            let host = l("宿主机架构", "Host architecture");
            let specific = l("指定架构", "Specific architectures");
            select_html(
                html,
                &l("架构", "Architecture"),
                "arch",
                field(get("arch")),
                &[("all", &all), ("host", &host), ("specific", &specific)],
            );
            if get("arch") == "specific" {
                write!(html,r#"<label>{0}<select multiple size="5" required data-action="form" data-operation="platforms" data-focus="platforms" aria-label="{0}">"#,l("平台","Platforms")).unwrap();
                for platform in [
                    "linux/amd64",
                    "linux/arm64",
                    "linux/arm",
                    "linux/386",
                    "linux/ppc64le",
                    "linux/s390x",
                    "linux/riscv64",
                ] {
                    let selected = if items(get("platforms")).iter().any(|item| item == platform) {
                        " selected"
                    } else {
                        ""
                    };
                    write!(
                        html,
                        r#"<option value="{platform}"{selected}>{platform}</option>"#
                    )
                    .unwrap();
                }
                html.push_str("</select></label>");
            }
            let upstream = if state.dialog == "pull" {
                field(get("image"))
            } else {
                &state.dialog_repository
            };
            let image = transfer::parse_image(upstream);
            let registry = image.as_ref().map_or("docker.io", |image| image.registry);
            let direct = l("直接访问上游", "Direct upstream");
            let custom = l("自定义镜像源", "Custom mirror");
            let mut choices = vec![("", &*direct), ("custom", &*custom)];
            choices.extend(
                state
                    .mirrors
                    .iter()
                    .filter(|mirror| {
                        field(&mirror["upstream_registry"]).eq_ignore_ascii_case(registry)
                    })
                    .map(|mirror| (field(&mirror["host"]), field(&mirror["host"]))),
            );
            select_html(
                html,
                &l("加速镜像源", "Registry mirror"),
                "mirror",
                field(get("mirror")),
                &choices,
            );
            if get("mirror") == "custom" {
                input(
                    html,
                    &l("镜像源主机", "Mirror host"),
                    "custom_mirror",
                    get("custom_mirror"),
                    "text",
                    "required placeholder=\"registry.example.com\"",
                );
            }
            if let Some(image) = image {
                let mirror = if get("mirror") == "custom" {
                    field(get("custom_mirror"))
                } else {
                    field(get("mirror"))
                };
                let source = if mirror.trim().is_empty() {
                    image.registry
                } else {
                    mirror.trim()
                };
                write!(
                    html,
                    "<p>{} <code>{}/{}:{}</code></p>",
                    l("实际拉取源", "Pull source"),
                    esc(source),
                    esc(&image.repository),
                    esc(image.tag)
                )
                .unwrap();
            }
            input(
                html,
                &l(
                    "允许上游使用 HTTP 或自签名证书",
                    "Allow upstream HTTP or self-signed certificates",
                ),
                "insecure",
                get("insecure"),
                "checkbox",
                "",
            );
        }
        "import" => {
            write!(html,r#"<label>{}<input type="file" data-action="archive" data-file="archive" data-focus="archive" required></label>"#,l("Docker 或 OCI 镜像归档","Docker or OCI image archive")).unwrap();
            input(
                html,
                &l("目标仓库（可选）", "Target repository (optional)"),
                "repository",
                get("repository"),
                "text",
                "",
            );
            input(
                html,
                &l("目标标签（可选）", "Target tag (optional)"),
                "tag",
                get("tag"),
                "text",
                "",
            );
        }
        _ => {
            input(
                html,
                &l("目标仓库", "Target repository"),
                "target_repository",
                get("target_repository"),
                "text",
                "",
            );
            if !state.tag.is_empty() {
                input(
                    html,
                    &l("目标标签", "Target tag"),
                    "target_tag",
                    get("target_tag"),
                    "text",
                    "",
                );
            }
        }
    }
    input(
        html,
        &l(
            "超时分钟数（0 表示不限）",
            "Timeout in minutes (0 for unlimited)",
        ),
        "timeout_minutes",
        get("timeout_minutes"),
        "number",
        "min=\"0\" step=\"1\"",
    );
    input(
        html,
        &l("重试次数", "Retries"),
        "retry_times",
        get("retry_times"),
        "number",
        "min=\"0\" step=\"1\"",
    );
    write!(
        html,
        r#"<button type="submit">{}</button></fieldset></form>"#,
        l("提交", "Submit")
    )
    .unwrap();
    if let Some(percent) = state.uploaded {
        write!(
            html,
            r#"<label>{} <progress value="{percent}" max="100">{percent}%</progress></label>"#,
            l("上传进度", "Upload progress")
        )
        .unwrap();
    }
}

fn transfer_progress(html: &mut String, task: &Value, l: Labels) {
    let detail = &task["progress_detail"];
    let phase = match field(&detail["phase"]) {
        "login" => l("登录仓库", "Signing in"),
        "preparing" => l("准备镜像", "Preparing image"),
        "copying" => l("复制镜像层", "Copying layers"),
        "writing" => l("写入清单", "Writing manifest"),
        "gc" => l("清理中", "Cleaning up"),
        _ if task["status"] == "running" => l("处理中", "Processing"),
        _ => l("等待执行", "Queued"),
    };
    if let Some(percent) = detail["percent"].as_u64() {
        write!(html, r#"<label class="transfer-meter"><progress value="{percent}" max="100"></progress> {percent}%</label>"#).unwrap();
    } else if active(task) {
        write!(
            html,
            r#"<label class="transfer-meter"><progress></progress> {phase}</label>"#
        )
        .unwrap();
    }
    if active(task) {
        let layers = detail["layers_done"].as_u64().unwrap_or(0);
        write!(
            html,
            "<p>{} {layers}",
            l("已处理镜像层", "Layers processed")
        )
        .unwrap();
        if let Some(r) = detail["process_read_bytes"].as_u64() {
            write!(
                html,
                " · {} {} · {} {}",
                l("进程读取", "Process read"),
                bytes(Some(r)),
                l("写入", "Written"),
                bytes(detail["process_write_bytes"].as_u64())
            )
            .unwrap();
        }
        html.push_str("</p>");
        if let Some(delay) = detail["retry_in_secs"].as_u64() {
            write!(html, "<p>{} {delay} s</p>", l("等待重试", "Retry in")).unwrap();
        }
    }
}

#[test]
fn transfer_without_total_shows_activity() {
    let mut html = String::new();
    transfer_progress(
        &mut html,
        &serde_json::json!({"status":"running","progress_detail":{"layers_done":2,"process_read_bytes":2048,"phase":"copying"}}),
        |_, en| en.into(),
    );
    assert!(
        html.contains("<progress>")
            && html.contains("Layers processed 2")
            && html.contains("KiB")
            && !html.contains('%')
    );
}

fn tasks(html: &mut String, state: &State, l: Labels) {
    if state.tasks.is_empty() {
        write!(html, "<p>{}</p>", l("暂无镜像任务", "No image tasks")).unwrap();
    }
    for task in &state.tasks {
        let id = field(&task["id"]);
        let status = match field(&task["status"]) {
            "pending" => l("等待中", "Pending"),
            "running" if task["cancel_requested"] == true => l("正在停止", "Stopping"),
            "running" => l("运行中", "Running"),
            "succeeded" => l("已完成", "Succeeded"),
            "failed" => l("失败", "Failed"),
            "cancelled" => l("已取消", "Cancelled"),
            value => esc(value),
        };
        write!(
            html,
            r#"<article class="registry-task"><h4>{}</h4><p>{status} · "#,
            esc(field(&task["title"]))
        )
        .unwrap();
        time(html, &task["created_at"]);
        write!(
            html,
            r#"</p><p><code>{}</code> → <code>{}</code></p>"#,
            esc(field(&task["source"])),
            esc(field(&task["dest"]))
        )
        .unwrap();
        transfer_progress(html, task, l);
        if !task["gc"].is_null() {
            let summary = &task["gc"];
            write!(
                html,
                "<p>{} · {} {} · {} {} · {}</p>",
                if summary["dry_run"] == true {
                    l("预演结果", "Dry run result")
                } else {
                    l("回收结果", "Collection result")
                },
                l("层", "Blobs"),
                summary["blobs_deleted"],
                l("清单", "Manifests"),
                summary["manifests_deleted"],
                bytes(summary["freed_bytes"].as_u64())
            )
            .unwrap();
        }
        button(html, &l("查看日志", "View logs"), "task", "", id, "", false);
        if active(task) {
            button(
                html,
                &l("停止", "Stop"),
                "cancel_task",
                "",
                id,
                "",
                state.busy || task["cancel_requested"] == true,
            );
        } else {
            button(
                html,
                &l("删除记录", "Remove record"),
                "delete_task",
                "",
                id,
                "",
                state.busy,
            );
        }
        if id == state.task {
            let logs = items(&task["logs"])
                .iter()
                .map(|log| esc(field(log)))
                .collect::<Vec<_>>()
                .join("\n");
            let text = if logs.is_empty() && active(task) {
                l("等待导入工具输出日志…", "Waiting for transfer logs…")
            } else {
                logs
            };
            write!(
                html,
                r#"<pre class="live-output" data-follow data-scroll="task-log:{}">{text}</pre>"#,
                esc(id)
            )
            .unwrap();
            if let Some(error) = task["error"].as_str() {
                write!(html, r#"<p class="error">{}</p>"#, esc(error)).unwrap();
            }
        }
        html.push_str("</article>");
    }
}

fn settings_form(html: &mut String, state: &State, l: Labels) {
    let get = |name| state.form.get(name).unwrap_or(&Value::Null);
    write!(
        html,
        "<h4>{}</h4>",
        l("上游仓库认证", "Upstream registry authentication")
    )
    .unwrap();
    for registry in items(&state.settings["registries"]) {
        let host = field(&registry["host"]);
        write!(
            html,
            "<div><code>{}</code> {}",
            esc(host),
            esc(field(&registry["username"]))
        )
        .unwrap();
        button(
            html,
            &l("编辑", "Edit"),
            "select_credential",
            "",
            host,
            "",
            state.busy,
        );
        button(
            html,
            &l("删除", "Delete"),
            "remove_credential",
            "",
            host,
            "",
            state.busy,
        );
        html.push_str("</div>");
    }
    html.push_str(r#"<div class="registry-fields">"#);
    input(
        html,
        &l("仓库主机", "Registry host"),
        "host",
        get("host"),
        "text",
        "",
    );
    input(
        html,
        &l("用户名", "Username"),
        "username",
        get("username"),
        "text",
        "",
    );
    input(
        html,
        &l(
            "密码（留空保留已保存的密码）",
            "Password (leave empty to keep saved password)",
        ),
        "password",
        &Value::Null,
        "password",
        "",
    );
    button(
        html,
        &l("保存认证", "Save credentials"),
        "save_credential",
        "",
        "",
        "",
        state.busy,
    );
    html.push_str("</div>");
    write!(html, "<h4>{}</h4>", l("上游代理", "Upstream proxy")).unwrap();
    html.push_str(r#"<div class="registry-fields">"#);
    let proxy = &state.settings["proxy"];
    let get = |name| state.form.get(name).unwrap_or(&proxy[name]);
    input(
        html,
        &l("启用代理", "Enable proxy"),
        "enabled",
        get("enabled"),
        "checkbox",
        "",
    );
    for (key, label) in [
        ("http_proxy", "HTTP_PROXY"),
        ("https_proxy", "HTTPS_PROXY"),
        ("no_proxy", "NO_PROXY"),
    ] {
        input(html, label, key, get(key), "text", "");
    }
    button(
        html,
        &l("保存代理配置", "Save proxy settings"),
        "save_proxy",
        "",
        "",
        "",
        state.busy,
    );
    html.push_str("</div>");
}

fn gc_form(html: &mut String, state: &State, l: Labels) {
    if state.gc["available"] == false {
        write!(
            html,
            "<p>{}: {}</p>",
            l("垃圾回收不可用", "Garbage collection unavailable"),
            esc(field(&state.gc["unavailable_reason"]))
        )
        .unwrap();
    }
    write!(
        html,
        "<p>{} {} · {} ",
        l("仓库存储", "Registry storage"),
        bytes(state.gc["storage_bytes"].as_u64()),
        l("下次执行", "Next run")
    )
    .unwrap();
    time(html, &state.gc["next_run_at"]);
    html.push_str(r#"</p><div class="registry-fields">"#);
    let get = |name| state.form.get(name).unwrap_or(&state.gc[name]);
    input(
        html,
        &l("自动回收", "Automatic collection"),
        "enabled",
        get("enabled"),
        "checkbox",
        "",
    );
    input(
        html,
        &l("回收间隔（小时）", "Interval (hours)"),
        "interval_hours",
        get("interval_hours"),
        "number",
        "min=\"1\" max=\"720\" step=\"1\"",
    );
    input(
        html,
        &l("删除无标签清单", "Remove untagged manifests"),
        "delete_untagged",
        get("delete_untagged"),
        "checkbox",
        "",
    );
    button(
        html,
        &l("保存回收配置", "Save collection settings"),
        "save_gc",
        "",
        "",
        "",
        state.busy,
    );
    input(
        html,
        &l("预演（只统计）", "Dry run (count only)"),
        "dry_run",
        state.form.get("dry_run").unwrap_or(&Value::Bool(true)),
        "checkbox",
        "",
    );
    input(
        html,
        &l(
            "超时分钟数（0 表示不限）",
            "Timeout in minutes (0 for unlimited)",
        ),
        "timeout_minutes",
        get("timeout_minutes"),
        "number",
        "min=\"0\" step=\"1\"",
    );
    button(
        html,
        &l("运行垃圾回收", "Run garbage collection"),
        "run_gc",
        "",
        "",
        "",
        state.busy || state.gc["available"] != true || state.gc["running_task_id"].is_string(),
    );
    html.push_str("</div>");
}

fn host_list(html: &mut String, state: &State, l: Labels) {
    let rows = items(&state.host["items"]);
    write!(
        html,
        r#"<div class="registry-actions"><h3>{} ({})</h3>"#,
        l("来源节点镜像", "Source images"),
        rows.len()
    )
    .unwrap();
    let disabled = if state.loading || state.busy { " disabled" } else { "" };
    write!(html,r#"<label class="registry-source">{}<select data-action="source_node" data-focus="registry-source"{}><option value="">{}</option>"#,
        l("来源节点","Source node"), disabled, l("主节点 · 本机","Primary · Local")).unwrap();
    for node in &state.sources {
        let selected = if node["id"] == state.source_node { " selected" } else { "" };
        write!(html,r#"<option value="{}"{}>{} · {}</option>"#,esc(field(&node["id"])),selected,
            esc(field(&node["name"])),esc(field(&node["host"]))).unwrap();
    }
    if !state.source_node.is_empty() && !state.sources.iter().any(|n| n["id"] == state.source_node) {
        write!(html,r#"<option selected disabled>{}</option>"#,l("节点不可用","Node unavailable")).unwrap();
    }
    html.push_str("</select></label>");
    button(
        html,
        &l("刷新镜像列表", "Refresh images"),
        "refresh",
        "",
        "",
        "",
        state.loading,
    );
    html.push_str("</div>");
    if state.sources_failed && !state.loading {
        write!(html,"<p>{}</p>",l("无法读取 SSH 节点，请检查内置推理服务后刷新。","Cannot list SSH nodes. Check the embedded inference service and refresh.")).unwrap();
    }
    if !state.source_node.is_empty() {
        let hint = if state.loading { l("正在读取节点镜像…","Reading node images…") }
            else if state.host["enabled"] != true { l("读取失败，请检查节点 SSH、sudo 权限和 Docker 后刷新。","Check SSH connectivity, sudo permissions and Docker, then refresh.") }
            else { l("通过 SSH 导入主节点仓库。请为镜像归档预留临时空间。","Import over SSH into the primary registry. Reserve temporary space for the archive.") };
        write!(html,"<p>{hint}</p>").unwrap();
        if state.host["enabled"] != true { return; }
    }
    if state.host["enabled"] != true {
        let msg = if state.loading {
            l("正在读取…", "Loading…")
        } else if state.host["enabled"] == false {
            l(
                "请在应用配置中开启主节点宿主机访问并设置 PID 模式为 host。",
                "Enable primary host access and set PID mode to host in app settings.",
            )
        } else {
            l(
                "无法读取宿主机镜像，请检查主节点 Docker 和访问权限。",
                "Cannot list host images. Check Docker and primary host access.",
            )
        };
        write!(html, "<p>{msg}</p>").unwrap();
        return;
    }
    let query = state.query.trim().to_lowercase();
    let mut matches = rows
        .iter()
        .filter(|r| field(&r["reference"]).to_lowercase().contains(&query))
        .peekable();
    if matches.peek().is_none() {
        write!(
            html,
            "<p>{}</p>",
            l("没有匹配的带标签镜像", "No matching tagged images")
        )
        .unwrap();
        return;
    }
    html.push_str(r#"<div style="max-height:28rem;overflow:auto">"#);
    headers(
        html,
        &[
            l("镜像及标签", "Image and tag"),
            "ID".into(),
            l("大小", "Size"),
            l("与仓库对比", "Registry comparison"),
            l("操作", "Actions"),
        ],
    );
    for row in matches {
        let name = field(&row["reference"]);
        let id = field(&row["id"]);
        let (status, action) = match field(&row["state"]) {
            "new" => (l("未入库", "Not imported"), l("导入", "Import")),
            "updated" => (
                l("内容不同", "Content differs"),
                l("更新导入", "Import update"),
            ),
            "current" => (l("已同步", "In sync"), String::new()),
            _ => (
                l("无法比较，已保护", "Cannot compare, protected"),
                String::new(),
            ),
        };
        let short: String = id.trim_start_matches("sha256:").chars().take(12).collect();
        write!(html,r#"<tr><td style="overflow-wrap:anywhere">{}</td><td title="{}"><code>{}</code></td><td>{}</td><td>{status}</td><td>"#,esc(name),esc(id),esc(&short),bytes(row["size"].as_u64())).unwrap();
        if !action.is_empty() {
            button(
                html,
                &action,
                "host_import",
                "",
                name,
                id,
                state.busy || state.loading,
            );
        }
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table></div></div>");
}
