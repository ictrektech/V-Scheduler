export const setupMessages={
 SCHEDULER_DATABASE_RECOVERY_REQUIRED:'已配置的调度数据库或账号不存在或无法使用。请管理员恢复数据库或修正连接配置。',
 PGV_SETUP_UNAVAILABLE:'数据库初始化失败。请在诊断日志中按请求 ID 核对具体错误，处理后重试。',
 VOS_SETUP_UNAVAILABLE:"暂时无法从 VOS 确认 PGV 状态，应用会自动重试。",
 PGV_NOT_READY:"PGV 尚未安装或启动完成，应用会自动重试。",
 PGV_DATABASE_UNREACHABLE:"暂时连不上 PGV 数据库。应用会自动重试，请检查 PGV 服务和应用网络。",
 PGV_SETUP_IN_PROGRESS:"数据库正在配置，应用会自动检查进度。",
 PGV_MAINTENANCE_DATABASE_MISSING:"PGV 中找不到初始化使用的维护数据库。请由管理员核对 PGV 的数据库配置。",
 PGV_SETUP_PERMISSION_DENIED:"PGV 账号没有初始化所需权限。请由管理员核对 PGV 凭据。",
 PGV_EXISTING_DATABASE:"PGV 中已有 V-Scheduler 数据库，但当前应用缺少原来的连接配置。优先恢复原应用存储。没有备份时，可以恢复对旧数据库的访问。",
 PGV_EXISTING_DATABASE_IN_USE:"旧数据库仍有旧账号连接。请先停用旧 V-Scheduler 实例，再重试恢复。",
 TEMPORARILY_UNAVAILABLE:"V-Scheduler 正在启动，会自动重试。",

 PGV_CREDENTIAL_REQUIRED:'需要交接 PGV 的数据库凭据，请联系安装管理员。',
 VOS_ADMIN_REQUIRED:'需要使用 VOS 管理员账号完成初始化。',
}
export const errors={UNAUTHENTICATED:'未授权或令牌无效',FORBIDDEN:'权限不足',STATE_CONFLICT:'任务或资源状态不允许此操作',RETRY_NOT_ALLOWED:'任务或资源状态不允许此操作',TASK_NOT_STOPPED:'任务或资源状态不允许此操作',TEMPORARILY_UNAVAILABLE:'调度器暂不可用',WAIT_RESOURCE:'资源忙，请稍后重试',WAIT_MEMORY_HEADROOM:'可用内存不足，请卸载空闲模型或选择更小的模型配置',WAIT_RESOURCE_OR_NODE:'资源忙，请稍后重试',WAIT_STOP_CONFIRMATION:'等待停止确认'}
