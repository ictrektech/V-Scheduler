use crate::escape_markup;
use serde_json::{Value, json};
use std::fmt::Write;

const LABELS: &[&str] = &[
    "镜像仓库 API",
    "镜像仓库 → 来源节点镜像 → 导入，打开「任务」查看阶段、镜像层计数和导入进程读写量。「查看日志」显示工具输出。总量未知时显示活动条，进程读写量包含临时文件和重复读写，不能当作镜像大小或完成比例。",
    "VOS 管理员使用 Authorization: Bearer <VOS_TOKEN>。在 /api/com.ictrek.v-scheduler/scheduler/api/v1/image-hub/runtime 下调用 GET /tasks 或 GET /tasks/{id}。用导入返回的 task_id 替换 {id}。data.tasks[] 或 data 中的 progress_detail 包含 phase、layers_done 和 percent（0–100，未知为 null）。process_read_bytes 与 process_write_bytes 为当前导入进程的累计读写字节数，重试重新计数，无法采样或旧任务为 null。",

    "使用 VOS 管理员 Bearer Token。镜像管理返回 code、category、data、msg 和 version，code 为 0 表示成功。",
    "拉取、同步、归档导入和回收返回 task_id，可查询任务进度。归档导入使用 multipart/form-data，其他写入请求使用 JSON。",
    "镜像仓库 → 访问指南。填写镜像名和标签。仓库仅监听本机时在其他节点执行默认 SSH 隧道命令，需能登录主节点并允许 TCP 转发。用户名不同可先运行 export IH_SSH_TARGET=user@host。主机本地执行请切换到「主节点本机」。image-hub.sh list 列出当前 Docker 镜像。",
    "在「推理部署 → 部署列表」启动时，若返回 20751，按「启动所需资源」中列出的来源和模型 ID 打开权重管理下载权重，按完整镜像名和标签打开镜像仓库拉取或导入镜像。只显示缺失项对应的入口。任务完成后返回部署列表，点击「重试启动」。启动 API 和权限不变。启动内置推理时，V-Scheduler 检查各节点的 Docker 镜像。对于缺失的镜像，先在「镜像仓库」拉取或导入对应标签，再启动部署。V-Scheduler 会通过节点管理中已登记的连接，将仓库中已有的镜像导入目标 Docker。",
    "控制端访问镜像仓库，目标节点使用已登记的 SSH 或本机连接接收镜像，仓库可保持回环监听。遇到 20730 时检查控制端的镜像仓库，遇到 20729 时在部署进度中检查目标节点连接、Docker 权限及可用磁盘空间。部署 API 路径和请求格式保持不变。",
    "镜像仓库 → 来源节点镜像。选择主节点或在「推理部署 → 节点监控」登记的 SSH 节点，搜索镜像名，点击「导入」。同名标签内容不同需确认「更新导入」，已同步和无法比较的标签不可覆盖。主节点本机需开启宿主机访问与 host PID 模式。远程导入需内置推理服务、SSH 和 Docker 管理权限。主节点暂存一份归档，任务结束自动清理。",
    "VOS 管理员 GET /registry/image-sources 无参数，data 为 SSH 节点数组，id、name、host、status 均为字符串。GET /registry/host-images 可选查询参数 node_id（26 位节点 ID，省略为本机）。data.enabled 为布尔值，items 为数组。POST /registry/host-images/import 传 JSON，原样提交 reference（标签全名）、id（sha256 镜像 ID）、registry_id（仓库配置摘要，新标签省略或 null）和同一个 node_id（本机省略）。size 为字节数。state 为 new、updated、current 或 protected，仅前两种允许导入。返回 data.task_id。GET /tasks/{id} 查看进度，POST /tasks/{id}/cancel 停止。远程导入无总时限，SSH 连续 300 秒无输出中止，不自动重试。HTTP 200 时检查 code，0 成功，20801 刷新列表重选，20806 检查 SSH、sudo、Docker 和主节点磁盘。",
    "接口",
    "参数",
];

const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/health", ""),
    ("GET", "/registry/info", ""),
    ("GET", "/registry/mirrors", ""),
    ("GET", "/network/addresses", ""),
    ("GET", "/registry/image-sources", ""),
    ("GET", "/registry/host-images", "node_id?"),
    ("POST", "/registry/host-images/import", "reference, id, registry_id?, node_id?"),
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
        assert_eq!(html.matches("<tr>").count(), 27);
        assert!(html.contains("/tasks/{id}/cancel"));
        assert!(html.contains("timeout_minutes?, retry_times?"));
    }
}
