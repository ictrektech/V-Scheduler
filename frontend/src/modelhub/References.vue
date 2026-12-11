<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {userErrorMessage} from '../diagnostics.js'
import {mountRustView} from '../rust-view'
import {request} from './client'

const props=defineProps<{t:(text:string)=>string,locale:string,enabled:boolean}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'model_references',{
  request,translate:props.t,context:()=>({enabled:props.enabled}),errorMessage:userErrorMessage,
  failed:()=>{failed.value=true},
 })
})
watch(()=>props.enabled,enabled=>{if(enabled)view?.refresh()})
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <div v-show="enabled" class="model-references">
  <p v-if="failed" role="alert">{{t('加载失败')}}</p>
  <div ref="host"/>
 </div>
</template>

<style scoped>
.model-references :deep(.hub-card){padding:22px;margin-bottom:18px;min-width:0}
.model-references :deep(.hub-card h2),.model-references :deep(.hub-card h3){margin-top:0}
.model-references :deep(.hub-card code){overflow-wrap:anywhere;font-size:12px}
.model-references :deep(.hub-toolbar){display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin:14px 0}
.model-references :deep(.hub-toolbar input){flex:1;min-width:150px;padding:10px;border:1px solid #d6e0eb;border-radius:8px;background:white;max-width:100%;color:#24354b}
.model-references :deep(.hub-file-list){max-height:430px;overflow:auto;border:1px solid #e2e8f0;border-radius:10px;margin:15px 0}
.model-references :deep(.hub-file-list>div){display:flex;align-items:center;gap:10px;padding:12px;border-bottom:1px solid #edf1f5}
.model-references :deep(.hub-file-list code){flex:1}
@media(max-width:700px){
 .model-references :deep(.hub-card){padding:15px}
 .model-references :deep(.hub-file-list>div){flex-wrap:wrap}
}
</style>
