use crate::escape_markup;
use serde_json::{Value, json};
use std::fmt::Write;

const LABELS: &[&str] = &[
    "镜像仓库 API",
    "使用 VOS 管理员 Bearer Token。镜像管理返回 code、category、data、msg 和 version，code 为 0 表示成功。",
    "拉取、同步、归档导入和回收返回 task_id，可查询任务进度。归档导入使用 multipart/form-data，其他写入请求使用 JSON。",
    "在镜像仓库的接入指引中获取 Docker 上传和下载命令。GET /registry/info 的 data.registry_port 是数据端口，可选的 data.published_address 是宿主机监听地址。回环地址仅用于宿主机或 SSH 本地转发。管理 API 契约不变。",
    "启动内置推理时，V-Scheduler 检查各节点的 Docker 镜像。对于缺失的镜像，先在「镜像仓库」拉取或导入对应标签，再启动部署。V-Scheduler 会通过节点管理中已登记的连接，将仓库中已有的镜像导入目标 Docker。",
    "控制端访问镜像仓库，目标节点使用已登记的 SSH 或本机连接接收镜像，仓库可保持回环监听。遇到 20730 时检查控制端的镜像仓库，遇到 20729 时在部署进度中检查目标节点连接、Docker 权限及可用磁盘空间。部署 API 路径和请求格式保持不变。",
    "接口",
    "参数",
];

const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/health", ""),
    ("GET", "/registry/info", ""),
    ("GET", "/registry/mirrors", ""),
    ("GET", "/network/addresses", ""),
    ("GET", "/registry/images", ""),
    ("GET", "/registry/images/detail", "repository"),
    ("DELETE", "/registry/images", "repository, tag?"),
    (
        "POST",
        "/registry/pull",
        "image, arch?, insecure?, mirror?, timeout_minutes?, retry_times?",
    ),
    (
        "POST",
        "/registry/sync",
        "repository, tag?, arch?, insecure?, mirror?, timeout_minutes?, retry_times?",
    ),
    (
        "POST",
        "/registry/import",
        "file, repository?, tag?, timeout_minutes?, retry_times?",
    ),
    (
        "POST",
        "/registry/clone",
        "repository, tag?, target_repository?, target_tag?, timeout_minutes?, retry_times?",
    ),
    (
        "POST",
        "/registry/rename",
        "repository, tag?, target_repository?, target_tag?, timeout_minutes?, retry_times?",
    ),
    ("GET", "/registry/gc", ""),
    ("PUT", "/registry/gc", ""),
    ("POST", "/registry/gc/run", ""),
    ("GET", "/tasks", ""),
    ("GET", "/tasks/{id}", ""),
    ("DELETE", "/tasks/{id}", ""),
    ("POST", "/tasks/{id}/cancel", ""),
    ("GET", "/settings", ""),
    ("PUT", "/settings/registries", ""),
    ("DELETE", "/settings/registries", ""),
    ("PUT", "/settings/proxy", ""),
];

pub(crate) fn render(input: &[u8]) -> Value {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return Value::Null;
    };
    if input["event"]["type"] == "labels" {
        return json!(LABELS);
    }
    let label = |key: &str| escape_markup(input["labels"][key].as_str().unwrap_or(key));
    let mut html = format!(
        r#"<section class="panel registry-api-docs" aria-labelledby="registry-api-title"><h2 id="registry-api-title">{}</h2><p><code>/app/com.ictrek.v-scheduler/api/v1/image-hub/runtime</code></p>"#,
        label(LABELS[0])
    );
    for text in &LABELS[1..LABELS.len() - 2] {
        write!(html, "<p>{}</p>", label(text)).unwrap();
    }
    write!(
        html,
        r#"<table><thead><tr><th scope="col">{}</th><th scope="col">{}</th></tr></thead><tbody>"#,
        label("接口"),
        label("参数")
    )
    .unwrap();
    for (method, path, fields) in ENDPOINTS {
        write!(
            html,
            r#"<tr><td><span class="method {}">{method}</span> <code>{path}</code></td><td>"#,
            method.to_ascii_lowercase()
        )
        .unwrap();
        if !fields.is_empty() {
            write!(html, "<code>{fields}</code>").unwrap();
        }
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table></section>");
    json!({"html":html,"state":null,"effects":[]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_embedded_repository_paths_and_escapes_translation_values() {
        let rendered = render(
            r#"{"event":{"type":"load"},"labels":{"镜像仓库 API":"Registry <API>"}}"#.as_bytes(),
        );
        let html = rendered["html"].as_str().unwrap();
        assert!(html.contains("Registry &lt;API&gt;"));
        assert!(html.contains("/app/com.ictrek.v-scheduler/api/v1/image-hub/runtime"));
        assert_eq!(html.matches("<tr>").count(), 24);
        assert!(html.contains("/tasks/{id}/cancel"));
        assert!(html.contains("timeout_minutes?, retry_times?"));
    }
}
