<script setup lang="ts">
import {mountDiagnosticView} from './diagnostic-view'
import {isSessionError,recordDiagnostic} from './diagnostics.js'
import AboutDialog from './AboutDialog.vue'
import ApiKeysDialog from './ApiKeysDialog.vue'
import AutoRouting from './AutoRouting.vue'
import {apiBases,authenticatedFetch,isTemporaryReadFailure,jsonResponse,retryReadFetch} from './http-client.js'
import ModelHub from './ModelHub.vue'
import GatewayWorkspace from './GatewayWorkspace.vue'
import IntegrationGuide from './IntegrationGuide.vue'
import {ref,computed,onMounted,onUnmounted,watch,nextTick,type Directive} from 'vue'
import {mountRustView} from './rust-view'
import {getVOSBearerToken,clearCachedVOSBearerToken,authorizeRemoteVos,hasRemoteVosEntry} from './vos-auth'
import logoUrl from '../../assets/icon.svg'
import NodeManagement from './NodeManagement.vue'
import RuntimeWorkspace from './RuntimeWorkspace.vue'
import ImageCatalog from './ImageCatalog.vue'
import ImageRegistryApiDocs from './ImageRegistryApiDocs.vue'
import ManagedComputeNodes from './ManagedComputeNodes.vue'
import ApplicationBackends from './ApplicationBackends.vue'
import RemoteOllamaNodes from './RemoteOllamaNodes.vue'
import SchedulerDocs from './SchedulerDocs.vue'
import {nodeIdentity} from './node-identity'
import SchedulingActivity from './SchedulingActivity.vue'
import {createLocaleController,localeOptions,type Locale,type Preference} from './locale'
import {messages} from './messages'
import {translateAdditional} from './translations.js'
import TaskDetails from './TaskDetails.vue'
import {type Task} from './task-experience'
import ResourceBoard from './ResourceBoard.vue'
import './node-telemetry.css'
type Node={primary?:boolean,source_hardware?:{gpu_model?:string,gpus?:any[]},modelinfer_source?:{fresh:boolean,node:{busy?:boolean,hostname?:string,address?:string,profile?:string,host_resources?:{observed_at?:string}}},display_name?:string,management_enabled?:boolean,health_state?:string,vos_applications?:{fresh:boolean,data:{app_id:string,installed_app_id:string,state:string}[]},executors?:{id:string}[],managed?:boolean,vos_node?:{display_name?:string,role?:string},vos_metrics?:{fresh:boolean,observed_at:string,data:{device_name?:string,hostname?:string,cpu_used_percent?:number,memory_used_mib?:number,memory_total_mib?:number}},id:string,capacities:{cpu_millicores:number,memory_mib:number,gpu_slots:number},draining:boolean,heartbeat:string|null,report:{observed_at?:string,executor_health?:Record<string,{healthy:boolean,observed_at:string}>,arch?:string,memory_available_mib?:number,memory_total_mib?:number,cpu_used_percent?:number,gpus?:{utilization_percent?:number,total_mib:number,free_mib:number}[]}}
type Reservation={attempt_id:string,task_id:string,node_id:string,state:string,resources:{gpu_slots:number,memory_mib:number}}
const locale=ref<Locale>('en'),preference=ref<Preference>('auto')
const language=createLocaleController({window,document,navigator,storage:localStorage},(value, currentPreference)=>{locale.value=value;preference.value=currentPreference})
const t=(source:string)=>locale.value==='zh-CN'?source:translateAdditional('scheduler', source, locale.value) || messages[source]?.[locale.value==='zh-TW'?1:0] || source
const diagnosticHost = ref<HTMLElement | null>(null)
watch([diagnosticHost, locale], ([host, language], _, onCleanup) => {
 if (host) onCleanup(mountDiagnosticView(host, t, language))
}, {flush:'post'})
const demo=ref(false)
const appVersion=ref('')
const errorRequestId=ref('')
const setupError=ref('')
const setupMessages:Record<string,string>={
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
const vosEmbedded=window.parent!==window||/\/app\/com\.ictrek\.v-scheduler(?:\/|$)/.test(location.pathname)
const pages=['overview','models','upstreams','playground','auto','api','resources','nodes','model-hub','logs','inference','images','image-hub']
const requestedPage=new URLSearchParams(location.search).get('page')||''
const entryPage=(value:string)=>value==='cluster'?'nodes':value
const vosPage=vosEmbedded&&pages.includes(entryPage(requestedPage))?entryPage(requestedPage):''
const initialPage=vosPage||entryPage(location.hash.slice(1))
const nodeTab=ref<'nodes'|'backends'|'ollama'>('nodes')
const modelHubDeploymentTarget=ref<{id:string;name:string}>()
function openModelHubDeployment(target:{id:string;name:string}) {
 modelHubDeploymentTarget.value=target
 nodeTab.value='ollama'
}
const targetService=ref('')
const page=ref(pages.includes(initialPage)?initialPage:'overview'),docMode=ref('gateway'),connected=ref(false),busy=ref(false),error=ref(''),tasks=ref<Task[]>([]),nodes=ref<Node[]>([]),reservations=ref<Reservation[]>([]),selected=ref<Task|null>(null),deleting=ref<string>()
const taskCursor=ref<string|null>(null)
const resourceBoard=ref<InstanceType<typeof ResourceBoard>>()
const active=computed(()=>tasks.value.filter(task=>['assigned','running','cancelling','recovering'].includes(task.status)).length)
const queued=computed(()=>tasks.value.filter(task=>['queued','retry_wait'].includes(task.status)).length)
const apiBase=apiBases(location.pathname).scheduler
const gatewayPages=['overview','models','upstreams','playground']
const gatewayTab=computed(()=>page.value==='api'?'apidoc':page.value==='upstreams'?'models':page.value)
const gatewayVisible=computed(()=>gatewayPages.includes(page.value)||(page.value==='api'&&docMode.value==='gateway'))

const sessionStale=ref(false),runtimeStale=ref(false)
const signingIn = ref(false), signInFailed = ref(false)
const connectionHost=ref<HTMLElement>()
let connection:ReturnType<typeof mountRustView>|undefined
let lastConnectionError=''
function signInRemotely(){connection?.dispatch({type:'sign_in'})}
const operationKey=ref('GET /discovery'),operationEpoch=ref(0)
const transferDocs=computed(()=>docMode.value==='weight-transfer')
function showSchedulerApi(operation:string){
 page.value='api'
 docMode.value='scheduler'
 operationKey.value=operation
 operationEpoch.value++
}
function openInferenceService(id:string){targetService.value=id;page.value='model-hub'}
function selectGatewayPage(value:string){targetService.value='';page.value=value}
async function openPage(value:string){
 if(vosPage&&value===vosPage){page.value=value;return}
 const platform=window.vos_platform?.platform
 if(vosPage&&platform?.openTab){
  try{
   await platform.openTab({app:{id:'com.ictrek.v-scheduler',page:value==='overview'?'v-scheduler':value}})
   return
  }catch{ /* Keep navigation available inside the current tab. */ }
 }
 page.value=value
}
const errors:Record<string,string>={UNAUTHENTICATED:'未授权或令牌无效',FORBIDDEN:'权限不足',STATE_CONFLICT:'任务或资源状态不允许此操作',RETRY_NOT_ALLOWED:'任务或资源状态不允许此操作',TASK_NOT_STOPPED:'任务或资源状态不允许此操作',TEMPORARILY_UNAVAILABLE:'调度器暂不可用',WAIT_RESOURCE:'资源忙，请稍后重试',WAIT_MEMORY_HEADROOM:'可用内存不足，请卸载空闲模型或选择更小的模型配置',WAIT_RESOURCE_OR_NODE:'资源忙，请稍后重试',WAIT_STOP_CONFIRMATION:'等待停止确认'}
async function api(path:string,body?:unknown,method?:string,extra:Record<string,string>={}){
 try {
  const response=await authenticatedFetch(apiBase+path,{method:method||(body===undefined?'GET':'POST'),headers:{'Content-Type':'application/json',...extra},body:body===undefined?undefined:JSON.stringify(body)},{token:async()=>await getVOSBearerToken(),clearToken:clearCachedVOSBearerToken})
  const payload=await jsonResponse(response)
  if(sessionStale.value)connection?.dispatch({type:'session',value:false})
  return payload?.data
 } catch (failure) {
  if(isSessionError(failure))connection?.dispatch({type:'session',value:true})
  throw failure
 }
}
const setupRequestId=ref('')
const nodeViewerOnly=ref(false)
type ConnectionState={
 connected:boolean;viewer:boolean;busy:boolean;version:string;session_stale:boolean;runtime_stale:boolean
 error:string;error_code:string;error_request_id:string;setup_error:string;setup_request_id:string
 signing_in:boolean;sign_in_failed:boolean;cursor:string|null
}
function receiveConnection(value:unknown){
 const state=value as ConnectionState
 connected.value=state.connected;nodeViewerOnly.value=state.viewer;busy.value=state.busy
 appVersion.value=state.version;sessionStale.value=state.session_stale;runtimeStale.value=state.runtime_stale
 setupError.value=state.setup_error;setupRequestId.value=state.setup_request_id
 signingIn.value=state.signing_in;signInFailed.value=state.sign_in_failed;taskCursor.value=state.cursor
 const message=errors[state.error_code]?state.error_code:state.error
 const signature=JSON.stringify([message,state.error_request_id])
 if(signature!==lastConnectionError){
  lastConnectionError=signature
  error.value=message;errorRequestId.value=state.error_request_id
 }
}
function receiveConnectionEffect(name:string,value:unknown){
 if(name==='snapshot'){
  error.value='';errorRequestId.value=''
  const snapshot=value as {tasks:Task[],nodes:Node[],reservations:Reservation[]}
  tasks.value=snapshot.tasks;nodes.value=snapshot.nodes;reservations.value=snapshot.reservations
  if(selected.value)selected.value=tasks.value.find(task=>task.task_id===selected.value?.task_id)||selected.value
 }
 if(name==='viewer'&&page.value!=='images')page.value='nodes'
 if(name==='clear'){tasks.value=[];nodes.value=[];reservations.value=[];selected.value=null}
}
async function connectionRequest(path:string,body?:unknown,method?:string,headers?:Record<string,string>){
 if(path==='browser:identity')return Boolean(await getVOSBearerToken())
 if(path==='browser:authorize')return authorizeRemoteVos()
 if(path==='browser:setup')return (await jsonResponse(await retryReadFetch(apiBase+'setup',{cache:'no-store'})))?.data
 return api(path,body,method,headers)
}
function resumeWorkspace(){
 if(document.visibilityState!=='hidden')connection?.dispatch({type:'resume'})
}
function connect(manual=false,recoverExisting=false){
 connection?.dispatch({type:manual?'connect':'resume',value:recoverExisting})
}
function refresh(){connection?.refresh()}
function loadMoreTasks(){connection?.dispatch({type:'more'})}
function recoverDatabase(){
 if(window.confirm(t('确认旧 V-Scheduler 实例已经停用，再恢复旧数据库连接。旧库数据会保留，仅存在于原本地配置文件里的设置仍需从备份恢复。')))
  void connect(true,true)
}
function logout(){connection?.dispatch({type:'logout'})}
function updateTask(task:Task){tasks.value=tasks.value.map(current=>current.task_id===task.task_id?task:current);if(selected.value?.task_id===task.task_id)selected.value=task}
function cancelDemo(task:Task){
 updateTask({...task,status:'cancelled',can_retry:false})
 reservations.value=reservations.value.filter(item=>item.task_id!==task.task_id)
}
function retryDemo(task:Task){
 updateTask({...task,status:'queued',can_retry:false,node_id:null,progress:{}})
}
function removeTask(id:string){
 tasks.value=tasks.value.filter(item=>item.task_id!==id)
 if(selected.value?.task_id===id)selected.value=null
 deleting.value=undefined
}
function drainDemo(node:{id:string}){
 nodes.value=nodes.value.map(item=>item.id===node.id?{...item,draining:!item.draining}:item)
}
function resourceError(failure:{code?:string,message?:string,request_id?:string,session_error?:boolean}){
 if(failure.session_error){recordDiagnostic('AUTH_REQUEST_REJECTED','scheduler_request');return}
 errorRequestId.value=failure.request_id||''
 error.value=failure.code&&errors[failure.code]?failure.code:failure.message||failure.code||''
}
function nodeName(id:string){
 const node=nodes.value.find(n=>n.id===id)
 const name=nodeIdentity(node).name
 return node?.primary ? [name,t('主节点（本机）')].filter(Boolean).join(' · ') : name||(demo.value?id:t('未命名设备'))
}
function nodeHealth(node:Node){return node.health_state||(node.managed===false?'observing':node.draining?'draining':demo.value?'ready':'unavailable')}
function syncPage(){
 if(vosPage)return
 const next=entryPage(location.hash.slice(1))||'overview'
 if(pages.includes(next)&&(!nodeViewerOnly.value||!['inference','image-hub'].includes(next)))page.value=next
}
window.addEventListener('hashchange',syncPage)
watch(page,value=>{if(value!=='model-hub')targetService.value='';if(!vosPage&&(location.hash.slice(1)||'overview')!==value)location.hash=value;selected.value=null;deleting.value=undefined;void nextTick(()=>window.scrollTo(0,0))})
watch(locale,()=>{document.title=`V-Scheduler · ${t('模型路由与资源调度')}`},{immediate:true})
const chrome=new WeakMap<HTMLElement,ReturnType<typeof mountRustView>>()
type ChromeRegion='sidebar'|'title'|'language'|'notices'|'nodes'|'login'
function chromeContext(region:ChromeRegion){
 return {
  region,page:page.value,vos_page:vosPage,doc_mode:docMode.value,node_tab:nodeTab.value,
  logo:logoUrl,version:appVersion.value,preference:preference.value,locales:Object.entries(localeOptions),
  connected:connected.value,demo:demo.value,viewer:nodeViewerOnly.value,busy:busy.value,
  error:error.value,error_label:t(errors[error.value]||error.value),error_code:errors[error.value]?error.value:'',
  error_request_id:errorRequestId.value,setup_error:setupError.value,setup_request_id:setupRequestId.value,
  setup_label:locale.value==='zh-CN'?(setupMessages[setupError.value]||setupError.value):t(setupError.value),
  remote:hasRemoteVosEntry,session_stale:sessionStale.value,runtime_stale:runtimeStale.value,
  signing_in:signingIn.value,sign_in_failed:signInFailed.value,
  nodes:nodes.value.length,ready_nodes:nodes.value.filter(node=>nodeHealth(node)==='ready').length,
  active:active.value,queued:queued.value,
 }
}
type ChromeBinding={region:ChromeRegion,state:ReturnType<typeof chromeContext>}
const vShellView:Directive<HTMLElement,ChromeBinding>={
 mounted(host,{value:{region}}){
  const view=mountRustView(host,'shell_chrome',{
   context:()=>chromeContext(region),translate:t,failed:()=>{host.textContent=t('加载失败')},
   notify(name,value){
    if(name==='page')page.value=String(value)
    else if(name==='open_page')void openPage(String(value))
    else if(name==='language')language.setPreference(value as Preference)
    else if(name==='connect')void connect(true)
    else if(name==='resume')resumeWorkspace()
    else if(name==='recover')recoverDatabase()
    else if(name==='sign_in')void signInRemotely()
    else if(name==='docs')docMode.value=String(value)
    else if(name==='node_tab'){
     if(value==='ollama')modelHubDeploymentTarget.value=undefined
     nodeTab.value=value as 'ollama'|'backends'|'nodes'
    }
   },
  })
  chrome.set(host,view)
 },
 updated(host){chrome.get(host)?.localize()},
 unmounted(host){chrome.get(host)?.dispose();chrome.delete(host)},
}
onMounted(()=>{
 if(connectionHost.value)connection=mountRustView(connectionHost.value,'app_connection',{
  request:connectionRequest,translate:t,pollMs:4000,detailErrors:true,
  context:()=>({embedded:vosEmbedded,now:Date.now()}),
  errorFlags:failure=>({session_error:isSessionError(failure),temporary:isTemporaryReadFailure(failure)}),
  receive:receiveConnection,notify:receiveConnectionEffect,
  failed:()=>{error.value=t('加载失败')},
 })
 window.addEventListener('focus',resumeWorkspace)
 window.addEventListener('online',resumeWorkspace)
 document.addEventListener('visibilitychange',resumeWorkspace)
})
onUnmounted(()=>{
 connection?.dispose()
 window.removeEventListener('focus',resumeWorkspace)
 window.removeEventListener('online',resumeWorkspace)
 document.removeEventListener('visibilitychange',resumeWorkspace)
 language.dispose()
 window.removeEventListener('hashchange',syncPage)
})
</script>
<template>
 <div class="shell" :class="{'vos-page':vosPage}">
  <aside v-if="!vosPage" v-shell-view="{region:'sidebar',state:chromeContext('sidebar')}"></aside>
  <main>
   <div ref="connectionHost" hidden></div>
   <header><div v-shell-view="{region:'title',state:chromeContext('title')}"></div><div class="header-actions">
    <div v-shell-view="{region:'language',state:chromeContext('language')}"></div><ApiKeysDialog :t="t" :locale="locale"/><AboutDialog :t="t" :locale="locale"/>
   </div></header>
   <div v-shell-view="{region:'notices',state:chromeContext('notices')}"></div>
   <AutoRouting v-if="page==='auto'" :t="t" :locale="locale"/>
   <div v-if="page==='logs'" ref="diagnosticHost"></div>
   <ModelHub v-if="page==='model-hub'" :locale="locale" :t="t" :target-service="targetService" @service-focused="targetService=''" @weight-docs="page='api';docMode='weight-transfer'"/>
   <ModelHub v-if="page==='api'&&docMode==='model-hub'" :locale="locale" :t="t" docs-only/>
   <ImageRegistryApiDocs v-if="page==='api'&&docMode==='image-hub'" :t="t" :locale="locale"/>
   <div v-if="page==='nodes'&&connected&&!nodeViewerOnly&&!demo" v-shell-view="{region:'nodes',state:chromeContext('nodes')}"></div>
   <RemoteOllamaNodes v-if="page==='nodes'&&connected&&!nodeViewerOnly&&!demo&&nodeTab==='ollama'" :request="api" :t="t" :model-hub-target="modelHubDeploymentTarget" :locale="locale" @return-to-node="nodeTab='nodes'" @models="openPage('models')" @api="showSchedulerApi('GET /ollama-nodes')"/>
   <ApplicationBackends v-if="page==='nodes'&&connected&&!nodeViewerOnly&&!demo&&nodeTab==='backends'" :request="api" :t="t" :locale="locale"
     @api="showSchedulerApi('POST /backend-deployments')"/>
   <ManagedComputeNodes v-if="page==='nodes'&&connected" v-show="nodeViewerOnly||demo||nodeTab==='nodes'" :visible="nodeViewerOnly||demo||nodeTab==='nodes'" :request="api" :locale="locale" @deploy="openModelHubDeployment"/>
   <NodeManagement v-if="page==='nodes'&&connected&&!nodeViewerOnly&&(demo||nodeTab==='nodes')" :request="api" :nodes="nodes" :t="t" :locale="locale" @refresh="refresh" @select="openPage($event)"/>
   <RuntimeWorkspace v-if="connected&&!nodeViewerOnly&&page==='image-hub'" key="image-hub"
     kind="image-hub" :session-recovering="sessionStale" :request="api" :locale="locale" :t="t"/>
   <RuntimeWorkspace v-if="connected&&!nodeViewerOnly&&(page==='inference'||page==='images')"
     key="inference" kind="inference" :images="page==='images'"
     :session-recovering="sessionStale" :request="api" :locale="locale" :t="t" @weights="page='model-hub'" @nodes="openPage('nodes')" @images="page='images'" @runtime="page='inference'">
    <template #images><ImageCatalog :locale="locale" :request="api" :t="t"/></template>
   </RuntimeWorkspace>
   <ImageCatalog v-if="connected&&nodeViewerOnly&&page==='images'" :locale="locale" :request="api" :t="t"/>
   <div v-if="(page==='nodes'||page==='inference'||page==='images'||page==='image-hub')&&!connected&&!setupError&&!runtimeStale&&!sessionStale" v-shell-view="{region:'login',state:chromeContext('login')}"></div>
   <IntegrationGuide v-if="page==='api'&&docMode==='guide'" :t="t" :locale="locale"/>
   <GatewayWorkspace v-show="gatewayVisible" :tab="gatewayTab" :locale="locale" :visible="gatewayVisible" :t="t" :administrator="connected&&!demo&&nodes.length>0" :nodes="nodes" @select="selectGatewayPage" @service="openInferenceService"/>
   <ResourceBoard v-if="page==='resources'" ref="resourceBoard" :request="api" :t="t" :locale="locale"
     :tasks="tasks" :nodes="nodes" :reservations="reservations" :connected="connected" :demo="demo" :busy="busy"
     :setup-error="!!setupError" :selected="selected?.task_id" :delete-task="deleting" :cursor="taskCursor"
     @connect="connect(true)" @logout="logout" @nodes="page='nodes'" @refresh="refresh" @more="loadMoreTasks"
     @detail="selected=$event" @cancel="cancelDemo" @retry="retryDemo" @drain="drainDemo"
     @remove-task="removeTask" @task-updated="updateTask" @close-confirm="deleting=undefined" @error="resourceError">
    <SchedulingActivity v-if="connected||demo" :request="api" :connected="connected" :demo="demo" :t="t" :node-name="nodeName" :locale="locale"/>
   </ResourceBoard>
   <SchedulerDocs :active="page==='api'&&(docMode==='scheduler'||transferDocs)" :transfer="transferDocs"
     :base="apiBase" :locale="locale" :t="t" :operation="operationKey" :operation-epoch="operationEpoch"/>

  </main>
  <TaskDetails v-if="selected" :key="selected.task_id" :task="selected" :action-busy="resourceBoard?.pendingTask(selected.task_id)??false" :request="api" :demo="demo" :nodes="nodes" :t="t" :locale="locale"
    @close="selected=null" @cancel="resourceBoard?.action({type:'cancel',value:$event.task_id})"
    @retry="resourceBoard?.action({type:'retry',value:$event.task_id})" @delete="deleting=$event.task_id"/>

 </div>
</template>

<style scoped>
.shell.vos-page{display:block}.shell :deep(.vos-return){margin-bottom:16px}
@media (min-width: 541px) {
  .shell > aside { overflow-y: auto; overscroll-behavior-y: contain; }
}.shell :deep(.unified-summary){display:flex;align-items:center;gap:12px;flex-wrap:wrap;padding:16px;margin-bottom:20px}.shell :deep(.unified-summary>span){margin-left:auto;color:#64748b;font-size:12px}
</style>

<style scoped>
.overview-entry{margin-bottom:24px;padding:24px;border:1px solid #dce6e9;border-radius:16px;background:#fff}.shell :deep(.overview-entry-tabs){display:flex;align-items:center;gap:16px;flex-wrap:wrap}.shell :deep(.overview-entry-tabs>span){font-size:16px;font-weight:600;color:#435669}.shell :deep(.configure-models){display:flex;align-items:center;gap:12px;padding:12px 16px;font-size:16px;border-radius:8px;background:#087e8b;color:#fff}.shell :deep(.overview-entry p){font-size:14px;line-height:20px;color:#64748b;margin:16px 0 0}.shell :deep(.advanced-nav){margin:8px 12px}.shell :deep(.advanced-nav summary){cursor:pointer;padding:12px 16px;color:#a9bacb;font-size:14px}.shell :deep(.advanced-nav button){width:100%;padding-left:24px}.shell :deep(.advanced-nav summary:focus-visible){outline:2px solid #21beb8;outline-offset:2px;border-radius:8px}.shell :deep(.configure-models:hover){background:#076c77}.shell :deep(.configure-models:active){transform:translateY(1px)}.shell :deep(.configure-models:focus-visible){outline:3px solid #58b8c0;outline-offset:4px}@media(max-width:700px){.shell :deep(.overview-entry){padding:16px}.shell :deep(aside nav){flex-wrap:wrap}.shell :deep(.advanced-nav){margin:0}.shell :deep(.advanced-nav[open]){flex-basis:100%}.shell :deep(.overview-entry-tabs>span){flex:1}}
</style>
