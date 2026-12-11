<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { mountRustView } from './rust-view'
import { apiBases, jsonResponse, retryReadFetch } from './http-client.js'
import { isRuntimeAuthError, withRuntimeToken } from './vos-auth'

const props=defineProps<{locale:string; t:(label:string)=>string}>()
const emit=defineEmits<{authentication:[]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
const root=apiBases(location.pathname).scheduler+'image-hub/runtime/'
const storageKey='image-hub.registry-ip'
let view:ReturnType<typeof mountRustView>|undefined
let activeUpload:XMLHttpRequest|undefined
let repository=readRepository()

function readRepository(){return new URLSearchParams(location.search).get('repository')||''}
function restoreRepository(){
 repository=readRepository()
 view?.dispatch({type:'repository',value:repository})
}

function savedAddress(){
 try{return localStorage.getItem(storageKey)||''}catch{return ''}
}
function checkResponse(envelope:unknown){
 const payload=envelope as {code?:string|number;category?:string;msg?:string;data?:unknown}
 if(payload?.code!==0)throw Object.assign(
  new Error(payload?.msg||payload?.category||props.t('操作未完成，请刷新后重试。')),
  {code:payload?.code},
 )
 return payload.data
}
async function request(path:string,body?:unknown,method='GET'){
 try{
  return await withRuntimeToken(async token=>{
   const headers=new Headers({Authorization:'Bearer '+token})
   if(body!==undefined)headers.set('Content-Type','application/json')
   const response=await retryReadFetch(root+path,{
    method,headers,body:body===undefined?undefined:JSON.stringify(body),cache:'no-store',
   })
   return checkResponse(await jsonResponse(response))
  },method==='GET')
 }catch(error){
  if(isRuntimeAuthError(error))emit('authentication')
  throw error
 }
}
async function upload(path:string,body:FormData,progress:(percent:number)=>void){
 try{
  return await withRuntimeToken(token=>new Promise((resolve,reject)=>{
   const xhr=new XMLHttpRequest()
   activeUpload=xhr
   xhr.open('POST',root+path)
   xhr.setRequestHeader('Authorization','Bearer '+token)
   xhr.responseType='json'
   xhr.upload.onprogress=event=>{
    if(event.lengthComputable&&event.total>0)progress(Math.round(event.loaded*100/event.total))
   }
   xhr.onload=()=>{
    if(xhr.status<200||xhr.status>=300){
     reject(Object.assign(new Error(xhr.response?.msg||'HTTP '+xhr.status),{status:xhr.status,code:xhr.response?.code}))
     return
    }
    try{resolve(checkResponse(xhr.response))}catch(error){reject(error)}
   }
   xhr.onerror=()=>reject(new Error('Image archive upload failed'))
   xhr.onabort=()=>reject(new Error('Image archive upload canceled'))
   xhr.onloadend=()=>{if(activeUpload===xhr)activeUpload=undefined}
   xhr.send(body)
  }),false)
 }catch(error){
  if(isRuntimeAuthError(error))emit('authentication')
  throw error
 }
}
function start(){
 if(!host.value)return
 failed.value=false
 view?.dispose()
 view=mountRustView(host.value,'image_hub',{
  request,upload,translate:props.t,detailErrors:true,pollMs:1500,dateLocale:()=>props.locale,
  dateFormat:{year:'numeric',month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',second:'2-digit'},
  context:()=>({
   locale:props.locale,host:location.hostname,repository,saved_ip:savedAddress(),
   script:new URL('./image-hub/image-hub.sh',location.href).href,
  }),
  notify(name,value){
   if(name==='save_ip'){try{localStorage.setItem(storageKey,String(value))}catch{/* storage can be unavailable */}}
   if(name==='route'){
    repository=String(value||'')
    const url=new URL(location.href)
    if(repository)url.searchParams.set('repository',repository)
    else url.searchParams.delete('repository')
    if(url.href!==location.href)history.pushState(history.state,'',url)
   }
  },
  failed:()=>{failed.value=true},
 })
}
onMounted(()=>{start();window.addEventListener('popstate',restoreRepository)})
onBeforeUnmount(()=>{
 window.removeEventListener('popstate',restoreRepository)
 view?.dispose()
 activeUpload?.abort()
})
watch(()=>props.locale,()=>view?.localize())
defineExpose({refresh:()=>view?.refresh()})
</script>

<template>
 <p v-if="failed" role="alert">{{t('加载失败')}} <button type="button" class="quiet" @click="start">{{t('重试')}}</button></p>
 <div ref="host" class="embedded-image-hub"></div>
</template>

<style scoped>
.embedded-image-hub :deep(.registry-actions),.embedded-image-hub :deep(.registry-address){
 display:flex;flex-wrap:wrap;gap:8px;align-items:center
}
.embedded-image-hub :deep(.registry-address){margin:14px 0;padding:12px;background:#f2f7f8;border-radius:8px}
.embedded-image-hub :deep(.registry-address label){display:flex;align-items:center;gap:8px}
.embedded-image-hub :deep(.registry-address small){flex-basis:100%}
.embedded-image-hub :deep(.registry-search){display:flex;align-items:center;gap:10px;margin-bottom:14px}
.embedded-image-hub :deep(.registry-search input){width:min(360px,70%)}
.embedded-image-hub :deep(.registry-table){overflow:auto}
.embedded-image-hub :deep(.registry-table table){width:100%;border-collapse:collapse}
.embedded-image-hub :deep(.registry-table :is(th,td)){text-align:left;vertical-align:top;padding:10px;border-bottom:1px solid #dce6e9}
.embedded-image-hub :deep(.registry-table th small){display:block;margin-top:4px}
.embedded-image-hub :deep(.registry-dialog){
 width:min(780px,calc(100vw - 32px));max-height:calc(100dvh - 48px);padding:20px;border:1px solid #dce6e9;border-radius:14px
}
.embedded-image-hub :deep(.registry-dialog::backdrop){background:#1028386b}
.embedded-image-hub :deep(.registry-dialog header){display:flex;justify-content:space-between;align-items:center;margin-bottom:12px}
.embedded-image-hub :deep(.registry-dialog fieldset),.embedded-image-hub :deep(.registry-fields){
 display:grid;gap:10px;padding:0;margin:0 0 12px;border:0
}
.embedded-image-hub :deep(.registry-dialog label){display:grid;gap:4px}
.embedded-image-hub :deep(.registry-dialog input[type=checkbox]){width:auto}
.embedded-image-hub :deep(.registry-task){border:1px solid #dce6e9;border-radius:8px;padding:12px;margin-bottom:10px}
.embedded-image-hub :deep(.registry-dialog pre){white-space:pre-wrap;overflow-wrap:anywhere;max-height:32vh;overflow:auto}
</style>
