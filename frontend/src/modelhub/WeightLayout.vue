<script setup lang="ts">
defineProps<{ t: (text: string) => string }>()
const emit = defineEmits<{ weightDocs: [] }>()
const paths = [
  { name: 'Hugging Face', id: 'hf://org/repo', path: 'export/hf/org/repo/current/<file>' },
  { name: 'ModelScope', id: 'ms://org/repo', path: 'export/ms/org/repo/current/<file>' },
  { name: 'Ollama', id: 'ollama://model:tag', path: 'ollama/models/manifests/<registry>/<namespace>/<model>/<tag>\nollama/models/blobs/<digest>' },
]
</script>

<template>
  <section class="panel weight-layout">
    <h2>{{t('权重目录约定')}}</h2>
    <p>{{t('主节点和分节点使用同样的目录结构。Model Hub 容器的根目录为 /data，应用后端的挂载根目录为 /modelhub-shared。宿主机目录由部署选择。')}}</p>
    <dl>
      <div v-for="source in paths" :key="source.id">
        <dt>{{source.name}} <code>{{source.id}}</code></dt>
        <dd><code>{{source.path}}</code></dd>
      </div>
    </dl>
    <p>{{t('HF 和 ModelScope 的 current 指向 snapshots/<revision>。需要固定某一版本时，使用校验过的快照路径。Ollama 保留原生 manifests 和 blobs。目标下载与 SSH 复制发布后使用相同的分类路径。')}}</p>

    <h3>{{t('应用怎样挂载和读取')}}</h3>
    <ol>
      <li>{{t('在「节点管理 → SSH 算力节点」选择「复用目标节点 Model Hub（无需 NFS）」。先准备目标权重，再启动或停启应用后端。')}}</li>
      <li>{{t('应用用服务令牌查询部署的 Model Hub 状态。weight_transport=local 表示目标权重已只读挂载，nfs 表示主节点共享，ssh 或 copy 表示使用部署私有副本。')}} <code>GET /backend-deployments/{id}/model-hub</code></li>
      <li>{{t('支持本地权重清单的 worker 可按模型 ID 生成清单。提交并校验后再登记模型。共享不可用时，私有副本保存在部署卷中。')}}<br><code>GET /backend-deployments/{id}/model-hub/models/{model_id}/manifest</code><br><code>/data/weight-transfers/&lt;transfer_id&gt;/&lt;file_id&gt;/&lt;basename&gt;</code></li>
    </ol>

    <h3>{{t('分节点准备与续传')}}</h3>
    <p>{{t('目标下载、SSH 复制和 NFS 共用准备任务。失败后在「分节点 Ollama」点「续传权重」。目标下载保留下载器的暂存数据，SSH 复制从目标机确认的偏移继续，NFS 重新校验共享文件。')}}</p>
    <p><code>POST /ollama-nodes/{id}/transfers</code><br><code>POST /ollama-nodes/{id}/transfers/{job_id}/retry</code></p>
    <button class="quiet" type="button" @click="emit('weightDocs')">{{t('跨节点模型权重传输')}}</button>
  </section>
</template>

<style scoped>
.weight-layout{ padding: 1.25rem; }
.weight-layout h2{ margin-top: 0; }
.weight-layout dl{ margin: 1rem 0; border: 1px solid #d6e0eb; border-radius: 8px; }
.weight-layout dl > div{ display: grid; grid-template-columns: minmax(10rem,1fr) 3fr; gap: .5rem 1rem; padding: .75rem 1rem; }
.weight-layout dl > div + div{ border-top: 1px solid #d6e0eb; }
.weight-layout dt{ font-weight: 600; }
.weight-layout dt code{ display: block; font-weight: 400; }
.weight-layout dd{ margin: 0; }
.weight-layout code{ overflow-wrap: anywhere; white-space: pre-wrap; }
.weight-layout li + li{ margin-top: .5rem; }
@media(max-width:600px){ .weight-layout dl > div{ grid-template-columns: 1fr; } }
</style>
