-- 传统 CV 任务：对外状态事件、任务健康、离线分片任务组与节点并发通道
-- 状态事件是事实记录，不是执行权来源；不参与预约释放与抢占判定。

CREATE TABLE vrs_status_events (
 id BIGSERIAL PRIMARY KEY,
 event_id TEXT NOT NULL UNIQUE,
 app TEXT NOT NULL,
 algorithm_id TEXT NOT NULL DEFAULT '',
 business_task_id TEXT NOT NULL DEFAULT '',
 task TEXT REFERENCES vrs_tasks(id),
 state TEXT NOT NULL CHECK (state IN ('PENDING','RUNNING','SUCCESS','FAILED')),
 progress JSONB NOT NULL DEFAULT '{}',
 stage TEXT NOT NULL DEFAULT '',
 message TEXT NOT NULL DEFAULT '',
 extensions JSONB NOT NULL DEFAULT '{}',
 sequence BIGINT,
 timestamp_ms BIGINT,
 source TEXT NOT NULL DEFAULT 'app',
 node_id TEXT,
 attempt TEXT,
 fence BIGINT,
 perception_level TEXT NOT NULL DEFAULT 'L1' CHECK (perception_level IN ('L0','L1','L2','L3')),
 version BIGINT NOT NULL DEFAULT 1,
 created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX vrs_status_event_task ON vrs_status_events(task, version DESC);
CREATE INDEX vrs_status_event_app ON vrs_status_events(app, created_at DESC);
CREATE INDEX vrs_status_event_algorithm ON vrs_status_events(app, algorithm_id, created_at DESC);
CREATE INDEX vrs_status_event_business ON vrs_status_events(app, business_task_id, created_at DESC);

-- 运行健康与任务生命周期分开展示：任务可以仍在运行，但输入已经中断。
-- 观察模式的应用还没有调度任务，健康记录以应用与业务任务 ID 归属。
CREATE TABLE vrs_task_health (
 id BIGSERIAL PRIMARY KEY,
 task TEXT REFERENCES vrs_tasks(id),
 app TEXT NOT NULL,
 business_task_id TEXT NOT NULL,
 health TEXT NOT NULL CHECK (health IN ('HEALTHY','DEGRADED','STALLED','INPUT_LOST','WORKER_LOST','NODE_LOST','UNKNOWN','PAUSED')),
 reason TEXT NOT NULL DEFAULT '',
 metrics JSONB NOT NULL DEFAULT '{}',
 observed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
 UNIQUE(app, business_task_id)
);

-- 离线分片：一个业务批次展开为多个可独立调度的子任务，父批次只做聚合视图。
CREATE TABLE vrs_task_groups (
 id TEXT PRIMARY KEY,
 app TEXT NOT NULL,
 algorithm_id TEXT NOT NULL DEFAULT '',
 business_task_id TEXT NOT NULL DEFAULT '',
 shard_count BIGINT NOT NULL CHECK (shard_count > 0),
 created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
 UNIQUE(app, algorithm_id, business_task_id)
);

ALTER TABLE vrs_tasks ADD COLUMN group_id TEXT REFERENCES vrs_task_groups(id);
ALTER TABLE vrs_tasks ADD COLUMN shard_index BIGINT;
ALTER TABLE vrs_tasks ADD COLUMN algorithm_id TEXT NOT NULL DEFAULT '';
ALTER TABLE vrs_tasks ADD COLUMN business_task_id TEXT NOT NULL DEFAULT '';
CREATE INDEX vrs_task_group ON vrs_tasks(group_id, shard_index);
CREATE INDEX vrs_task_business ON vrs_tasks(app, business_task_id);

-- 节点并发通道：默认单通道，只有显式配置的节点才允许并行执行多条命令。
ALTER TABLE vrs_nodes ADD COLUMN execution_lanes BIGINT NOT NULL DEFAULT 1 CHECK (execution_lanes BETWEEN 1 AND 32);

-- Keep the accepted observation distinct from the append-only audit trail.
ALTER TABLE vrs_task_health ADD COLUMN event_id BIGINT NOT NULL REFERENCES vrs_status_events(id),
 ADD COLUMN heartbeat_seconds BIGINT NOT NULL DEFAULT 30;
CREATE INDEX vrs_health_cursor ON vrs_task_health(app,event_id);
CREATE INDEX vrs_event_version ON vrs_status_events(app,business_task_id,version DESC);
CREATE VIEW vrs_current_observations AS
 SELECT e.*, h.observed_at,
 CASE WHEN e.state <> 'RUNNING' THEN h.health
      WHEN e.node_id IS NOT NULL AND (n.heartbeat IS NULL OR n.heartbeat <= now()-interval '12 seconds') THEN 'NODE_LOST'
      WHEN h.observed_at <= now()-interval '1 second' * (3*h.heartbeat_seconds)
       OR EXISTS (SELECT 1 FROM vrs_reservations r WHERE r.task=e.task AND r.attempt=e.attempt
                  AND r.state IN ('held','active','suspect') AND r.lease_until<=now()) THEN 'WORKER_LOST'
      ELSE h.health END AS live_health, h.reason AS last_reason
 FROM vrs_task_health h JOIN vrs_status_events e ON e.id=h.event_id
 LEFT JOIN vrs_nodes n ON n.id=e.node_id;
ALTER TABLE vrs_task_groups ADD COLUMN request_hash TEXT NOT NULL, ADD COLUMN idem TEXT NOT NULL, ADD UNIQUE(app,idem);
CREATE UNIQUE INDEX vrs_group_business ON vrs_tasks(group_id,business_task_id) WHERE group_id IS NOT NULL;
CREATE VIEW vrs_ready_tasks AS SELECT t.* FROM vrs_tasks t
 WHERE t.status='queued' AND (t.group_id IS NULL OR NOT EXISTS (
    SELECT 1 FROM jsonb_array_elements_text(t.body->'_depends_on') d(name)
    WHERE NOT EXISTS (SELECT 1 FROM vrs_tasks p WHERE p.group_id=t.group_id
        AND p.business_task_id=d.name AND p.status='succeeded')
 ));
