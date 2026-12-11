<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {userErrorMessage} from '../diagnostics.js'
import {mountRustView} from '../rust-view'
import {request} from './client'

type Draft={source:string,model_id:string,display_name:string,generation:number}
type Notice={tab?:string,notice:string,value?:string|null}
const props=defineProps<{t:(text:string)=>string,locale:string,tab:string,draft?:Draft}>()
const emit=defineEmits<{notice:[value:Notice]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'model_downloads',{
  request,translate:props.t,pollMs:3000,errorMessage:userErrorMessage,
  context:()=>({tab:props.tab,draft:props.draft}),
  notify(name,value){if(name==='complete'||name==='notice')emit('notice',value as Notice)},
  failed:()=>{failed.value=true},
 })
})
watch(()=>[props.tab,props.locale,props.draft],()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <p v-if="failed" role="alert">{{t('加载失败')}}</p>
 <div ref="host" class="model-downloads"/>
</template>

<style scoped>
.model-downloads :deep(.hub-card){padding:22px;margin-bottom:18px;min-width:0}
.model-downloads :deep(.hub-card h2),.model-downloads :deep(.hub-card h3){margin-top:0}
.model-downloads :deep(.hub-card code){overflow-wrap:anywhere;font-size:12px}
.model-downloads :deep(.hub-card-title){display:flex;justify-content:space-between;gap:12px;align-items:start}
.model-downloads :deep(.hub-toolbar),.model-downloads :deep(.hub-actions){display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin:14px 0}
.model-downloads :deep(.hub-toolbar input){flex:1;min-width:150px}
.model-downloads :deep(.hub-form){display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:16px;margin:18px 0}
.model-downloads :deep(.hub-form label){display:grid;gap:7px;color:#5c6b7e}
.model-downloads :deep(input:not([type=checkbox]):not([type=radio])),.model-downloads :deep(select){padding:10px;border:1px solid #d6e0eb;border-radius:8px;background:white;max-width:100%;min-width:0;color:#24354b}
.model-downloads :deep(.hub-scope){display:flex;gap:18px;flex-wrap:wrap;align-items:center;margin:20px 0}
.model-downloads :deep(.hub-scope label),.model-downloads :deep(.hub-check){display:flex;align-items:center;gap:8px}
.model-downloads :deep(.hub-check){margin:18px 0}
.model-downloads :deep(.hub-file-list){max-height:430px;overflow:auto;border:1px solid #e2e8f0;border-radius:10px;margin:15px 0}
.model-downloads :deep(.hub-file-list>label){display:flex;align-items:center;gap:10px;padding:12px;border-bottom:1px solid #edf1f5}
.model-downloads :deep(.hub-file-list code){flex:1}
.model-downloads :deep(.hub-file-list span),.model-downloads :deep(.hub-file-list small){white-space:nowrap;color:#64748b}
.model-downloads :deep(.hub-state){font-size:12px;border-radius:20px;background:#eef2f6;padding:4px 9px;white-space:nowrap}
.model-downloads :deep(.hub-state.ready){color:#087d5a;background:#e2f5ec}
.model-downloads :deep(.hub-state.failed){color:#b72f3d;background:#ffeaed}
.model-downloads :deep(.hub-state.downloading){color:#956314;background:#fff4da}
.model-downloads :deep(.hub-empty){padding:40px;text-align:center;color:#64748b}
.model-downloads :deep(progress){width:100%;height:10px;accent-color:#08999b}
@media(max-width:700px){
 .model-downloads :deep(.hub-card){padding:15px}
 .model-downloads :deep(.hub-form){grid-template-columns:1fr}
 .model-downloads :deep(.hub-file-list>label),.model-downloads :deep(.hub-card-title){flex-wrap:wrap}
}
</style>
