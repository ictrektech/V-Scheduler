<script setup lang="ts">
import {onBeforeUnmount,onMounted,ref,watch} from 'vue'
import {mountRustView} from './rust-view'
import {runtimeTransport} from './embedded-runtime-transport'

const props=defineProps<{operation:string;id?:string;locale:string;t:(label:string)=>string}>()
const emit=defineEmits<{authentication:[];navigate:[route:string];weights:[];nodes:[]}>()
const transport=runtimeTransport('inference',()=>emit('authentication'))
const registry=runtimeTransport('image-hub',()=>emit('authentication'))
function request(path:string,body?:unknown,method?:string){
 const prefix='image-hub:'
 return path.startsWith(prefix)?registry.request(path.slice(prefix.length),body,method):transport.request(path,body,method)
}
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
function start(){
 if(!host.value)return
 failed.value=false
 view?.dispose()
 view=mountRustView(host.value,props.operation==='inference_plaza'?'inference_cards':props.operation,{
  request,upload:transport.upload,stream:transport.stream,translate:props.t,detailErrors:true,pollMs:4000,
  dateLocale:()=>props.locale,context:()=>({locale:props.locale,id:props.id,host:location.hostname,operation:props.operation}),
  notify(name,value){
   if(name==='route'&&typeof value==='string')emit('navigate',value)
   if(name==='weights')emit('weights')
   if(name==='nodes')emit('nodes')
  },
  failed:()=>{failed.value=true},
 })
}
onMounted(start)
onBeforeUnmount(()=>{view?.dispose();transport.dispose();registry.dispose()})
watch(()=>props.locale,()=>view?.localize())
defineExpose({refresh:()=>view?.refresh()})
</script>

<template>
 <p v-if="failed" role="alert">{{t('加载失败')}} <button type="button" class="quiet" @click="start">{{t('重试')}}</button></p>
 <div ref="host" class="embedded-inference"></div>
</template>

<style scoped>
.embedded-inference :deep(.inference-settings-section) {
 margin:12px 0;padding:14px;border:1px solid #dce6e9;border-radius:8px
}
.embedded-inference :deep(dl) {display:flex;flex-wrap:wrap;gap:16px 28px}
.embedded-inference :deep(dt) {color:#54677b}
.embedded-inference :deep(dd) {margin:4px 0}
.embedded-inference :deep(fieldset) {display:flex;flex-wrap:wrap;align-items:end;gap:12px;border:0;padding:0}
.embedded-inference :deep(fieldset label) {display:grid;gap:4px}
.embedded-inference :deep(.deployment-actions),.embedded-inference :deep(.deployment-stats),.embedded-inference :deep(.deployment-filters) {
 display:flex;gap:10px;align-items:center;flex-wrap:wrap
}
.embedded-inference :deep(.deployment-stats),.embedded-inference :deep(.deployment-filters){margin:14px 0}
.embedded-inference :deep(.deployment-filters label){display:grid;gap:4px}
.embedded-inference :deep(.deployment-table){overflow:auto}
.embedded-inference :deep(.deployment-table table){width:100%;border-collapse:collapse}
.embedded-inference :deep(.deployment-table :is(th,td)){text-align:left;vertical-align:top;padding:10px;border-bottom:1px solid #dce6e9}
.embedded-inference :deep(.deployment-table small){display:block;margin-top:4px}
.embedded-inference :deep(.inference-dialog){
 width:min(800px,calc(100vw - 32px));max-height:calc(100dvh - 52px);padding:20px;border:1px solid #dce6e9;border-radius:12px
}
.embedded-inference :deep(.inference-dialog::backdrop){background:#1028386b}
.embedded-inference :deep(.inference-dialog header){display:flex;justify-content:space-between;align-items:center}
.embedded-inference :deep(.inference-dialog fieldset){display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px}
.embedded-inference :deep(.inference-dialog details){grid-column:1/-1}
.embedded-inference :deep(.inference-dialog details label){margin:8px 0}
.embedded-inference :deep(.model-card-list){display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:12px}
</style>
