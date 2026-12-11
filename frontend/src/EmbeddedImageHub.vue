<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { mountRustView } from './rust-view'
import {runtimeTransport} from './embedded-runtime-transport'

const props=defineProps<{locale:string; t:(label:string)=>string}>()
const emit=defineEmits<{authentication:[]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
const transport=runtimeTransport('image-hub',()=>emit('authentication'))
const storageKey='image-hub.registry-ip'
let view:ReturnType<typeof mountRustView>|undefined
let repository=readRepository()

function readRepository(){return new URLSearchParams(location.search).get('repository')||''}
function restoreRepository(){
 repository=readRepository()
 view?.dispatch({type:'repository',value:repository})
}

function savedAddress(){
 try{return localStorage.getItem(storageKey)||''}catch{return ''}
}
function start(){
 if(!host.value)return
 failed.value=false
 view?.dispose()
 view=mountRustView(host.value,'image_hub',{
  request:transport.request,upload:transport.upload,translate:props.t,detailErrors:true,pollMs:1500,dateLocale:()=>props.locale,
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
 transport.dispose()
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
