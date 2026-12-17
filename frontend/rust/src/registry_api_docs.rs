use crate::escape_markup;
use serde_json::{Value, json};
use std::fmt::Write;

const LABELS: &[&str] = &[
    "镜像仓库 API",
    "镜像仓库 → 宿主机镜像 → 导入，打开「任务」查看阶段、镜像层计数和导入进程读写量。「查看日志」显示工具输出。总量未知时显示活动条，进程读写量包含临时文件和重复读写，不能当作镜像大小或完成比例。",
    "VOS 管理员使用 Authorization: Bearer <VOS_TOKEN>。在 /api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime 下调用 GET /tasks 或 GET /tasks/{id}。用导入返回的 task_id 替换 {id}。data.tasks[] 或 data 中的 progress_detail 包含 phase、layers_done 和 percent（0–100，未知为 null）。process_read_bytes 与 process_write_bytes 为当前导入进程的累计读写字节数，重试重新计数，无法采样或旧任务为 null。",

    "使用 VOS 管理员 Bearer Token。镜像管理返回 code、category、data、msg 和 version，code 为 0 表示成功。",
    "拉取、同步、归档导入和回收返回 task_id，可查询任务进度。归档导入使用 multipart/form-data，其他写入请求使用 JSON。",
    "在镜像仓库的接入指引中获取 Docker 上传和下载命令。GET /registry/info 的 data.registry_port 是数据端口，可选的 data.published_address 是宿主机监听地址。回环地址仅用于宿主机或 SSH 本地转发。管理 API 契约不变。",
    "启动内置推理时，V-Scheduler 检查各节点的 Docker 镜像。对于缺失的镜像，先在「镜像仓库」拉取或导入对应标签，再启动部署。V-Scheduler 会通过节点管理中已登记的连接，将仓库中已有的镜像导入目标 Docker。",
    "控制端访问镜像仓库，目标节点使用已登记的 SSH 或本机连接接收镜像，仓库可保持回环监听。遇到 20730 时检查控制端的镜像仓库，遇到 20729 时在部署进度中检查目标节点连接、Docker 权限及可用磁盘空间。部署 API 路径和请求格式保持不变。",
    "镜像仓库 → 宿主机镜像自动列出主节点 Docker 中带标签的镜像。新安装默认开启宿主机访问和 host PID 模式，升级时检查原配置。点击「检测宿主机更新」重新比较本地内容，不访问上游。选择「导入」，或确认「更新导入」替换仓库同名标签。多架构索引受保护。任务完成后刷新查看。",
    "GET /registry/host-images → data.enabled (bool), items[] {reference, id, size, registry_id, state}. POST /registry/host-images/import → data.task_id. GET 无参数，关闭时返回空列表。reference 为带标签的名称，id 为宿主机 SHA256，size 为字节数，registry_id 为仓库配置摘要或 null。new 未入库，updated 内容不同，current 相同，protected 无法比较。仅前两种可导入。POST 原样提交 reference、id、registry_id（新标签可省略），按 ID 复制，不修改宿主机。20801 请刷新并重新选择，20806 检查 Docker。任务限时一小时，不自动重试，进度见 GET /tasks/{id}。",
    "接口",
    "参数",
];

const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/health", ""),
    ("GET", "/registry/info", ""),
    ("GET", "/registry/mirrors", ""),
    ("GET", "/network/addresses", ""),
    ("GET", "/registry/host-images", ""),
    ("POST", "/registry/host-images/import", "reference, id, registry_id?"),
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
        r#"<section class="panel registry-api-docs" aria-labelledby="registry-api-title"><h2 id="registry-api-title">{}</h2><p><code>/api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime</code></p>"#,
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
        assert!(html.contains("/api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime"));
        assert_eq!(html.matches("<tr>").count(), 26);
        assert!(html.contains("/tasks/{id}/cancel"));
        assert!(html.contains("timeout_minutes?, retry_times?"));
    }
}
