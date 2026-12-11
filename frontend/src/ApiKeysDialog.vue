<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {gatewayRequest} from './gateway-client'
import {lanBaseURL} from './http-client.js'
import {isSessionError,recordDiagnostic} from './diagnostics.js'
import {mountRustView} from './rust-view'

const props=defineProps<{t:(text:string)=>string,locale:string}>()
const dialog=ref<HTMLDialogElement>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
let loaded=false
let pending:string|undefined

async function request(path:string,body?:unknown,method?:string){
 try{
  const reply=await gatewayRequest(path,body,method,true)
  if(path==='/api/v1/status')return lanBaseURL(reply.base_urls)
  if(Array.isArray(reply?.keys)){
   const date=(value:string)=>new Date(value).toLocaleDateString()
   return {...reply,keys:reply.keys.map((key:{created_at:string,expires_at?:string})=>({
    ...key,created_display:date(key.created_at),expires_display:key.expires_at?date(key.expires_at):'',
   }))}
  }
  return reply
 }catch(error){
  const failure=error as {status?:number,message?:string,code?:string}
  const owner=failure.status===401&&failure.message?.startsWith('API key owner is')
  throw {status:failure.status,code:owner?'KEY_OWNER_UNAVAILABLE':failure.code,session:!owner&&isSessionError(error)}
 }
}
function open(target=''){
 if(dialog.value?.open)return
 if(!loaded){pending=target;return}
 view?.dispatch({type:'open',value:target})
 dialog.value?.showModal()
}
function close(){view?.dispatch({type:'close'})}
function requested(event:Event){open((event as CustomEvent<string>).detail)}
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'api_keys',{
  request,translate:props.t,pollMs:2500,context:()=>({default_lan:lanBaseURL()}),
  receive(value){
   const state=value as {open?:boolean,supplied?:string}
   const input=host.value?.querySelector<HTMLInputElement>('[data-private-input]')
   if(input&&input.value!==(state.supplied??''))input.value=state.supplied??''
   if(!state.open)dialog.value?.close()
   if(!loaded){
    loaded=true
    const queued=pending
    pending=undefined
    if(queued!==undefined)queueMicrotask(()=>{if(view)open(queued)})
   }
  },
  notify(name,value){if(name==='diagnostic'&&typeof value==='string')recordDiagnostic(value,'api_key_management')},
  failed:()=>{failed.value=true;dialog.value?.close()},
 })
 window.addEventListener('vscheduler:model-key',requested)
})
onUnmounted(()=>{
 view?.dispose()
 view=undefined
 window.removeEventListener('vscheduler:model-key',requested)
})
watch(()=>props.locale,()=>view?.localize())
</script>

<template>
 <button type="button" class="quiet" @click="open()">API Key</button>
 <p v-if="failed" role="alert">{{t('加载失败')}}</p>
 <dialog ref="dialog" class="keys-dialog" @cancel.prevent="close"><div ref="host"/></dialog>
</template>

<style scoped>

.keys-dialog{width:min(760px,calc(100vw - 32px));max-height:85vh;overflow:auto;border:1px solid #dce5ef;border-radius:16px;padding:24px;box-sizing:border-box;color:#21354d;background:white;box-shadow:0 20px 80px #18293b33}.keys-dialog::backdrop{background:#16263c66}
.keys-dialog :deep(.title),.keys-dialog :deep(.actions),.keys-dialog :deep(.tabs),.keys-dialog :deep(.key-row){display:flex;align-items:center;gap:12px;flex-wrap:wrap}
.keys-dialog :deep(.title),.keys-dialog :deep(.key-row){justify-content:space-between}
.keys-dialog :deep(.title h2){margin:0}
.keys-dialog :deep(.title button){font-size:24px}
.keys-dialog :deep(p){line-height:1.65;color:#5c7189}
.keys-dialog :deep(.tabs){border-bottom:1px solid #e6ecf3;padding-bottom:12px}
.keys-dialog :deep(.tabs [aria-pressed=true]){background:#e4f3f3;color:#087d86}
.keys-dialog :deep(form){display:flex;gap:12px;align-items:end;flex-wrap:wrap}
.keys-dialog :deep(form p){flex-basis:100%}
.keys-dialog :deep(label){display:flex;flex-direction:column;gap:7px;margin:12px 0}
.keys-dialog :deep(input),.keys-dialog :deep(select){min-width:180px;max-width:100%;padding:9px;border:1px solid #ccd9e5;border-radius:8px;background:white;color:inherit}
.keys-dialog :deep(form>button){margin-bottom:12px}
.keys-dialog :deep(.new-secret){margin:18px 0;background:#eef8f7;border:1px solid #acd9d4;padding:16px;border-radius:10px}
.keys-dialog :deep(.new-secret code){display:block;overflow-wrap:anywhere;margin:12px 0;user-select:all}
.keys-dialog :deep(.key-row){padding:14px 0;border-top:1px solid #e6ecf3}
.keys-dialog :deep(.key-row code),.keys-dialog :deep(.key-row small){display:block;margin-top:5px;color:#64778c;overflow-wrap:anywhere}
.keys-dialog :deep(details){margin:16px 0}
.keys-dialog :deep(summary){cursor:pointer}
.keys-dialog :deep(.connection-fields){grid-template-columns:auto minmax(0,1fr);align-items:center}
.keys-dialog :deep(.connection-fields dd){display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.keys-dialog :deep(.connection-fields code){max-width:100%;margin:0}
</style>
