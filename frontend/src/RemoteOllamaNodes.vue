<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { isSessionError } from './diagnostics.js'

type Target = { access_mode?: string; id: string; name: string; profile?: string; app_model_hub_nfs?: boolean }
type Group = {
  node_id: string; name: string; profile: string; state: string
  placement: 'managed' | 'existing' | null; nfs_available: boolean
  last_error: string | null; can_delete_weights: boolean
  deployment_progress?: { phase: string; images_ready: number; images_total: number; image_step?: string; bytes_processed?: number; bytes_total?: number }
  roles: { role: string; port: number | null; model_prefix: string; endpoint: string }[]
}
type Model = { model_id: string; source: 'hf' | 'ms' | 'ollama'; status: string; weight_transport?: 'ssh' | 'nfs'; shared_read_only?: boolean }
type Job = { id?: string; task_id?: string; model_id: string; state?: string; phase?: string; method?: string; bytes_total?: number; bytes_received?: number; progress?: number; error?: string; error_msg?: string }
type Runtime = { id: string; gateway_reachable?: boolean; models?: { name?: string; model?: string; running?: boolean }[]; running_models?: { name?: string; model?: string }[]; error?: string }
const props=defineProps<{ request: (path: string, body?: unknown, method?: string) => Promise<any>; t: (text: string)=>string; modelHubTarget?: {id:string;name:string} }>()
const emit=defineEmits<{ models: []; api: []; returnToNode: [] }>()
const targets=ref<Target[]>([])
const groups=ref<Group[]>([])
const weightModels=ref<Model[]>([])
const localJobs=ref<Job[]>([])
const remoteJobs=ref<Job[]>([])
const detailErrors=ref<string[]>([])
const downloadKey=(id:string)=>id.startsWith('ollama://')&&!id.split('/').at(-1)?.includes(':')?id+':latest':id
const jobs=computed(()=>{
  const managed=new Set(localJobs.value.filter(job=>job.method==='download').map(job=>downloadKey(job.model_id)))
  return [...localJobs.value,...remoteJobs.value.filter(job=>!managed.has(downloadKey(job.model_id)))]
})
const runtimes=ref<Runtime[]>([])
const target=ref(props.modelHubTarget?.id || '')
const chosen=ref('')
const source=ref<Model['source']>('ollama')
const transport=ref<'download'|'ssh'>('download')
const modelID=ref('')
const role=ref('qa')
const busy=ref(false)
const applyingNode=ref('')
const loaded=ref(false)
const detailsLoaded=ref(false)
const message=ref('')
const failure=ref('')
const removal=ref<HTMLDialogElement>()
const removeWeights=ref(false)
let poll: ReturnType<typeof setInterval> | undefined
let requestRevision=0
let refreshing=false
const group=computed(()=>groups.value.find(item=>item.node_id===chosen.value))
const ready=computed(()=>group.value?.state==='ready' && !group.value.last_error)
const selectedTarget=computed(()=>targets.value.find(item=>item.id===target.value))
const existing=computed(()=>group.value?.placement==='existing')
const savedNfs=computed(()=>targets.value.find(item=>item.id===chosen.value)?.app_model_hub_nfs===true)
const nfsView=computed(()=>savedNfs.value||group.value?.nfs_available===true)
const mountChangePending=computed(()=>ready.value&&!!group.value&&savedNfs.value!==group.value.nfs_available)
const displayedWeights=computed(()=>nfsView.value?weightModels.value.filter(model=>model.shared_read_only):weightModels.value)
const currentTargetGroup=computed(()=>groups.value.find(item=>item.node_id===target.value))
const originalTargetGroup=computed(()=>groups.value.find(item=>item.node_id===props.modelHubTarget?.id))
const deploymentErrors:Record<string,string>={'OLLAMA_NODE_TARGET_IS_LOCAL': '目标是当前主节点，请选择其他节点部署。', 'OLLAMA_NODE_PROFILE_MISMATCH': '所选 Profile 与实际硬件不匹配，请检查 SSH 节点设置。', 'OLLAMA_NODE_IDENTITY_CHECK_FAILED': '无法确认目标节点身份，请检查 SSH 连接后重试。', 'OLLAMA_NODE_START_FAILED': '后端容器启动失败，请检查目标运行环境和硬件 Profile。'}
const canDeploy=(item?: Group)=>!item||(
  (item.state==='failed'||(item.state==='ready'&&!!item.last_error))&&
  !['OLLAMA_NODE_TARGET_IS_LOCAL','OLLAMA_NODE_PROFILE_MISMATCH'].includes(item.last_error||'')
)
const base=(id=chosen.value)=>'ollama-nodes/'+encodeURIComponent(id)
const profiles=['amd-cpu','amd-cuda','arm-cpu','arm-cuda','jetson-orin','jetson-thor','dgx-spark']
const roleNames:Record<string,string>={qa:'对话',embedding:'向量',rerank:'重排序'}
const stateText:Record<string,string>={pending:'准备中',ready:'就绪',failed:'失败',removing:'撤销中',remove_failed:'撤销失败',queued:'排队中',running:'运行中',succeeded:'已完成',PENDING:'排队中',DOWNLOADING:'下载中',VERIFYING:'校验中',READY:'已完成',FAILED:'失败'}
const label=(value?:string)=>props.t(stateText[value||'']||value||'')
const groupLabel=(item:Group)=>item.state==='pending'?deploymentLabel(item):
  item.state==='ready'&&item.last_error?props.t('不可用'):label(item.state)
const deployPhase:Record<string,string>={queued:'等待部署',checking:'检查目标节点',waiting_image:'等待镜像准备',scheduler_image:'正在准备后端镜像',ollama_image:'正在准备后端镜像',starting:'启动分节点容器',verifying:'核验容器状态'}
const imageStep:Record<string,string>={pulling:'目标节点拉取镜像',staging:'主节点准备镜像包',sending:'经 SSH 发送镜像包',importing:'等待目标节点导入镜像'}
const jobMethod:Record<string,string>={download:'目标节点下载',ssh:'SSH 传输',nfs:'NFS 权重校验'}
const activeJob=(job:Job)=>!['succeeded','failed','READY','FAILED','CANCELLED'].includes(job.phase||job.state||'')
const deploymentLabel=(item:Group)=>props.t(deployPhase[item.deployment_progress?.phase||'']||'等待部署')
const formatMiB=(size:number)=>Math.round(size/1048576)+' MiB'
const errorText=(error:unknown)=>{
  if(isSessionError(error))return ''
  const code=(error as {code?:string} | null)?.code
  return props.t(code==='OLLAMA_NODE_MODE_CONFLICT'?'请先撤销当前部署，再切换部署方式。':code==='OLLAMA_NODE_MODEL_OPERATION_FAILED'?'节点未能完成模型操作，请查看该节点的权重或运行状态后重试。':error instanceof Error?error.message:String(error))
}
async function refresh(showErrors=false) {
  const revision=++requestRevision
  refreshing=true
  try {
    const inventory=loaded.value?null:await props.request('managed-nodes')
    const data=await props.request('ollama-nodes')
    if(revision!==requestRevision)return
    if(inventory)targets.value=(inventory.items||[]).filter((item:Target)=>item.access_mode!=='local'&&profiles.includes(item.profile||''))
    groups.value=data.items||[]
    if(chosen.value!==applyingNode.value&&!groups.value.some(item=>item.node_id===chosen.value))chosen.value=''
    if(!target.value && targets.value.length)target.value=targets.value[0].id
    loaded.value=true
    if(!ready.value){return}
    const scope=chosen.value
    const path=base(scope)
    const [weights,downloads,transfers,runtime]=await Promise.allSettled([
      !nfsView.value||group.value?.nfs_available?props.request(path+'/models?status=all'):Promise.resolve([]),
      nfsView.value?Promise.resolve([]):props.request(path+'/downloads'),
      nfsView.value?Promise.resolve({items:[]}):props.request(path+'/transfers'),
      props.request(path+'/runtime'),
    ])
    if(revision!==requestRevision||scope!==chosen.value)return
    if(weights.status==='fulfilled')weightModels.value=weights.value
    if(downloads.status==='fulfilled')remoteJobs.value=downloads.value
    if(transfers.status==='fulfilled')localJobs.value=transfers.value.items||[]
    if(runtime.status==='fulfilled')runtimes.value=runtime.value.runtimes||[]
    const sections: [PromiseSettledResult<unknown>, string][] = [
      [weights,'节点权重暂时无法读取。'],
      [downloads,'节点下载任务暂时无法读取。'],
      [transfers,'权重传输任务暂时无法读取。'],
      [runtime,'节点推理运行状态暂时无法读取。'],
    ]
    detailErrors.value=sections.filter(([result])=>result.status==='rejected'&&!isSessionError(result.reason)).map(([,text])=>text)
    detailsLoaded.value=true
  }catch(error){if(showErrors&&revision===requestRevision)failure.value=errorText(error)}
  finally{if(revision===requestRevision)refreshing=false}
}
async function action(work:()=>Promise<void>, finished:string) {
  if(busy.value)return
  busy.value=true;failure.value='';message.value=''
  try {await work();message.value=props.t(finished);await refresh(true)}
  catch(error){failure.value=errorText(error)}
  finally{busy.value=false}
}
function deploy(mode: NonNullable<Group['placement']>, id=target.value){
  if(!id)return
  void action(async()=>{await props.request(base(id)+'?mode='+mode,{},'PUT');chosen.value=id},'部署已提交')
}
async function readBackend(id:string):Promise<Group|undefined> {
  const response=await props.request('ollama-nodes')
  return response.items.find((item:Group)=>item.node_id===id)
}
async function waitForBackend(id:string, removed:boolean) {
  for(let attempt=0;attempt<(removed?90:800);attempt++){
    const current=await readBackend(id)
    if(!current&&removed)return undefined
    if(current?.state==='remove_failed'||current?.state==='failed')throw new Error(current.last_error||'OLLAMA_NODE_UNAVAILABLE')
    if(current?.state==='ready'&&!current.last_error&&!removed)return current
    await new Promise(resolve=>window.setTimeout(resolve,5000))
  }
  throw new Error('OLLAMA_NODE_UNAVAILABLE')
}
function applyWeightMode(){
  const previous=group.value
  if(!previous||!mountChangePending.value)return
  const id=previous.node_id
  const path=base(id)
  const requestedNfs=savedNfs.value
  void action(async()=>{
    const [runtime,downloads,transfers]=await Promise.all([
      props.request(path+'/runtime'),props.request(path+'/downloads'),props.request(path+'/transfers'),
    ])
    if(runtime.runtimes.some((item:{active_slots?:number})=>(item.active_slots||0)>0)||
       downloads.some(activeJob)||transfers.items.some(activeJob)){
      throw new Error('节点仍有任务，请在任务结束后应用权重方式。')
    }
    let detached=false
    applyingNode.value=id
    try{
      await props.request(path+'?delete_weights=false',undefined,'DELETE')
      await waitForBackend(id,true)
      detached=true
      await props.request(path+'?mode=managed',{},'PUT')
      const current=await waitForBackend(id,false)
      if(current?.nfs_available!==requestedNfs)throw new Error('主节点 NFS 暂不可用。')
    }catch(reason){
      if(detached&&previous.placement==='existing'){
        const current=await readBackend(id)
        if(current?.state==='ready'&&!current.last_error&&current.nfs_available===requestedNfs)return
        if(current?.placement==='existing'&&current.state==='ready')throw reason
        if(current?.state==='ready'||current?.state==='failed'){
          await props.request(path+'?delete_weights=false',undefined,'DELETE')
          await waitForBackend(id,true)
        }
        if(!current||current.state==='ready'||current.state==='failed'){
          await props.request(path+'?mode=existing',{},'PUT')
          await waitForBackend(id,false)
        }
      }
      throw reason
    }finally{applyingNode.value=''}
  },'权重方式已应用')
}
function displayRemove(){
  removeWeights.value=false
  removal.value?.showModal()
}
function remove(){
  const path=base()
  const cleanup=removeWeights.value
  removal.value?.close()
  void action(async()=>{await props.request(path+'?delete_weights='+cleanup,undefined,'DELETE')},'撤销已提交')
}
function prepare(){
  const id=modelID.value.trim()
  if(!id)return
  const path=base()
  const body={source:source.value,model_id:id,method:transport.value}
  void action(async()=>{await props.request(path+'/transfers',body,'POST')},'权重准备已提交')
}
function retryPreparation(job: Job) {
  const path = base()
  const jobSource = job.model_id.split('://', 1)[0]
  void action(async()=>{
    if (job.id) await props.request(path+'/transfers/'+encodeURIComponent(job.id)+'/retry',{},'POST')
    else await props.request(path+'/transfers',{source:jobSource,model_id:job.model_id,method:'download'},'POST')
  },'权重准备已提交')
}
function update(model:Model){
  const path=base()
  void action(async()=>{
    if(model.weight_transport)await props.request(path+'/transfers',{source:model.source,model_id:model.model_id,method:model.weight_transport},'POST')
    else await props.request(path+'/models/update?model_id='+encodeURIComponent(model.model_id),{},'POST')
  },'权重更新已提交')
}
function deleteModel(model:Model){
  if(!confirm(props.t('删除该节点的模型权重')+' '+model.model_id+'?'))return
  void action(async()=>{await props.request(base()+'/models?model_id='+encodeURIComponent(model.model_id),undefined,'DELETE')},'权重已删除')
}
function modelAction(runtimeRole:string,model:string,verb:'start'|'stop'){
  void action(async()=>{
    const result=await props.request(base()+'/runtime/'+runtimeRole+'/'+verb,{model:model.replace(/^ollama:\/\//,''),...(verb==='start'?{keep_alive:'-1m'}:{})},'POST')
    if(!result.confirmed)throw new Error('节点暂未确认模型状态，请检查运行状态后重试。')
  },verb==='start'?'模型已启动':'模型已停止')
}
function progress(job:Job){
  if(job.bytes_total)return Math.min(100,Math.round((job.bytes_received||0)/job.bytes_total*100))+'%'
  if(typeof job.progress==='number')return Math.round(job.progress*100)+'%'
  return '—'
}
function reload(){loaded.value=false;void refresh(true)}
watch(chosen, () => {
  transport.value = 'download'
  source.value = 'ollama'
  modelID.value = ''
  role.value = 'qa'
  weightModels.value = []
  localJobs.value = []
  remoteJobs.value = []
  detailErrors.value = []
  runtimes.value = []
  detailsLoaded.value = false
  void refresh(true)
})
onMounted(()=>{void refresh(true);poll=setInterval(()=>{if(!busy.value&&!refreshing)void refresh()},6500)})
onUnmounted(()=>{requestRevision++;if(poll)clearInterval(poll)})
</script>

<template>
 <section class="panel ollama-nodes">
  <div class="toolbar">
   <h2>{{t('分节点后端')}}</h2>
   <button class="quiet" type="button" @click="reload">{{t('刷新')}}</button>
   <button class="quiet" type="button" @click="emit('api')">{{t('接入 API')}}</button>
   <button v-if="originalTargetGroup?.state==='ready'&&!originalTargetGroup.last_error" type="button" @click="emit('returnToNode')">{{t('返回节点设置')}}</button>
  </div>
  <form class="controls" @submit.prevent="deploy('managed')">
   <label>{{t('目标节点')}}<select v-model="target" required><option v-if="loaded&&modelHubTarget?.id===target&&!selectedTarget" :value="target" disabled>{{modelHubTarget.name}}</option><option v-for="item in targets" :key="item.id" :value="item.id">{{item.name}} · {{item.profile}}</option></select></label>
   <button type="submit" :disabled="!selectedTarget||busy||!canDeploy(currentTargetGroup)||currentTargetGroup?.placement==='existing'">{{t('部署分节点后端')}}</button>
  </form>
  <p class="notes">{{t('在目标节点运行独立后端，使用专用端口和权重卷。已部署的同一后端可直接继续使用。')}}</p>
  <p v-if="loaded&&modelHubTarget?.id===target&&!selectedTarget" class="notes" role="status">{{t('此 Profile 暂不支持部署。')}}</p>
  <p v-if="message" role="status">{{message}}</p>
  <p v-if="applyingNode" role="status">{{t('正在应用权重方式…')}}</p>
  <p v-if="failure" class="failure" role="alert">{{failure}}</p>
  <div v-if="groups.length" class="remote-node-list">
   <nav class="remote-node-tabs" :aria-label="t('分节点后端')">
    <button v-for="item in groups" :key="item.node_id" class="remote-node-toggle" type="button" :aria-expanded="chosen===item.node_id"
      :aria-controls="'node-backend-'+item.node_id" :disabled="busy"
      @click="chosen=chosen===item.node_id?'':item.node_id">
     <span class="remote-node-name"><strong>{{item.name}}</strong><small>{{item.profile}}</small></span>
     <span class="remote-node-status">
      <span>{{groupLabel(item)}}</span>
      <small v-if="item.placement">{{t(item.placement==='existing'?'旧版接入 · 目标主服务':'由本机部署')}}</small>
     </span>
     <span class="remote-node-chevron" aria-hidden="true">›</span>
    </button>
   </nav>
    <div v-if="group" :id="'node-backend-'+group.node_id" class="remote-node-details">
     <div class="toolbar remote-node-heading">
      <p v-if="mountChangePending" class="notes">{{t('权重方式待应用。')}}</p>
      <p v-else-if="group.nfs_available" class="notes">{{t('主节点 NFS（只读）')}}</p>
      <p v-else-if="savedNfs && ready" class="notes">{{t('主节点 NFS 暂不可用。')}}</p>
      <p v-else-if="existing && ready" class="notes">{{t('权重和下载任务来自该节点已有的 Model Hub。')}}</p>
      <button v-if="!existing&&canDeploy(group)" class="quiet" :disabled="busy" @click="deploy('managed',group.node_id)">{{t('重试部署')}}</button>
      <button v-if="mountChangePending" type="button" :disabled="busy" @click="applyWeightMode">{{t('应用权重方式')}}</button>
      <button class="quiet" :disabled="busy||['pending','removing'].includes(group.state)" @click="displayRemove">{{t(existing?'撤销接入':'撤销部署')}}</button>
     </div>
   <div v-if="group.state==='pending'" class="remote-node-progress" role="status">
    <strong>{{deploymentLabel(group)}}</strong>
    <span v-if="group.deployment_progress?.images_total">{{t('镜像已就绪')}} {{group.deployment_progress.images_ready}} / {{group.deployment_progress.images_total}}</span>
    <span v-if="group.deployment_progress?.image_step">{{t(imageStep[group.deployment_progress.image_step])}}</span>
    <span v-if="group.deployment_progress?.bytes_processed!=null">
      {{formatMiB(group.deployment_progress.bytes_processed)}}<template v-if="group.deployment_progress.bytes_total"> / {{formatMiB(group.deployment_progress.bytes_total)}}</template>
    </span>
    <progress v-if="group.deployment_progress && !['queued','waiting_image'].includes(group.deployment_progress.phase)"
      :aria-label="deploymentLabel(group)" :max="group.deployment_progress.bytes_total||1"
      :value="group.deployment_progress.bytes_total?group.deployment_progress.bytes_processed:undefined"></progress>
   </div>
   <p v-if="group.last_error" role="status">{{t(deploymentErrors[group.last_error]||group.last_error)}}</p>
   <template v-if="ready">
    <template v-if="!nfsView">
    <h3>{{t('准备模型权重')}}</h3>
    <form class="controls" @submit.prevent="prepare">
     <label>{{t('方式')}}<select v-model="transport"><option value="download">{{t('目标节点直接下载')}}</option><option v-if="!existing" value="ssh">{{t('主节点经 SSH 复制')}}</option></select></label>
     <label>{{t('来源')}}<select v-model="source"><option value="ollama">Ollama</option><option value="hf">Hugging Face</option><option value="ms">ModelScope</option></select></label>
     <label>{{t('模型 ID')}}<input v-model="modelID" required :placeholder="source==='ollama'?'name:tag':'org/repo'"></label>
     <button :disabled="busy||!modelID.trim()">{{t('准备权重')}}</button>
    </form>
    </template>
    <p v-if="!detailsLoaded && !failure" class="notes" role="status">{{t('正在读取节点后端信息…')}}</p>
    <p v-for="error in detailErrors" :key="error" class="notes" role="status">{{t(error)}}</p>
    <details v-if="!nfsView && jobs.length" :open="jobs.some(activeJob)" class="remote-node-section">
     <summary>{{t('权重准备任务')}} <small>{{jobs.length}}</small></summary>
     <table class="data"><thead><tr><th>{{t('模型 ID')}}</th><th>{{t('状态')}}</th><th>{{t('进度')}}</th><th>{{t('操作')}}</th></tr></thead>
     <tbody><tr v-for="job in jobs" :key="job.id||job.task_id"><td>{{job.model_id}}</td><td>{{label(job.phase||job.state)}}<small v-if="job.method||job.phase">{{t(jobMethod[job.method||'download']||job.method||'')}}</small><small v-if="job.error||job.error_msg">{{t(job.error||job.error_msg||'')}}</small></td><td><progress v-if="activeJob(job)" :aria-label="label(job.phase||job.state)" :value="progress(job)==='—'?undefined:parseFloat(progress(job))" max="100"></progress> {{progress(job)}}<small v-if="job.bytes_received!=null">{{formatMiB(job.bytes_received)}}<template v-if="job.bytes_total"> / {{formatMiB(job.bytes_total)}}</template></small></td><td><button v-if="job.state==='failed'||job.phase==='FAILED'" class="quiet" :disabled="busy" @click="retryPreparation(job)">{{t('续传权重')}}</button></td></tr></tbody>
     </table>
    </details>
    <details v-if="detailsLoaded && (!nfsView || group.nfs_available)" class="remote-node-section">
     <summary>{{t(nfsView?'共享权重':'节点权重')}} <small>{{displayedWeights.length}}</small></summary>
    <label>{{t('启动目标')}}<select v-model="role"><option v-for="item in group.roles" :key="item.role" :value="item.role">{{t(roleNames[item.role])}}</option></select></label>
    <table v-if="displayedWeights.length" class="data"><thead><tr><th>{{t('模型 ID')}}</th><th>{{t('状态')}}</th><th>{{t('操作')}}</th></tr></thead>
     <tbody><tr v-for="model in displayedWeights" :key="model.model_id"><td>{{model.model_id}}</td><td>{{model.shared_read_only ? t('主节点 NFS（只读）') : label(model.status.toUpperCase())}}</td><td class="row-actions">
      <button v-if="model.source==='ollama'" class="quiet" :disabled="busy||model.status!=='ready'" @click="modelAction(role,model.model_id,'start')">{{t('启动模型')}}</button>
      <button v-if="!model.shared_read_only" class="quiet" :disabled="busy||model.status!=='ready'" @click="update(model)">{{t('更新权重')}}</button>
      <button v-if="!model.shared_read_only" class="quiet" :disabled="busy||model.status==='pulling'" @click="deleteModel(model)">{{t('删除权重')}}</button>
     </td></tr></tbody>
    </table>
    <p v-else-if="!detailErrors.includes('节点权重暂时无法读取。')" class="empty">{{t('该节点尚无模型权重。')}}</p>
    </details>
    <details v-if="detailsLoaded" class="remote-node-section">
     <summary>{{t('运行中的模型')}} <small>{{runtimes.reduce((count,row)=>count+(row.running_models?.length||0),0)}}</small></summary>
     <div class="toolbar"><button class="quiet" @click="emit('models')">{{t('查看模型与上游及访问 Key')}}</button></div>
    <article v-for="item in group.roles" :key="item.role" class="runtime">
     <strong>Ollama · {{t(roleNames[item.role])}}</strong><small v-if="item.port">{{t('节点固定端口')}} {{item.port}}</small>
     <code>{{item.endpoint}}</code>
     <p v-if="runtimes.find(row=>row.id===item.role)?.gateway_reachable===false" class="notes">{{t('主网关暂不可达。若持续出现，请检查该角色端口的 SSH 转发。')}}</p>
     <p v-if="runtimes.find(row=>row.id===item.role)?.error">{{runtimes.find(row=>row.id===item.role)?.error}}</p>
     <ul><li v-for="model in runtimes.find(row=>row.id===item.role)?.running_models||[]" :key="model.model||model.name">
      <code>{{item.model_prefix}}/{{model.model||model.name}}</code>
      <button class="quiet" :disabled="busy" @click="modelAction(item.role,model.model||model.name||'','stop')">{{t('停止模型')}}</button>
     </li></ul>
    </article>
    </details>
   </template>
    </div>
  </div>
  <p v-else-if="loaded" class="empty">{{t('尚无分节点后端部署。')}}</p>
  <dialog ref="removal">
   <h3>{{t('撤销部署')}}</h3>
   <p>{{t(existing?'撤销主节点的管理接入，保留节点上已有的 V-Scheduler。':'停止并移除本次部署的服务容器。')}}</p>
   <label v-if="group?.can_delete_weights"><input v-model="removeWeights" type="checkbox"> {{t('同时删除此部署在节点上的权重副本')}}</label>
   <div class="toolbar"><button class="quiet" @click="removal?.close()">{{t('取消')}}</button><button @click="remove">{{t('撤销部署')}}</button></div>
  </dialog>
 </section>
</template>

<style scoped>
.ollama-nodes {display:grid;gap:1rem}
.toolbar,.controls,.row-actions {display:flex;align-items:end;flex-wrap:wrap;gap:.65rem}
.toolbar h2,.toolbar h3 {margin:0;margin-inline-end:auto}
label {display:grid;gap:.35rem}
.controls input,.controls select {max-width:100%;min-width:10rem}
.notes,.empty,small {color:#607188}
small {display:block}
.failure {color:#a0232a}
.remote-node-heading {margin-top:.5rem}
.remote-node-list {display:grid;grid-template-columns:minmax(0,1fr);gap:.65rem}
.remote-node-tabs {display:flex;flex-wrap:wrap;gap:.65rem}
.remote-node-progress {display:flex;align-items:center;gap:.65rem;flex-wrap:wrap}
progress {vertical-align:middle;max-width:100%;accent-color:#087f86}
.remote-node-toggle {display:flex;align-items:center;gap:.7rem;max-width:100%;padding:.7rem .85rem;border:1px solid #d5dfec;border-radius:.6rem;background:#f6f8fb;color:inherit;text-align:start}
.remote-node-toggle:hover,.remote-node-toggle[aria-expanded="true"] {background:#eaf0f7}
.remote-node-name {flex:1;min-width:0;overflow-wrap:anywhere}
.remote-node-status {text-align:end}
.remote-node-chevron {font-size:1.35rem;line-height:1}
.remote-node-toggle[aria-expanded="true"] .remote-node-chevron {transform:rotate(90deg)}
.remote-node-details {min-width:0;padding:.45rem 1rem 1rem;border:1px solid #d5dfec;border-radius:.6rem}
.remote-node-details .remote-node-heading {justify-content:end}
.remote-node-details .notes {margin-inline-end:auto}
.remote-node-section {overflow-x:auto;margin-top:.75rem;border-top:1px solid #d5dfec}
.remote-node-section summary {cursor:pointer;padding:.7rem 0;font-weight:600}
.remote-node-section summary small {display:inline;margin-inline-start:.4rem;font-weight:400}
.runtime {display:grid;gap:.3rem;padding:.75rem;border:1px solid #d5dfec;border-radius:.5rem}
.runtime li {margin:.25rem 0}
.runtime li button {margin-inline-start:.75rem}
code {overflow-wrap:anywhere}
.data {width:100%;text-align:left}
dialog form,.toolbar {margin-top:.35rem}
</style>
