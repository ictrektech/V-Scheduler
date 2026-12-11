<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {mountRustView} from '../rust-view'
import {request,base} from './client'

const props=defineProps<{t:(text:string)=>string,locale:string}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'model_hub_guide',{
  request,translate:props.t,pollMs:5000,
  context:()=>({base,hostname:window.location.hostname}),
  failed:()=>{failed.value=true},
 })
})
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <p v-if="failed" role="alert">{{t('加载失败')}}</p>
 <div ref="host" class="model-hub-guide-host"/>
</template>

<style scoped>
:deep(.hub-guide){padding:24px;line-height:1.8;min-width:0}
 .model-hub-guide-host :deep(.hub-guide nav){display:flex;gap:16px;flex-wrap:wrap}
 .model-hub-guide-host :deep(.hub-guide h3){margin-top:30px;scroll-margin:20px}
 .model-hub-guide-host :deep(.hub-guide pre){white-space:pre-wrap;overflow-wrap:anywhere;padding:18px;background:#f4f7fb;border:1px solid #e1e8f2;border-radius:10px;font-size:12px;line-height:1.7}
 .model-hub-guide-host :deep(.hub-guide code){overflow-wrap:anywhere;font-size:12px}
 .model-hub-guide-host :deep(.table-wrap){overflow:auto}
 .model-hub-guide-host :deep(.hub-guide table){width:100%;margin:18px 0}
 .model-hub-guide-host :deep(.hub-guide th),.model-hub-guide-host :deep(.hub-guide td){padding:12px;text-align:left;border-bottom:1px solid #e4ebf4}
 .model-hub-guide-host :deep(.hub-guide a){color:#2563bb}
 .model-hub-guide-host :deep(.hub-guide input){padding:9px;border:1px solid #d5dfeb;border-radius:8px}
 .model-hub-guide-host :deep(.hub-api-layout){display:grid;grid-template-columns:minmax(230px,1fr) minmax(0,2fr);gap:20px;margin-top:16px}
 .model-hub-guide-host :deep(.hub-api-layout>div){max-height:680px;overflow:auto}
 .model-hub-guide-host :deep(.hub-api-layout button){display:block;width:100%;text-align:left;overflow-wrap:anywhere;font-size:11px;margin-bottom:5px}
 .model-hub-guide-host :deep(.hub-api-layout button.current){background:#e8f1ff;color:#1a59b4}
 .model-hub-guide-host :deep(.hub-api-layout b){display:inline-block;min-width:48px}
 @media(max-width:800px){.model-hub-guide-host :deep(.hub-guide){padding:14px}.model-hub-guide-host :deep(.hub-api-layout){grid-template-columns:1fr}.model-hub-guide-host :deep(.hub-api-layout>div){max-height:240px}}
</style>
