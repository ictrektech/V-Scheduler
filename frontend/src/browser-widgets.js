import {mountRustView} from './rust-view.js'
import {apiBases,authenticatedFetch,isTemporaryReadFailure,jsonResponse,lanBaseURL,retryReadFetch} from './http-client.js'
import {isSessionError,recordDiagnostic,userErrorMessage} from './diagnostics.js'
import {getVOSBearerToken,clearCachedVOSBearerToken,isRuntimeAuthError} from './vos-auth.js'
import {gatewayRequest} from './gateway-client.js'
import {base as modelHubBase,request as modelHubRequest,schedulerRequest} from './modelhub/client.js'
import {runtimeTransport} from './embedded-runtime-transport.js'
import {executionLocation,lastModelTest,modelTestScope,resultLabels} from './gateway/model-test.js'
const guide=new URL('../../docs/model-weight-transfer.md',import.meta.url).href

export const randomKey = (length=16) => Array.from(crypto.getRandomValues(new Uint8Array(length)),byte=>byte.toString(16).padStart(2,'0')).join('')
const authFlags=error=>({session_error:isSessionError(error),temporary:isTemporaryReadFailure(error)})
const displayError=error=>new Error(userErrorMessage(error))
const dateFormat={month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'}
const detailedDate={...dateFormat,second:'2-digit'}
const gatewaySession=async(path,body,method)=>{
 try{return await gatewayRequest(path,body,method)}
 catch(error){
  if(isSessionError(error)){
   recordDiagnostic('AUTH_REQUEST_REJECTED','inference_queue')
   throw {session:true}
  }
  throw error
 }
}

export function addElement(parent,tag='div',className=''){
 const element=document.createElement(tag)
 if(className)element.className=className
 parent.append(element)
 return element
}
export function mountView(parent,name,overrides={},className='',label='加载失败'){
 const element=addElement(parent,'div',className)
 element.dataset.view=name
 const host=addElement(element)
 const translate=overrides.translate??(value=>value)
 const view=mountRustView(host,name,{
  ...overrides,translate,
  failed:()=>{
   host.replaceChildren()
   const message=addElement(host,'p','error')
   message.setAttribute('role','alert')
   message.textContent=translate(label)
   overrides.failed?.()
  },
 })
 return {...view,element,host,dispose(){view.dispose();element.remove()}}
}

function timestamps(nodes,extra=[]){
 const dates=new Set(extra)
 for(const node of nodes){
  for(const stamp of [node.heartbeat,node.report?.observed_at,node.vos_metrics?.observed_at,
   node.modelinfer_source?.node?.host_resources?.observed_at,
   ...Object.values(node.report?.executor_health??{}).map(probe=>probe.observed_at)]){
   if(stamp)dates.add(stamp)
  }
 }
 return {
  timestamps:Object.fromEntries([...dates].map(stamp=>[stamp,Date.parse(stamp)])),
  times:Object.fromEntries([...dates].map(stamp=>[stamp,new Date(stamp).toLocaleString()])),
 }
}
function namespace(request,prefix,fallback){
 return (path,body,method)=>path.startsWith(prefix)?request(path.slice(prefix.length),body,method):fallback(path,body,method)
}

export function mountAbout(parent,env){
 const trigger=addElement(parent,'button','quiet about-trigger')
 trigger.type='button'
 const dialog=addElement(parent,'dialog','about-dialog')
 const title=addElement(dialog,'div','about-title')
 const heading=addElement(title,'h2')
 const close=addElement(title,'button','quiet')
 close.type='button'
 close.textContent='×'
 close.onclick=()=>dialog.close()
 let view
 trigger.onclick=()=>{
  dialog.showModal()
  if(view){view.refresh();return}
  view=mountView(dialog,'about',{
   translate:env.translate,
   request:async path=>path==='/setup'
    ?jsonResponse(await fetch(env.apiBase+'setup'))
    :modelHubRequest(path),
  },'about-body')
 }
 function localize(){
  trigger.textContent=env.translate('关于')
  heading.textContent=env.translate('关于 V-Scheduler')
  close.setAttribute('aria-label',env.translate('关闭'))
  view?.localize()
 }
 localize()
 return {localize,dispose(){view?.dispose();trigger.remove();dialog.remove()}}
}

export function mountApiKeys(parent,env){
 const trigger=addElement(parent,'button','quiet')
 trigger.type='button'
 trigger.textContent='API Key'
 const dialog=addElement(parent,'dialog','keys-dialog')
 let ready=false, queued
 function open(target=''){
  if(dialog.open)return
  if(!ready){queued=target;return}
  view.dispatch({type:'open',value:target})
  dialog.showModal()
 }
 trigger.onclick=()=>open()
 const requested=event=>open(event.detail)
 const cancel=event=>{event.preventDefault();view.dispatch({type:'close'})}
 dialog.addEventListener('cancel',cancel)
 window.addEventListener('vscheduler:model-key',requested)
 const view=mountView(dialog,'api_keys',{
  translate:env.translate,pollMs:2500,context:()=>({default_lan:lanBaseURL()}),
  async request(path,body,method){
   try{
    const reply=await gatewayRequest(path,body,method,true)
    if(path==='/api/v1/status')return lanBaseURL(reply.base_urls)
    if(!Array.isArray(reply?.keys))return reply
    const date=value=>new Date(value).toLocaleDateString()
    return {...reply,keys:reply.keys.map(key=>({...key,
     created_display:date(key.created_at),expires_display:key.expires_at?date(key.expires_at):'',
    }))}
   }catch(failure){
    const owner=failure?.status===401&&failure.message?.startsWith('API key owner is')
    throw {status:failure?.status,code:owner?'KEY_OWNER_UNAVAILABLE':failure?.code,session:!owner&&isSessionError(failure)}
   }
  },
  receive(state){
   const input=dialog.querySelector('[data-private-input]')
   if(input&&input.value!==(state.supplied??''))input.value=state.supplied??''
   if(!state.open&&dialog.open)dialog.close()
   if(!ready){
    ready=true
    if(queued!==undefined)queueMicrotask(()=>open(queued))
   }
  },
  notify(name,value){if(name==='diagnostic')recordDiagnostic(value,'api_key_management')},
  failed(){dialog.close()},
 })
 return {localize:view.localize,dispose(){
  window.removeEventListener('vscheduler:model-key',requested)
  dialog.removeEventListener('cancel',cancel)
  view.dispose()
  trigger.remove()
  dialog.remove()
 }}
}

export function mountAuto(parent,env){
 let abort
 const view=mountView(parent,'auto_routing',{
  translate:env.translate,detailErrors:true,
  async request(path,body,method){
   try{return await gatewayRequest(path,body,method)}
   catch(error){throw displayError(error)}
  },
  notify(name,value){
   if(name==='abort')abort?.abort()
   if(name==='model-key')window.dispatchEvent(new CustomEvent('vscheduler:model-key',{detail:value}))
   if(name==='run')void run(value)
  },
 })
 async function run(spec){
  abort=new AbortController()
  const current=abort
  try{
   const response=await authenticatedFetch(apiBases(location.pathname).gateway+spec.path,{
    method:'POST',headers:spec.headers,body:JSON.stringify(spec.body),signal:current.signal,
   },{token:async()=>await getVOSBearerToken()||localStorage.getItem('v-router-key')||null,clearToken:clearCachedVOSBearerToken})
   if(!response.ok)await jsonResponse(response)
   if(!spec.actual){
    view.dispatch({type:'decision',value:await jsonResponse(response)})
    return
   }
   view.dispatch({type:'actual-start',value:response.headers.get('x-vscheduler-auto-model')||''})
   if(!spec.stream||!response.body){
    view.dispatch({type:'actual-fragment',value:JSON.stringify(await jsonResponse(response),null,2)})
    return
   }
   const reader=response.body.getReader(),decoder=new TextDecoder()
   try{
    for(;;){
     const next=await reader.read()
     const text=next.done?decoder.decode():decoder.decode(next.value,{stream:true})
     if(text)view.dispatch({type:'actual-fragment',value:text})
     if(next.done)break
    }
   }finally{reader.releaseLock()}
  }catch(error){
   view.dispatch({type:'run-failed',value:userErrorMessage(error)})
  }finally{
   if(abort===current){abort=undefined;view.dispatch({type:'run-end'})}
  }
 }
 return {...view,dispose(){abort?.abort();view.dispose()}}
}

export function mountDocs(parent,env){
 const view=mountView(parent,'scheduler_docs',{
  request:async path=>jsonResponse(await retryReadFetch(env.apiBase+path,{cache:'no-store'})),
  translate:env.translate,pollMs:4000,
  context:()=>({active:env.docActive(),transfer:env.docMode()==='weight-transfer',base:env.apiBase,locale:env.locale(),
   origin:location.origin,guide,operation:env.docOperation(),operation_revision:env.docRevision()}),
 },'scheduler-docs','文档加载失败')
 const online=()=>{if(env.docActive())view.dispatch({type:'poll'})}
 window.addEventListener('online',online)
 return {...view,dispose(){window.removeEventListener('online',online);view.dispose()}}
}

export function mountManagedNodes(parent,env){
 return mountView(parent,'managed_nodes',{
  request:env.request,translate:key=>key,pollMs:2500,errorFlags:authFlags,
  context:()=>({visible:env.managedVisible(),locale:env.locale(),now:Date.now()}),
  notify(name,value){
   if(name==='session')recordDiagnostic('AUTH_REQUEST_REJECTED','managed_nodes')
   else if(name==='deploy')env.deployNode(value)
  },
 },'managed-node-view','无法加载 SSH 节点管理。')
}
export function mountBackends(parent,env){
 return mountView(parent,'application_backends',{
  request:env.request,translate:env.translate,pollMs:4500,errorMessage:userErrorMessage,errorFlags:authFlags,
  context:event=>event.type==='new'?{request_key:crypto.randomUUID?.()??randomKey()}:undefined,
  notify(name){
   if(name==='api')env.showApi('POST /backend-deployments')
   else if(name==='session')recordDiagnostic('AUTH_REQUEST_REJECTED','application_backends')
  },
 },'application-backend-view')
}
export function mountRemoteOllama(parent,env){
 return mountView(parent,'remote_ollama',{
  request:env.request,translate:env.translate,pollMs:6500,errorMessage:userErrorMessage,errorFlags:authFlags,
  context:()=>({original:env.deploymentTarget()}),
  notify(name){
   if(name==='api')env.showApi('GET /ollama-nodes')
   if(name==='models')env.openPage('models')
   if(name==='return')env.selectNodeTab('nodes')
  },
 },'remote-ollama-view')
}
export function mountNodeManagement(parent,env,tab){
 if(tab==='integrations'){
  const integrations=mountView(parent,'application_integrations',{
   async request(path,body,method){
    try{return await env.request(path,body,method)}
    catch(error){throw path==='integrations'&&isTemporaryReadFailure(error)?new Error(''):displayError(error)}
   },
   notify(name,value){if(name==='start-tokens')integrations.dispatch({type:'tokens',value:{target:value,key:randomKey(32),execution_token:randomKey(32)}})},
   detailErrors:true,translate:env.translate,pollMs:5000,
  })
  return integrations
 }
 return mountView(parent,'node_management',{
  request:env.request,translate:env.translate,pollMs:5000,dateLocale:env.locale,errorMessage:userErrorMessage,errorFlags:authFlags,
  context:()=>({nodes:env.nodes(),now:Date.now(),...timestamps(env.nodes())}),
  notify(name){if(name==='refresh')env.refresh();else if(name==='inference')env.openPage('inference')},
 },'controller-node-view')
}

function mountActivity(parent,env){
 let nodes=[]
 const queue=mountView(parent,'inference_queue',{
  request:gatewaySession,translate:env.translate,pollMs:2500,context:()=>({enabled:env.connected()&&!env.demo()}),
 })
 const view=mountView(parent,'scheduling_activity',{
  async request(path){
   try{
    const data=await env.request(path)
    if(path.startsWith('tasks/status?'))return data
    if(path==='statistics')return data?{...data,window:{...data.window,until_ms:Date.parse(data.window.until)}}:null
    const items=data?.items??[]
    nodes=items.flatMap(item=>[item.node_id,...(item.placements??[]).map(part=>part.node_id)])
    return {...data,items:items.map(item=>({...item,createdMs:Date.parse(item.created_at),
     releasedMs:item.released_at?Date.parse(item.released_at):null}))}
   }catch(error){throw {session:isSessionError(error)}}
  },
  translate:env.translate,pollMs:2500,
  context:()=>({connected:env.connected(),demo:env.demo(),now:Date.now(),names:Object.fromEntries(nodes.map(id=>[id,env.nodeName(id)]))}),
  receive(){
   const dates=view.host.querySelectorAll('time[data-local-ms]')
   if(!dates.length)return
   const format=new Intl.DateTimeFormat(env.locale(),detailedDate)
   for(const date of dates){
    const value=Number(date.dataset.localMs)
    date.textContent=Number.isFinite(value)?format.format(value):'—'
    if(Number.isFinite(value)&&!date.dateTime)date.dateTime=new Date(value).toISOString()
   }
  },
  notify(name,value){if(name==='expired')recordDiagnostic('AUTH_REQUEST_REJECTED',value)},
 },'scheduling-activity')
 parent.prepend(view.element)
 return {localize(){queue.localize();view.localize()},dispose(){view.dispose();queue.dispose()}}
}

export function mountResourceBoard(parent,env){
 const queue=addElement(parent),activity=addElement(parent),pool=addElement(parent)
 let filters,pending,history
 const context=(region,event)=>({
  region,tasks:env.tasks(),nodes:env.nodes(),reservations:env.reservations(),
  connected:env.connected(),demo:env.demo(),busy:env.busy(),setup_error:Boolean(env.setupError()),
  selected:env.selected()?.task_id,delete_task:env.deleting(),cursor:env.cursor(),
  now:Date.now(),filters,pending,...timestamps(env.nodes(),env.tasks().map(task=>task.created_at)),
  request_key:event.type==='retry'?(crypto.randomUUID?.()??randomKey()):undefined,
 })
 function notify(name,value){
  if(name==='task_action')tasks.dispatch(value)
  else env.resourceAction(name,value)
 }
 const shared={request:env.request,translate:env.translate,notify,dateLocale:env.locale,dateFormat,errorMessage:userErrorMessage,errorFlags:authFlags}
 const hardware=mountView(pool,'resource_board',{...shared,context:event=>context('pool',event)},'resource-pool')
 const tasks=mountView(queue,'resource_board',{
  // Focusing the VOS iframe starts a refresh between pointerdown and click.
  // Update just the two load controls so a busy transition keeps the click target.
  ...shared,context:event=>({...context('queue',event),busy:false}),
  receive(current){
   for(const button of queue.querySelectorAll('button[data-action="refresh"],button[data-action="more"]'))button.disabled=env.busy()
   const online=env.connected()||env.demo()
   pool.hidden=online&&current.tab!=='pool'
   activity.hidden=!online||current.tab!=='activity'
   const changed=JSON.stringify([filters,pending])!==JSON.stringify([current.filters,current.pending])
   filters=current.filters
   pending=current.pending
   if(changed){hardware.dispatch({type:'context'});env.invalidate()}
  },
 },'resource-queue')
 function localize(){
  if(env.connected()||env.demo()){history??=mountActivity(activity,env);history.localize()}
  else if(history){history.dispose();history=undefined}
  hardware.dispatch({type:'context'})
  tasks.dispatch({type:'context'})
 }
 localize()
 return {localize,action:value=>tasks.dispatch(value),pendingTask:id=>pending?.[id]===true,
  dispose(){hardware.dispose();tasks.dispose();history?.dispose();pool.remove();activity.remove();queue.remove()}}
}

export function mountTaskDetail(parent,env){
 let version=env.selected()?.version
 const view=mountView(parent,'task_detail',{
  async request(path){
   const value=await env.request(path)
   const entries=Array.isArray(value)?value:Array.isArray(value?.items)?value.items:[value]
   const times={}
   for(const entry of entries)for(const stamp of [entry?.created_at,entry?.stopped_at]){
    if(typeof stamp==='string')times[stamp]=Date.parse(stamp)
   }
   return {value,times}
  },
  translate:env.translate,pollMs:2500,dateLocale:env.locale,dateFormat:detailedDate,
  context:()=>{
   const task=env.selected()
   return {task,nodes:env.nodes(),demo:env.demo(),busy:env.taskPending(task?.task_id),now:Date.now(),
    times:task?{[task.created_at]:Date.parse(task.created_at)}:{}}
  },
  notify:env.taskAction,
 },'task-detail-view')
 const escape=event=>{if(event.key==='Escape')view.dispatch({type:'close'})}
 window.addEventListener('keydown',escape)
 return {...view,localize(){
  const next=env.selected()?.version
  view.dispatch({type:version===next?'localize':'changed'})
  version=next
 },dispose(){window.removeEventListener('keydown',escape);view.dispose()}}
}

export function mountModelHub(parent,env,docsOnly=false){
 const panel=addElement(parent,'div','model-hub')
 let tab=docsOnly?'guide':env.targetService()?'runtime':'models'
 let draft, lifecycle, layout
 let notice=''
 const t=env.modelHubTranslate
 const active=()=>({enabled:tab==='models'})
 const nav=docsOnly?null:mountView(panel,'model_hub_tabs',{translate:t,context:()=>({tab}),notify(name,value){if(name==='tab')select(value)}})
 const noticeHost=addElement(panel,'p','hub-notice')
 noticeHost.setAttribute('role','status')
 noticeHost.hidden=true
 const inventory=docsOnly?null:mountView(panel,'model_inventory',{
  request:namespace(schedulerRequest,'scheduler:',modelHubRequest),translate:t,context:active,errorMessage:userErrorMessage,errorFlags:authFlags,
  notify(name,value){
   if(name==='tab')select(value)
   if(name==='export_weights'){import('./backup.js').then(m=>m.exportWeights(env,value))}
   if(name==='append'){
    draft={source:value.source,model_id:value.model_id.replace(/^(hf|ms):\/\//,''),display_name:value.name,generation:(draft?.generation??0)+1}
    select('pull')
   }
  },
 },'model-inventory')
 const downloads=docsOnly?null:mountView(panel,'model_downloads',{
  request:modelHubRequest,translate:t,pollMs:3000,errorMessage:userErrorMessage,context:()=>({tab,draft}),
  notify(name,value){
   if(name!=='complete'&&name!=='notice')return
   notice=t(value.notice)+(value.value??'')
   if(value.tab)select(value.tab)
   else draw()
  },
 },'model-downloads')
 const runtime=docsOnly?null:mountView(panel,'model_runtime',{
  request:namespace(gatewayRequest,'gateway:',modelHubRequest),translate:t,pollMs:3000,errorMessage:userErrorMessage,errorFlags:authFlags,
  context:()=>({enabled:tab==='runtime',target:env.targetService()}),
  notify(name){if(name==='focused')env.clearTargetService()},
 },'model-runtime')
 const references=docsOnly?null:mountView(panel,'model_references',{
  request:modelHubRequest,translate:t,errorMessage:userErrorMessage,context:()=>({enabled:tab==='references'}),
 },'model-references')
 const guideView=docsOnly?mountView(panel,'model_hub_guide',{
  request:modelHubRequest,translate:t,pollMs:5000,context:()=>({base:modelHubBase,hostname:location.hostname}),
 },'model-hub-guide-host'):null
 let locale=env.locale()
 function draw(){
  noticeHost.textContent=notice
  noticeHost.hidden=!notice
  nav?.localize()
  if(inventory){inventory.element.hidden=tab!=='models';inventory.localize()}
  downloads?.localize()
  if(runtime){runtime.element.hidden=tab!=='runtime';runtime.dispatch({type:'context'})}
  if(references){references.element.hidden=tab!=='references';references.localize()}
  if(tab==='lifecycle'){lifecycle??=mountLifecycle(panel,env,t);lifecycle.localize()}
  else if(lifecycle){lifecycle.dispose();lifecycle=undefined}
  if(tab==='layout'){layout??=mountView(panel,'weight_layout',{translate:t,notify(name){if(name==='weightDocs')env.weightDocs()}});layout.localize()}
  else if(layout){layout.dispose();layout=undefined}
  guideView?.localize()
 }
 function select(value){
  const previous=tab
  tab=value
  draw()
  if(previous!==tab&&tab==='models')inventory?.refresh()
  if(previous!==tab&&tab==='references')references?.refresh()
 }
 draw()
 return {localize(){
  if(locale!==env.locale()){notice='';locale=env.locale()}
  if(env.targetService()&&tab!=='runtime')select('runtime')
  else draw()
 },dispose(){
  for(const view of [nav,inventory,downloads,runtime,references,lifecycle,layout,guideView])view?.dispose()
  panel.remove()
 }}
}

function mountLifecycle(parent,env,translate){
 let models=[],upstreams=[],scope
 const view=mountView(parent,'model_lifecycle',{
  request:gatewayRequest,translate,pollMs:5000,errorMessage:userErrorMessage,
  context(event){
   if(event.type==='loaded'&&event.ok&&Array.isArray(event.value)){
    const [lifecycle,,sources,identity]=event.value
    models=[...(lifecycle.upstream_models??[]),...(lifecycle.items??[]).flatMap(item=>item.deployments??[])]
    upstreams=sources.upstreams??[]
    scope=modelTestScope(apiBases(location.pathname).gateway,identity)
   }
   const locations=Object.fromEntries(upstreams.map(source=>[source.id,executionLocation(source,location.hostname)]))
   const tests=Object.fromEntries(models.flatMap(({upstream_id,native_model})=>{
    const result=lastModelTest(scope,upstream_id,native_model)
    return result?[[JSON.stringify([upstream_id,native_model]),{
     label:resultLabels[result.outcome],time:new Date(result.at).toLocaleString(),host:result.host,
    }]]:[]
   }))
   return {locations,tests}
  },
 })
 const update=()=>view.dispatch({type:'evidence'})
 window.addEventListener('vscheduler:model-test',update)
 return {...view,dispose(){window.removeEventListener('vscheduler:model-test',update);view.dispose()}}
}

export function mountRuntime(parent,env,kind){
 const panel=addElement(parent,'section','runtime-workspace')
 let content,state
 const initialRoute=()=>new URLSearchParams(location.search).get('view')||''
 const health=mountView(panel,'runtime_workspace',{
  async request(path){
   try{return await env.request(path)}
   catch(error){if(isRuntimeAuthError(error))throw {session:true};throw error}
  },
  translate:env.translate,pollMs:5000,detailErrors:true,
  context:()=>({kind,images:env.page()==='images',recovering:env.sessionStale(),route:initialRoute()}),
  receive(value){state=value;update()},
  notify(name,value){
   if(name==='nodes')env.openPage('nodes')
   if(name==='images')env.setPage('images')
   if(name==='runtime')env.setPage('inference')
   if(name==='navigate'){
    const url=new URL(location.href)
    url.searchParams.set('view',value)
    if(url.href!==location.href)history.pushState(history.state,'',url)
   }
   if(name==='session-restored'){
    // Keep the mounted editor and log reader. Resume read polling only.
    if(kind==='inference'&&(routeKey==='/runs'||routeKey.startsWith('/runs/')||!routeKey))
     content?.dispatch({type:'poll'},true)
    else content?.refresh()
   }
  },
 })
 const container=addElement(panel)
 container.dataset.readingAnchor='runtime-content'
 const acceptAuth=()=>health.dispatch({type:'authentication'})
 const inference=runtimeTransport('inference',acceptAuth)
 const registry=runtimeTransport('image-hub',acceptAuth)
 const settingsKey='image-hub.registry-ip'
 const savedAddress=()=>{try{return localStorage.getItem(settingsKey)||''}catch{return ''}}
 let routeKey='',repository=new URLSearchParams(location.search).get('repository')||''
 function mountContent(){
  if(kind==='image-hub'){
   return mountView(container,'image_hub',{
    request:registry.request,upload:registry.upload,translate:env.translate,detailErrors:true,pollMs:1500,dateLocale:env.locale,
    context:()=>({locale:env.locale(),host:location.hostname,repository,
     saved_ip:savedAddress(),script:new URL('./image-hub/image-hub.sh',location.href).href}),
    notify(name,value){
     if(name==='save_ip'){try{localStorage.setItem(settingsKey,String(value))}catch{}}
     if(name==='route'){
      repository=String(value||'')
      const url=new URL(location.href)
      if(repository)url.searchParams.set('repository',repository)
      else url.searchParams.delete('repository')
      if(url.href!==location.href)history.pushState(history.state,'',url)
     }
    },
   },'embedded-image-hub')
  }
  const route=state.route||'/runs'
  const first=route.split('/')[1]
  const path=route.split('/').slice(2).join('/')
  let id
  try{id=decodeURIComponent(path)||undefined}catch{}
  const operation={settings:'inference_settings',cards:'inference_cards',plaza:'inference_cards',nodes:'inference_nodes',
   runs:id?'inference_detail':'inference_deployments'}[first]||'inference_deployments'
  return mountView(container,operation,{
   request:(path,...args)=>path==='scheduler:inference/images/catalog'?env.request('inference/images/catalog'):namespace(registry.request,'image-hub:',inference.request)(path,...args),upload:inference.upload,stream:inference.stream,
   translate:env.translate,detailErrors:true,pollMs:4000,dateLocale:env.locale,
   context:()=>({locale:env.locale(),id,host:location.hostname,operation:first==='plaza'?'inference_plaza':operation}),
   notify(name,value){
    if(name==='route')health.dispatch({type:'open',value})
    if(name==='weights')env.openPage('model-hub')
    if(name==='images')env.openPage('image-hub')
    if(name==='nodes')env.openPage('nodes')
   },
  },'embedded-inference')
 }
 function update(){
  if(!state?.started)return
  const route=kind==='image-hub'?'registry':state.route
  if(!content||route!==routeKey){
   content?.dispose()
   routeKey=route
   content=mountContent()
  }
  // An unavailable poll should not collapse an already mounted workspace.
  container.hidden=env.page()==='images'
  container.inert=state.health==='unavailable'
  container.classList.toggle('runtime-stale',container.inert)
 }
 const restore=()=>{
  if(kind==='inference')health.dispatch({type:'frame-route',value:initialRoute()})
  else{
   repository=new URLSearchParams(location.search).get('repository')||''
   content?.dispatch({type:'repository',value:repository})
  }
 }
 const wake=()=>{
  if(!document.hidden&&state?.health==='session')health.dispatch({type:'poll'})
 }
 window.addEventListener('online',wake)
 window.addEventListener('focus',wake)
 document.addEventListener('visibilitychange',wake)
 window.addEventListener('popstate',restore)
 return {localize(){health.dispatch({type:'context'});content?.localize();update()},
  dispose(){
   window.removeEventListener('popstate',restore)
   window.removeEventListener('online',wake)
   window.removeEventListener('focus',wake)
   document.removeEventListener('visibilitychange',wake)
   health.dispose()
   content?.dispose()
   inference.dispose()
   registry.dispose()
   panel.remove()
  }}
}
