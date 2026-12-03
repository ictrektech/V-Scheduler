//! 节点管理 HTTP handlers

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State},
};
use serde::{Deserialize, Serialize};

use crate::deployments;
use crate::error::{ModelinferError, ResultBody};
use crate::monitor::store as monitor_store;
use crate::nodes::{self, NodeCreate, NodeFilter, NodeSort, NodeStats, NodeUpdate, NodeView};
use crate::paging::{DEFAULT_PAGE_SIZE, PageMeta, PageQuery, paginate};
use crate::state::AppState;

#[derive(Serialize)]
pub struct ListVo {
    /// 当前页节点
    data: Vec<NodeView>,
    /// 分页元数据（`total` 为**筛选后**条数）
    #[serde(flatten)]
    page: PageMeta,
    /// 未筛选统计（页头统计条）
    stats: NodeStats,
    primary_host_access: bool,
    primary_node_id: Option<String>,
}

/// `GET /api/nodes` 查询参数（分页 + 筛选 + 排序）
#[derive(Debug, Default, Deserialize)]
pub struct NodesQuery {
    #[serde(default)]
    page_num: Option<u64>,
    #[serde(default)]
    page_size: Option<u64>,
    /// 关键词（名称 / 主机 / 主机名，大小写不敏感）
    #[serde(default)]
    keyword: Option<String>,
    /// 状态（`all` 表示不限）
    #[serde(default)]
    status: Option<String>,
    /// 排序：`name` / `recent`
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    include_primary: bool,
}

/// `GET /api/nodes`
///
/// 支持服务端分页与搜索 / 筛选 / 排序；`total` 为筛选后条数，`stats` 为未筛选统计。
pub async fn list(
    State(state): State<Arc<AppState>>,
    Query(q): Query<NodesQuery>,
) -> Result<Json<ResultBody<ListVo>>, ModelinferError> {
    let mut all = nodes::list_nodes(&state.db).await?;
    let occupied = deployments::occupied_nodes(&state.db, "").await?;
    nodes::apply_occupancy(&mut all, &occupied);
    let monitors = monitor_store::summaries(&state.db).await.unwrap_or_default();
    nodes::apply_monitor(&mut all, &monitors);
    let primary_host_access = crate::ssh::local_host_access_enabled()
        || std::env::var_os("SCHEDULER_MODELINFER_HOST_ACCESS").is_none();
    Ok(Json(ResultBody::ok(node_page(all, q, primary_host_access), state.version)))
}

fn node_page(mut nodes: Vec<NodeView>, q: NodesQuery, primary_host_access: bool) -> ListVo {
    let primary_node_id = nodes.iter().find(|node| node.access_mode == "local").map(|node| node.id.clone());
    if q.include_primary && primary_node_id.is_none() {
        nodes.push(NodeView {
            id: nodes::PRIMARY_MONITOR_ROW.into(),
            name: "Primary node (this host)".into(),
            access_mode: "local".into(),
            status: "unavailable".into(),
            ..Default::default()
        });
    }
    let stats = nodes::node_stats(&nodes);
    let mut filtered = nodes::filter_nodes(
        nodes,
        &NodeFilter {
            keyword: q.keyword.unwrap_or_default(),
            status: q.status.unwrap_or_else(|| "all".into()),
            sort: NodeSort::parse(q.sort.as_deref().unwrap_or("name")),
        },
    );
    if q.include_primary {
        let primary_id = primary_node_id.as_deref().unwrap_or(nodes::PRIMARY_MONITOR_ROW);
        if let Some(index) = filtered.iter().position(|node| node.id == primary_id) {
            filtered[..=index].rotate_right(1);
        }
    }
    let params = PageQuery { page_num: q.page_num, page_size: q.page_size }.resolve(DEFAULT_PAGE_SIZE);
    let (data, page) = paginate(filtered, params);
    ListVo { data, page, stats, primary_host_access, primary_node_id }
}

/// `POST /api/nodes`
pub async fn create(
    State(state): State<Arc<AppState>>,
    Json(req): Json<NodeCreate>,
) -> Result<Json<ResultBody<NodeView>>, ModelinferError> {
    let node = nodes::create_node(&state.db, state.ssh.as_ref(), req).await?;
    // best-effort 触发节点监控部署（失败不影响创建结果）
    crate::handlers::monitor::trigger_deploy(&state, &node.id).await;
    Ok(Json(ResultBody::ok(node, state.version)))
}

/// `GET /api/nodes/{id}`
pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<ResultBody<NodeView>>, ModelinferError> {
    let node = nodes::get_node(&state.db, &id).await?;
    let mut view = NodeView::from(node);
    let occupied = deployments::occupied_nodes(&state.db, "").await?;
    nodes::apply_occupancy(std::slice::from_mut(&mut view), &occupied);
    let monitors = monitor_store::summaries(&state.db).await.unwrap_or_default();
    nodes::apply_monitor(std::slice::from_mut(&mut view), &monitors);
    Ok(Json(ResultBody::ok(view, state.version)))
}

/// `PUT /api/nodes/{id}`
pub async fn update(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<NodeUpdate>,
) -> Result<Json<ResultBody<NodeView>>, ModelinferError> {
    let node = nodes::update_node(&state.db, state.ssh.as_ref(), &id, req).await?;
    Ok(Json(ResultBody::ok(node, state.version)))
}

/// `DELETE /api/nodes/{id}`
///
/// 引用完整性：节点被**任一**运行配置引用时拒绝删除（`20712`），避免产生悬挂节点引用
/// （见 `openspec/changes/modelinfer-dangling-node-reference/`）。
pub async fn delete(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<ResultBody<serde_json::Value>>, ModelinferError> {
    let node = nodes::get_node(&state.db, &id).await?;
    // 引用检查必须在存在性校验之后：不存在的节点仍返回 20702（幂等语义）
    let refs = deployments::deployments_referencing_node(&state.db, &id).await?;
    if !refs.is_empty() {
        let names: Vec<&str> = refs.iter().take(3).map(|(_, name)| name.as_str()).collect();
        let suffix = if refs.len() > 3 {
            format!(" 等 {} 个", refs.len())
        } else {
            String::new()
        };
        return Err(ModelinferError::new(
            crate::error::codes::NODE_IN_USE,
            format!("节点被运行配置引用，禁止删除: {}{suffix}", names.join("、")),
        ));
    }
    // 删除前 best-effort 清理监控资源（consul 注销 + 停止容器）；失败由 reconcile 兜底
    crate::handlers::monitor::cleanup_on_delete(&state, &node).await;
    nodes::delete_node(&state.db, &id).await?;
    Ok(Json(ResultBody::ok(serde_json::json!({ "deleted": id }), state.version)))
}

/// `POST /api/nodes/{id}/test`
pub async fn test(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<ResultBody<NodeView>>, ModelinferError> {
    let node = nodes::test_node(&state.db, state.ssh.as_ref(), &id).await?;
    Ok(Json(ResultBody::ok(node, state.version)))
}

/// `POST /api/nodes/{id}/power`：下发单节点关机 / 重启指令
///
/// 仅表示指令已下发；不等待节点完成断电 / 重启。节点被活跃运行配置占用时默认拒绝，
/// 需显式 `force=true` 才能执行。
pub async fn power(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<nodes::NodePowerReq>,
) -> Result<Json<ResultBody<nodes::NodePowerResult>>, ModelinferError> {
    let result = nodes::power_node(&state.db, state.ssh.as_ref(), &id, req).await?;
    Ok(Json(ResultBody::ok(result, state.version)))
}

/// `GET /api/nodes/local-info`：经 nsenter 扫描当前宿主机（不落库）
pub async fn local_info(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ResultBody<nodes::LocalNodeInfo>>, ModelinferError> {
    let preferred = state
        .platform
        .device_info()
        .await
        .map(|d| d.ip_addr)
        .unwrap_or_default();
    let info = nodes::probe_local(state.ssh.as_ref(), &preferred).await?;
    Ok(Json(ResultBody::ok(info, state.version)))
}

/// `POST /api/nodes/probe`：连接目标设备并扫描硬件（不落库）
pub async fn probe(
    State(state): State<Arc<AppState>>,
    Json(req): Json<nodes::NodeProbeReq>,
) -> Result<Json<ResultBody<nodes::scan::NodeScanResult>>, ModelinferError> {
    let scan = nodes::probe_node(state.ssh.as_ref(), &req).await?;
    Ok(Json(ResultBody::ok(scan, state.version)))
}

/// `POST /api/nodes/{id}/rescan`：重新扫描并更新硬件字段
pub async fn rescan(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<ResultBody<NodeView>>, ModelinferError> {
    let node = nodes::rescan_node(&state.db, state.ssh.as_ref(), &id).await?;
    Ok(Json(ResultBody::ok(node, state.version)))
}

#[cfg(test)]
mod primary_monitor_tests {
    use super::*;

    fn remote() -> NodeView {
        NodeView {
            id: "remote".into(),
            name: "Remote".into(),
            status: "online".into(),
            ..Default::default()
        }
    }

    #[test]
    fn monitor_counts_and_paginates_the_unregistered_primary() {
        for (page_num, expected) in [(1, nodes::PRIMARY_MONITOR_ROW), (2, "remote")] {
            let result = node_page(vec![remote()], NodesQuery {
                page_num: Some(page_num),
                page_size: Some(1),
                include_primary: true,
                ..Default::default()
            }, false);
            assert_eq!(result.page.total, 2);
            assert_eq!(result.stats.total, 2);
            assert_eq!(result.stats.online, 1);
            assert_eq!(result.data[0].id, expected);
            assert_eq!(result.primary_node_id, None);
        }
        let result = node_page(vec![remote()], NodesQuery {
            keyword: Some("主节点".into()),
            status: Some("unavailable".into()),
            include_primary: true,
            ..Default::default()
        }, false);
        assert_eq!(result.page.total, 1);
        assert_eq!(result.data[0].id, nodes::PRIMARY_MONITOR_ROW);
    }

    #[test]
    fn monitor_reuses_the_registered_primary_and_default_list_keeps_registered_nodes_only() {
        let registered = NodeView {
            id: "registered-primary".into(),
            name: "Z Primary".into(),
            access_mode: "local".into(),
            status: "online".into(),
            ..Default::default()
        };
        let result = node_page(vec![remote(), registered], NodesQuery {
            include_primary: true,
            ..Default::default()
        }, true);
        assert_eq!(result.stats.total, 2);
        assert_eq!(result.data[0].id, "registered-primary");
        assert_eq!(result.primary_node_id.as_deref(), Some("registered-primary"));
        let result = node_page(vec![remote()], NodesQuery::default(), false);
        assert_eq!(result.page.total, 1);
        assert_eq!(result.data[0].id, "remote");
    }
}
