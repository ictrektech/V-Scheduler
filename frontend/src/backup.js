import {authenticatedFetch,jsonResponse} from './http-client.js'
import {getVOSBearerToken,clearCachedVOSBearerToken} from './vos-auth.js'

const bytes=n=>{const k=Math.min(4,Math.floor(Math.log(Math.max(1,n))/Math.log(1024)));return (n/1024**k).toFixed(k?1:0)+' '+['B','KiB','MiB','GiB','TiB'][k]}
function el(parent,tag,text,props={}){
 const node=document.createElement(tag)
 if(text!=null)node.textContent=text
 Object.assign(node,props);parent.append(node);return node
}
const auth={token:getVOSBearerToken,clearToken:clearCachedVOSBearerToken}
export function exportWeights(env,model){
 const dialog=el(document.body,'dialog',null,{className:'vs-export'})
 const view=mountBackup(dialog,env,model)
 dialog.addEventListener('close',()=>{view.dispose();dialog.remove()},{once:true})
 dialog.showModal()
}
export function mountBackup(host,env,model=''){
 const t=(cn,en)=>env.locale().startsWith('zh')?cn:en
 const root=el(host,'section',null,{className:'vs-backup'})
 let mode=model?'export':'backup',timer,closed=false,jobId='',busy=false,folder='',files=[]
 const tabs=el(root,'div',null,{className:'vs-buttons'})
 function button(parent,title,action){const b=el(parent,'button',title,{type:'button'});b.onclick=action;return b}
 if(model){el(tabs,'strong',model);button(tabs,t('关闭','Close'),()=>host.close())}
 else{
 for(const [key,title] of [['backup',t('创建备份','Create backup')],['restore',t('恢复备份','Restore backup')]]){
 const b=button(tabs,title,()=>{mode=key;render()});b.dataset.tab=key
 }
 button(tabs,t('API 文档','API reference'),()=>env.showApi('GET /backups'))
 }
 const form=el(root,'form'),notice=el(root,'p','',{role:'status'}),transfer=el(root,'div'),results=el(root,'section'),history=el(root,'section')
 function field(parent,title,tag='input',props={}){
 const label=el(parent,'label');el(label,'span',title);return el(label,tag,null,props)
 }
 function select(parent,title,rows){
 const s=field(parent,title,'select')
 for(const [value,label] of rows)s.add(new Option(label,value))
 return s
 }
 function showError(e){notice.className='vs-failed';notice.textContent=e.message||String(e)}
 function progress(parent,name,n,total,done=false){
 const box=el(parent,'div',null,{className:'vs-line'})
 el(box,'span',name)
 const bar=el(box,'progress');bar.max=total||1
 if(done||total)bar.value=done?bar.max:n
 el(box,'small',done?'✓':total?Math.floor(n*100/total)+'% · '+bytes(n)+' / '+bytes(total):n?bytes(n):t('处理中','In progress'))
 }
 function tick(name,n,total){transfer.replaceChildren();progress(transfer,name,n,total,n===total)}
 async function download(name,dir,size){
 const url=env.apiBase+'backups/'+encodeURIComponent(name)+'?folder='+encodeURIComponent(dir)
 const handle=window.showSaveFilePicker&&window.isSecureContext&&navigator.userActivation?.isActive?await window.showSaveFilePicker({suggestedName:name}):null
 const res=await authenticatedFetch(url,{},auth)
 if(!res.ok)throw Error('HTTP '+res.status)
 let n=0
 const stream=res.body.pipeThrough(new TransformStream({transform(chunk,controller){n+=chunk.length;tick(name,n,size);controller.enqueue(chunk)}}))
 if(handle)await stream.pipeTo(await handle.createWritable())
 else{
 let blob,tmp,dirHandle
 if(navigator.storage?.getDirectory&&size>128*1024*1024){
 dirHandle=await navigator.storage.getDirectory();tmp=crypto.randomUUID()
 try{const file=await dirHandle.getFileHandle(tmp,{create:true});await stream.pipeTo(await file.createWritable());blob=await file.getFile()}
 catch(e){await dirHandle.removeEntry(tmp).catch(()=>{});throw e}
 }else blob=await new Response(stream).blob()
 const link=el(root,'a','',{href:URL.createObjectURL(blob),download:name})
 link.click();link.remove();setTimeout(()=>{URL.revokeObjectURL(link.href);if(tmp)dirHandle.removeEntry(tmp).catch(()=>{})},60000)
 }
 }
 async function upload(f){
 const {id}=await env.request('backups',{action:'upload'})
 try{
 let pos=0
 while(pos<f.size){
 const end=Math.min(f.size,pos+1024*1024)
 const res=await authenticatedFetch(env.apiBase+'backups/'+id+'?offset='+pos+'&finish='+(end===f.size),{method:'PUT',body:f.slice(pos,end)},auth)
 const {data}=await jsonResponse(res)
 if(data.offset!==end)throw Error('OFFSET_MISMATCH')
 pos=end;tick(f.name,pos,f.size)
 if(data.file)return data.file
 }
 throw Error(t('文件为空','Empty file'))
 }catch(e){await env.request('backups/'+id+'.part',undefined,'DELETE').catch(()=>{});throw e}
 }
 let saved,volume
 async function refresh(){
 const target=folder
 const data=await env.request('backups?folder='+encodeURIComponent(target))
 if(closed||target!==folder)return
 if(volume&&volume.options.length===1)for(const v of data.volumes)volume.add(new Option('/share/'+v+'/public',v))
 if(JSON.stringify(data.files)!==JSON.stringify(files)||!history.childElementCount){
 files=data.files
 if(saved){const prev=saved.value;saved.length=1;for(const f of files.filter(f=>f.name.endsWith('.vsb')))saved.add(new Option(f.name+' · '+bytes(f.bytes),f.name));saved.value=files.some(f=>f.name===prev)?prev:''}
 }
 history.replaceChildren()
 if(files.length)el(history,'h3',target?t('公共目录中的文件','Shared files'):t('应用暂存文件','Staged files'))
 for(const f of files){
 const row=el(history,'div',null,{className:'vs-buttons'})
 el(row,'span',f.name+' · '+bytes(f.bytes))
 button(row,t('下载','Download'),()=>download(f.name,target,f.bytes).catch(showError))
 if(!target)button(row,t('删除暂存','Remove'),async()=>{if(confirm(t('删除暂存文件？','Remove staged file?')))try{await env.request('backups/'+f.name,undefined,'DELETE');await refresh()}catch(e){showError(e)}})
 }
 const task=jobId?data.jobs.find(v=>v.id===jobId):data.jobs[0]
 if(!task)return
 const running=task.state==='running'
 if(running&&!jobId){jobId=task.id;setBusy(true)}
 const open=results.querySelector('details')?.open
 results.replaceChildren()
 const done=task.items.filter(v=>v.state==='done').length
 const state=running?t('进行中','Running'):task.state==='failed'?t('失败','Failed'):t('已完成','Completed')
 el(results,'h3',state+' · '+done+' / '+task.items.length)
 const details=el(results,'details',null,{open:open??false})
 el(details,'summary',t('逐项进度','Item progress'))
 for(const item of task.items){
 const row=item.state==='done'?details:results
 progress(row,item.name,item.done,item.total,item.state==='done')
 if(item.state==='failed')row.lastChild.classList.add('vs-failed')
 }
 if(task.error)el(results,'p',task.error+' · '+(task.error==='BUSY'?t('请先停止部署并等待任务完成。','Stop deployments and wait for idle workers.'):t('请核对口令、来源、空间与上方失败项。','Check the password, source, space and failed item.')),{className:'vs-failed'})
 if(task.state==='done'&&task.action==='restore')el(results,'p',t('请在 VOS 重启 V-Scheduler，补录未备份的凭据，核对节点地址后再启动部署。','Restart V-Scheduler in VOS, enter omitted credentials and verify node addresses before starting deployments.'))
 if(task.file)el(results,'p',(task.folder?'/share/'+task.folder.replace('/','/public/')+'/':t('应用暂存 · ','Staged · '))+task.file)
 if(!running&&jobId){
 jobId='';setBusy(false)
 if(task.file&&!task.folder&&task.state==='done')await download(task.file,'',files.find(f=>f.name===task.file)?.bytes||0)
 }
 }
 function setBusy(value){busy=value;for(const e of [...form.elements,...tabs.querySelectorAll('[data-tab]')])e.disabled=value}
 function render(){
 for(const b of tabs.querySelectorAll('[data-tab]'))b.setAttribute('aria-pressed',String(b.dataset.tab===mode))
 form.replaceChildren();notice.textContent='';folder='';files=[];history.replaceChildren();saved=null
 const restore=mode==='restore'
 el(form,'p',model?t('导出当前权重为未加密 TAR 文件，仅包含此模型。','Export this model alone as an unencrypted TAR file.'):restore?t('仅恢复可信的加密包。停止部署和任务后操作。恢复将覆盖同名配置，包内可能含可执行脚本。','Use trusted encrypted archives only. Stop deployments and tasks first. Matching settings are replaced and scripts may be included.'):t('包含节点、模型上游、路由、策略、部署、卡片、个人和模型 Key 等配置。默认仅记录大文件来源。','Includes nodes, upstreams, routes, policies, deployments, cards, personal and model keys. Large assets default to references.'))
 const grid=el(form,'div',null,{className:'vs-grid'})
 volume=select(grid,restore?t('读取位置','Read from'):t('保存位置','Save to'),[['',restore?t('本地上传 / 应用暂存','Upload / staged files'):t('下载到本地','Download locally')]])
 const sub=field(grid,t('公共目录下的子目录','Public subfolder'),'input',{value:'V-Scheduler'})
 sub.parentElement.hidden=true
 const file=restore?field(grid,t('本地备份包','Local archive'),'input',{type:'file',accept:'.vsb'}):null
 if(restore)saved=select(grid,t('或选择已有备份包','Or choose an archive'),[['',t('选择 .vsb 文件','Select a .vsb file')]])
 function change(){folder=volume.value?volume.value+(sub.value.trim()?'/'+sub.value.trim():''):'';sub.parentElement.hidden=!folder;if(file){file.value='';file.parentElement.hidden=!!folder;saved.length=1}files=[];refresh().catch(showError)}
 volume.onchange=sub.onchange=change
 const save=[['reference',t('仅记录来源','References only')],['bundle',t('打包文件','Include files')]]
 const load=[['archive',t('优先使用包内文件，缺失时联网下载','Prefer archive, download if absent')],['online',t('忽略包内文件，重新下载','Download from source')],['skip',t('跳过','Skip')]]
 let weights,images,password,up,node,repeat
 if(!model){
 weights=select(grid,t('模型权重','Model weights'),restore?load:save)
 images=select(grid,t('推理镜像','Inference images'),restore?[...load,['host',t('从主节点宿主机导入','Import from primary host')]]:save)
 password=field(grid,t('备份口令（至少 12 个字符）','Archive password (12+ characters)'),'input',{type:'password',required:true,minLength:12,autocomplete:'new-password'})
 if(!restore){
 repeat=field(grid,t('再次输入口令','Confirm password'),'input',{type:'password',required:true,autocomplete:'new-password'})
 const credentials=el(form,'div',null,{className:'vs-credentials'})
 up=field(credentials,t('包含上游凭据','Include upstream credentials'),'input',{type:'checkbox',checked:true})
 node=field(credentials,t('包含节点登录密码和私钥','Include node passwords and private keys'),'input',{type:'checkbox',checked:true})
 }
 el(form,'small',t('请单独保管口令，遗失无法恢复。自定义脚本和环境变量可能含敏感值。离线恢复请打包两类文件，并预留暂存空间。','Keep the password separately. It cannot be recovered. Scripts and environment variables may contain secrets. Include both asset types for offline use and allow staging space.'))
 }
 el(form,'button',model?t('导出权重','Export weights'):restore?t('验证并恢复','Verify and restore'):t('开始备份','Start backup'),{type:'submit',className:'primary'})
 form.onsubmit=async e=>{
 e.preventDefault();if(busy)return
 if(repeat&&password.value!==repeat.value)return showError(Error(t('两次口令不同','Passwords do not match')))
 if(restore&&(!file.files.length===!saved.value))return showError(Error(t('请选择一个文件来源','Choose one archive source')))
 if(restore&&!confirm(t('确定用此包恢复配置和文件？请先备份当前环境。','Restore these settings and files? Back up the current environment first.')))return
 setBusy(true);notice.textContent='';transfer.replaceChildren()
 try{
 const body={action:mode,folder,model}
 if(!model)Object.assign(body,{password:password.value,images:images.value,weights:weights.value})
 if(restore)Object.assign(body,{file:file.files.length?await upload(file.files[0]):saved.value,confirm:true})
 else if(!model)Object.assign(body,{node_credentials:node.checked,upstream_credentials:up.checked})
 jobId=(await env.request('backups',body)).id
 if(password)password.value=''
 if(repeat)repeat.value=''
 await refresh()
 }catch(err){if(!jobId)setBusy(false);showError(err)}
 }
 }
 render()
 async function poll(){try{await refresh()}catch(e){showError(e)}finally{if(!closed)timer=setTimeout(poll,busy?1000:5000)}}
 poll()
 return {dispose(){closed=true;clearTimeout(timer);root.remove()}}
}
