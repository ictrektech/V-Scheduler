import {mountBackup} from './backup.js'
import {browserOperation} from './gateway/playground-stream.js'
import messages from './locales/scheduler.json' with {type:'json'}
import modelHubMessages from './locales/model-hub.json' with {type:'json'}
import {translateAdditional} from './translations.js'
import {apiBases,authenticatedFetch,isTemporaryReadFailure,jsonResponse,retryReadFetch} from './http-client.js'
import {getVOSBearerToken,clearCachedVOSBearerToken,authorizeRemoteVos,hasRemoteVosEntry} from './vos-auth.js'
import {isSessionError,recordDiagnostic} from './diagnostics.js'
import {mountDiagnosticView} from './diagnostic-view.js'
import {createLocaleController,localeOptions} from './locale.js'
import {nodeIdentity,useNodeIdentity} from './node-identity.js'
import {request as modelHubRequest} from './modelhub/client.js'
import {errors,setupMessages} from './browser-shell-messages.js'
import {useModelTests} from './gateway/model-test.js'
import {mountGatewayWorkspace} from './browser-gateway.js'
import {mountView,mountAbout,mountApiKeys,mountAuto,mountBackends,mountDocs,mountManagedNodes,mountModelHub,mountNodeManagement,
 mountRemoteOllama,mountResourceBoard,mountRuntime,mountTaskDetail} from './browser-widgets.js'
const logo=new URL('../../assets/icon.svg',import.meta.url).href

const pages=['overview','models','upstreams','playground','auto','api','resources','nodes','model-hub','backup','logs','inference','images','image-hub']
const gatewayPages=['overview','models','upstreams','playground']
const namedStatus=new Set(['assigned','running','cancelling','recovering'])
const queuedStatus=new Set(['queued','retry_wait'])
const hubLabels={all:'全部',ready:'就绪',pulling:'下载中',failed:'失败',deleting:'删除中',
 PENDING:'等待中',DOWNLOADING:'下载中',VERIFYING:'校验中',READY:'就绪',FAILED:'失败'}
const entryPage=value=>value==='cluster'?'nodes':value
const blankConnection=()=>({connected:false,viewer:false,busy:false,version:'',session_stale:false,runtime_stale:false,
 error:'',error_code:'',error_request_id:'',setup_error:'',setup_request_id:'',signing_in:false,sign_in_failed:false,cursor:null})

export function mountScheduler(root,browserRust){
 useNodeIdentity(browserRust)
 useModelTests(browserRust)
 root.innerHTML=browserOperation(browserRust,'shell_layout')('{}')
 const shell=root.querySelector('.shell')
 const regions=Object.fromEntries([...shell.querySelectorAll('[data-region]')].map(element=>[element.dataset.region,element]))
 const embedded=window.parent!==window||/\/app\/com\.ictrek\.v-scheduler(?:\/|$)/.test(location.pathname)
 const requested=entryPage(new URLSearchParams(location.search).get('page')||'')
 const vosPage=embedded&&pages.includes(requested)?requested:''
 shell.classList.toggle('vos-page',Boolean(vosPage))
 regions.sidebar.hidden=Boolean(vosPage)

 const initial=vosPage||entryPage(location.hash.slice(1))
 const apiBase=apiBases(location.pathname).scheduler
 const state={
  locale:'en',preference:'auto',page:pages.includes(initial)?initial:'overview',docMode:'gateway',nodeTab:'nodes',
  docOperation:'GET /discovery',docRevision:0,connection:blankConnection(),error:'',requestId:'',
  tasks:[],nodes:[],reservations:[],selected:null,deleting:undefined,targetService:'',deploymentTarget:undefined,
 }
 const translate=source=>state.locale==='zh-CN'?source:
  translateAdditional('scheduler',source,state.locale)||messages[source]?.[state.locale==='zh-TW'?1:0]||source
 const modelHubTranslate=source=>{
  source=hubLabels[source]||source
  return state.locale==='zh-CN'?source:
   translateAdditional('modelhub',source,state.locale)||modelHubMessages[source]?.[state.locale==='zh-TW'?0:1]||translate(source)
 }
 const mounted=new Map()
 let connection,gateway,signature='',scheduled=false
 let lastGatewayTab,lastGatewayLocale,lastGatewayAdmin
 const language=createLocaleController({window,document,navigator,storage:localStorage},(locale,preference)=>{
  state.locale=locale
  state.preference=preference
  document.title=`V-Scheduler · ${translate('模型路由与资源调度')}`
  invalidate()
 })
 function invalidate(){
  if(scheduled)return
  scheduled=true
  queueMicrotask(()=>{scheduled=false;render()})
 }
 function slot(region,key,factory,visible=true){
  const existing=mounted.get(region)
  if(existing&&existing.key!==key){existing.view.dispose();mounted.delete(region)}
  regions[region].hidden=!visible||!key
  if(!key)return undefined
  let item=mounted.get(region)
  if(!item){item={key,view:factory(regions[region])};mounted.set(region,item)}
  item.view.localize?.()
  return item.view
 }
 function setPage(page){
  if(state.page===page)return
  state.page=page
  if(page!=='model-hub')state.targetService=''
  if(!vosPage&&(location.hash.slice(1)||'overview')!==page)location.hash=page
  state.selected=null
  state.deleting=undefined
  window.scrollTo(0,0)
  invalidate()
 }
 async function openPage(page){
  if(vosPage&&page===vosPage){setPage(page);return}
  // A workspace can handle this page locally before the system tab fallback.
  if(vosPage){
   try{
    const event=new CustomEvent('vai:open-page',{cancelable:true,detail:page==='overview'?'v-scheduler':page})
    if(window.frameElement?.dispatchEvent(event)===false)return
   }catch{/* Cross-origin frames use the normal platform bridge. */}
  }
  const platform=window.vos_platform?.platform
  if(vosPage&&platform?.openTab){
   try{await platform.openTab({app:{id:'com.ictrek.v-scheduler',page:page==='overview'?'v-scheduler':page}});return}
   catch{/* Keep intra-application navigation available. */}
  }
  setPage(page)
 }
 function syncPage(){
  if(vosPage)return
  const page=entryPage(location.hash.slice(1))||'overview'
  if(pages.includes(page)&&(!state.connection.viewer||!['inference','image-hub'].includes(page)))setPage(page)
 }
 let clockSkew=false, lastClockProbe=-Infinity
 async function checkClock(){
  if(performance.now()-lastClockProbe<15000)return
  lastClockProbe=performance.now()
  try{
   const response=await fetch(apiBase+'setup',{cache:'no-store',signal:AbortSignal.timeout(5000)})
   const server=Date.parse(response.headers.get('date'))
   await response.body?.cancel()
   clockSkew=Number.isFinite(server)&&Math.abs(Date.now()-server)>300000
   invalidate()
  }catch{}
 }
 // Bound startup reads including token acquisition and body consumption. Never replay writes.
 async function startupRead(read){
  const controller=new AbortController()
  let timer
  try{
   return await Promise.race([read(controller.signal),new Promise((_,reject)=>{
    timer=setTimeout(()=>{reject(new TypeError('Startup read timed out'));controller.abort()},20000)
   })])
  }finally{clearTimeout(timer)}
 }
 async function request(path,body,method,headers={},signal){
  if(!signal&&body===undefined&&path.endsWith('/runtime/health'))return startupRead(s=>request(path,body,method,headers,s))
  try{
   const response=await authenticatedFetch(apiBase+path,{
    signal,method:method||(body===undefined?'GET':'POST'),headers:{'Content-Type':'application/json',...headers},
    body:body===undefined?undefined:JSON.stringify(body),
   },{token:getVOSBearerToken,clearToken:clearCachedVOSBearerToken})
   const payload=await jsonResponse(response)
   if(signal?.aborted)throw new TypeError("Startup read timed out")
   if(state.connection.session_stale)connection?.dispatch({type:'session',value:false})
   return payload?.data
  }catch(failure){
   if(isSessionError(failure))connection?.dispatch({type:'session',value:true})
   throw failure
  }
 }
 function connectionRequest(path,body,method,headers){
  if(path==='browser:identity')return getVOSBearerToken().then(Boolean)
  if(path==='browser:authorize')return authorizeRemoteVos()
  if(path==='browser:setup')return startupRead(signal=>retryReadFetch(apiBase+'setup',{cache:'no-store',signal}).then(jsonResponse).then(payload=>payload?.data))
  if(body===undefined)return startupRead(signal=>request(path,body,method,headers,signal))
  return request(path,body,method,headers)
 }
 function receiveConnection(next){
  state.connection=next
  if(next.session_stale)void checkClock()
  const message=errors[next.error_code]?next.error_code:next.error
  const key=JSON.stringify([message,next.error_request_id])
  if(key!==signature){
   signature=key
   state.error=message
   state.requestId=next.error_request_id
  }
  invalidate()
 }
 function connectionEffect(name,value){
  if(name==='snapshot'){
   state.error='';state.requestId=''
   Object.assign(state,value)
   if(state.selected)state.selected=state.tasks.find(task=>task.task_id===state.selected.task_id)||state.selected
  }
  if(name==='viewer'&&state.page!=='images')setPage('nodes')
  if(name==='clear'){state.tasks=[];state.nodes=[];state.reservations=[];state.selected=null}
  invalidate()
 }
 function nodeName(id){
  const node=state.nodes.find(node=>node.id===id)
  const name=nodeIdentity(node).name
  return node?.primary?[name,translate('主节点（本机）')].filter(Boolean).join(' · '):name||translate('未命名设备')
 }
 function taskPending(id){return mounted.get('resources')?.view.pendingTask(id)||false}
 function selectNodeTab(value){
  if(value==='ollama')state.deploymentTarget=undefined
  state.nodeTab=value
  invalidate()
 }
 function showApi(operation){
  state.docMode='scheduler';state.docOperation=operation;state.docRevision++
  setPage('api');invalidate()
 }
 function updateTask(task){
  state.tasks=state.tasks.map(item=>item.task_id===task.task_id?task:item)
  if(state.selected?.task_id===task.task_id)state.selected=task
 }
 function resourceAction(name,value){
  switch(name){
   case 'connect':connection.dispatch({type:'connect'});break
   case 'logout':connection.dispatch({type:'logout'});break
   case 'nodes':setPage('nodes');break
   case 'refresh':connection.refresh();break
   case 'more':connection.dispatch({type:'more'});break
   case 'detail':state.selected=value;break
   case 'cancel':
    updateTask({...value,status:'cancelled',can_retry:false})
    state.reservations=state.reservations.filter(item=>item.task_id!==value.task_id)
    break
   case 'retry':updateTask({...value,status:'queued',can_retry:false,node_id:null,progress:{}});break
   case 'drain':state.nodes=state.nodes.map(node=>node.id===value.id?{...node,draining:!node.draining}:node);break
   case 'close_confirm':state.deleting=undefined;break
   case 'remove_task':
    state.tasks=state.tasks.filter(task=>task.task_id!==value)
    if(state.selected?.task_id===value)state.selected=null
    state.deleting=undefined
    break
   case 'task_updated':updateTask(value);break
   case 'error':
    if(value.session_error)recordDiagnostic('AUTH_REQUEST_REJECTED','scheduler_request')
    else{
     state.requestId=value.request_id||''
     state.error=errors[value.code]?value.code:value.message||value.code||''
    }
    break
  }
  invalidate()
 }
 function taskAction(name,value){
  if(name==='close')state.selected=null
  if(name==='delete')state.deleting=value.task_id
  if(name==='cancel'||name==='retry')mounted.get('resources')?.view.action({type:name,value:value.task_id})
  invalidate()
 }
 function chromeContext(region){
  const connection=state.connection
  return {
   region,page:state.page,vos_page:vosPage,doc_mode:state.docMode,node_tab:state.nodeTab,
   logo,version:connection.version,preference:state.preference,locales:Object.entries(localeOptions),
   connected:connection.connected,demo:false,viewer:connection.viewer,busy:connection.busy,
   error:state.error,error_label:translate(errors[state.error]||state.error),error_code:errors[state.error]?state.error:'',
   error_request_id:state.requestId,setup_error:connection.setup_error,setup_request_id:connection.setup_request_id,
   setup_label:state.locale==='zh-CN'?(setupMessages[connection.setup_error]||connection.setup_error):translate(connection.setup_error),
   clock_skew:clockSkew,remote:hasRemoteVosEntry,session_stale:connection.session_stale,runtime_stale:connection.runtime_stale,
   signing_in:connection.signing_in,sign_in_failed:connection.sign_in_failed,
   nodes:state.nodes.length,ready_nodes:state.nodes.filter(node=>node.health_state==='ready').length,
   active:state.tasks.filter(task=>namedStatus.has(task.status)).length,queued:state.tasks.filter(task=>queuedStatus.has(task.status)).length,
  }
 }
 function chromeAction(name,value){
  if(name==='page')setPage(String(value))
  if(name==='open_page')void openPage(String(value))
  if(name==='language')language.setPreference(value)
  if(name==='connect')connection?.dispatch({type:'connect'})
  if(name==='resume')resume()
  if(name==='recover'&&window.confirm(translate('确认旧 V-Scheduler 实例已经停用，再恢复旧数据库连接。旧库数据会保留，仅存在于原本地配置文件里的设置仍需从备份恢复。')))
   connection?.dispatch({type:'connect',value:true})
  if(name==='sign_in')connection?.dispatch({type:'sign_in'})
  if(name==='docs'){state.docMode=String(value);invalidate()}
  if(name==='node_tab')selectNodeTab(value)
 }
 function chrome(parent,region){
  return mountView(parent,'shell_chrome',{translate,context:()=>chromeContext(region),notify:chromeAction})
 }
 function resume(){
  if(document.visibilityState!=='hidden')connection?.dispatch({type:'resume'})
 }
 const gatewayVisible=()=>gatewayPages.includes(state.page)||state.page==='api'&&state.docMode==='gateway'
 const env={
  apiBase,translate,modelHubTranslate,invalidate,taskPending,nodeName,request,resourceAction,taskAction,
  page:()=>state.page,locale:()=>state.locale,nodes:()=>state.nodes,tasks:()=>state.tasks,reservations:()=>state.reservations,
  connected:()=>state.connection.connected,busy:()=>state.connection.busy,setupError:()=>state.connection.setup_error,
  cursor:()=>state.connection.cursor,demo:()=>false,selected:()=>state.selected,deleting:()=>state.deleting,
  sessionStale:()=>state.connection.session_stale,managedVisible:()=>state.connection.viewer||state.nodeTab==='nodes',
  showApi,selectNodeTab,openPage,setPage,refresh:()=>connection?.refresh(),
  docActive:()=>state.page==='api'&&['scheduler','weight-transfer'].includes(state.docMode),
  docMode:()=>state.docMode,docOperation:()=>state.docOperation,docRevision:()=>state.docRevision,
  deploymentTarget:()=>state.deploymentTarget,targetService:()=>state.targetService,
  clearTargetService(){state.targetService='';invalidate()},
  deployNode(value){state.deploymentTarget=value;state.nodeTab='ollama';invalidate()},
  weightDocs(){state.docMode='weight-transfer';setPage('api');invalidate()},
  gatewayVisible,openService(id){state.targetService=id;setPage('model-hub');invalidate()},
 }
 function render(){
  const page=state.page
  const status=state.connection
  const canManage=status.connected&&!status.viewer
  slot('sidebar',vosPage?null:'sidebar',host=>chrome(host,'sidebar'))
  slot('title','title',host=>chrome(host,'title'))
  slot('language','language',host=>chrome(host,'language'))
  slot('notices','notices',host=>chrome(host,'notices'))
  slot('about','about',host=>mountAbout(host,env))
  slot('keys','keys',host=>mountApiKeys(host,env))
  slot('auto',page==='auto'?'auto':null,host=>mountAuto(host,env))
  slot('backup',page==='backup'&&canManage?state.locale:null,host=>mountBackup(host,env))
  slot('logs',page==='logs'?state.locale:null,host=>{
   const child=document.createElement('div')
   host.append(child)
   const dispose=mountDiagnosticView(child,translate,state.locale)
   return {dispose(){dispose();child.remove()}}
  })
  slot('model',page==='model-hub'?'model':null,host=>mountModelHub(host,env))
  slot('model-docs',page==='api'&&state.docMode==='model-hub'?'guide':null,host=>mountModelHub(host,env,true))
  slot('registry-docs',page==='api'&&state.docMode==='image-hub'?'registry':null,
   host=>mountView(host,'registry_api_docs',{translate}))
  slot('node-tabs',page==='nodes'&&canManage?'node-tabs':null,host=>chrome(host,'nodes'))
  slot('ollama',page==='nodes'&&canManage&&state.nodeTab==='ollama'?'ollama':null,host=>mountRemoteOllama(host,env))
  slot('backends',page==='nodes'&&canManage&&state.nodeTab==='backends'?'backends':null,host=>mountBackends(host,env))
  slot('managed',page==='nodes'&&status.connected?'managed':null,host=>mountManagedNodes(host,env),env.managedVisible())
  slot('nodes',page==='nodes'&&canManage&&['permissions','integrations'].includes(state.nodeTab)?state.nodeTab:null,host=>mountNodeManagement(host,env,state.nodeTab))
  const mode=canManage&&(page==='inference'||page==='images')?'inference':canManage&&page==='image-hub'?'image-hub':null
  slot('runtime',mode,host=>mountRuntime(host,env,mode))
  slot('images',status.connected&&page==='images'?'images':null,
   host=>mountView(host,'image_catalog',{request,translate,pollMs:2500}))
  const login=['backup','nodes','inference','images','image-hub'].includes(page)&&!status.connected&&!status.setup_error&&!status.runtime_stale&&!status.session_stale
  slot('login',login?'login':null,host=>chrome(host,'login'))
  slot('guide',page==='api'&&state.docMode==='guide'?'guide':null,
   host=>mountView(host,'integration_guide',{request:modelHubRequest,translate,context:()=>({host:location.hostname})}))
  slot('resources',page==='resources'?'resources':null,host=>mountResourceBoard(host,env))
  slot('docs','docs',host=>mountDocs(host,env),env.docActive())
  slot('task',state.selected?.task_id,host=>mountTaskDetail(host,env))

  if(!gateway)gateway=mountGatewayWorkspace(regions.gateway,env,browserRust)
  regions.gateway.hidden=!gatewayVisible()
  const tab=page==='api'?'apidoc':page==='upstreams'?'models':page
  if(gatewayVisible()&&tab!==lastGatewayTab){lastGatewayTab=tab;gateway.select(tab)}
  if(state.locale!==lastGatewayLocale){lastGatewayLocale=state.locale;gateway.updateLocale()}
  const admin=canManage&&state.nodes.length>0
  if(admin!==lastGatewayAdmin){lastGatewayAdmin=admin;gateway.updatePrivileges()}
 }
 connection=mountView(document.createDocumentFragment(),'app_connection',{
  request:connectionRequest,translate,pollMs:4000,detailErrors:true,
  context:()=>({embedded,now:Date.now()}),
  errorFlags:error=>({session_error:isSessionError(error),temporary:isTemporaryReadFailure(error)}),
  receive:receiveConnection,notify:connectionEffect,
  failed(){state.error=translate('加载失败');invalidate()},
 })
 window.addEventListener('hashchange',syncPage)
 window.addEventListener('focus',resume)
 window.addEventListener('online',resume)
 document.addEventListener('visibilitychange',resume)
 render()
 return ()=>{
  connection.dispose()
  language.dispose()
  gateway?.dispose()
  for(const item of mounted.values())item.view.dispose()
  window.removeEventListener('hashchange',syncPage)
  window.removeEventListener('focus',resume)
  window.removeEventListener('online',resume)
  document.removeEventListener('visibilitychange',resume)
 }
}
