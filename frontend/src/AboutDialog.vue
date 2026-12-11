<script setup lang="ts">
import {computed,ref} from 'vue'
import {request} from './modelhub/client'
import {apiBases,jsonResponse} from './http-client.js'
import {browserOperation,loadBrowserRust} from './gateway/playground-stream.js'
const props=defineProps<{t:(text:string)=>string}>()
const dialog=ref<HTMLDialogElement>(),info=ref<any>(null),loading=ref(false),failed=ref(false),renderer=ref<((state:string)=>any)|null>(null),renderFailed=ref(false)
const labels:Record<string,string>={'scheduler':'Scheduler 与界面','model-management':'模型管理','node-backend':'节点后端','router':'Router','ollama':'Ollama','ollama-qa':'Ollama · 聊天','ollama-embedding':'Ollama · 向量','ollama-rerank':'Ollama · 重排'}
const body=computed(()=>renderer.value?.(JSON.stringify({
 info:info.value, loading:loading.value, failed:failed.value,
 labels:{
  unknown:props.t('未知'), profile:props.t('运行配置'), loading:props.t('正在读取版本…'),
  failed:props.t('无法读取当前镜像版本'), missing:props.t('未提供镜像信息'),
  model_hub:props.t('模型仓库'), source:props.t('镜像信息来自当前安装配置。'),
  services:Object.fromEntries(Object.entries(labels).map(([key,label])=>[key,props.t(label)])),
 },
}))??'')
async function open(){
 dialog.value?.showModal()
 if(loading.value)return
 loading.value=true
 failed.value=false
 renderFailed.value=false
 if(!renderer.value){
  void loadBrowserRust().then(instance=>{renderer.value=browserOperation(instance,'about')}).catch(()=>{renderFailed.value=true})
 }
 try{info.value=await request('/api/v1/version')}
 catch{
  failed.value=true
  try{
   const response=await fetch(apiBases(location.pathname).scheduler+'setup')
   const data=await jsonResponse(response)
   info.value={version:data.data?.version,images:[]}
  }catch{info.value=null}
 }finally{loading.value=false}
}
</script>
<template>
 <button class="quiet about-trigger" @click="open">{{t('关于')}}</button>
 <dialog ref="dialog" class="about-dialog">
  <div class="about-title"><h2>{{t('关于 V-Scheduler')}}</h2><button class="quiet" :aria-label="t('关闭')" @click="dialog?.close()">×</button></div>
  <p v-if="renderFailed" class="error" role="alert">{{t('加载失败')}}</p>
  <p v-else-if="!renderer" role="status">{{t('正在读取版本…')}}</p>
  <div v-else class="about-body" v-html="body"/>
 </dialog>
</template>
<style scoped>
.about-trigger{white-space:nowrap}.about-dialog{border:1px solid #dce5ef;border-radius:16px;padding:24px;width:min(690px,calc(100vw - 36px));max-height:85vh;overflow:auto;box-sizing:border-box;color:#21354d;background:#fff;box-shadow:0 20px 80px #18293b33}.about-dialog::backdrop{background:#16263c66}.about-title{display:flex;align-items:center;justify-content:space-between;gap:14px}.about-title h2{margin:0;font-size:21px}.about-title button{font-size:24px}:deep(.version-summary){display:flex;gap:35px;padding:12px 0}:deep(.version-summary dt){font-size:12px;color:#72839a}:deep(.version-summary dd){margin:5px 0;font-weight:650}:deep(.image-version){padding:13px 0;border-top:1px solid #e6ecf3}:deep(.image-version>div){display:flex;justify-content:space-between;gap:16px;flex-wrap:wrap}:deep(.image-version span){font-size:12px;color:#476680;background:#f1f5fa;padding:3px 7px;border-radius:6px}:deep(.image-version code){display:block;overflow-wrap:anywhere;line-height:1.7;font-size:11px;margin-top:5px;color:#5c7189}:deep(.version-note){font-size:12px;color:#72839a;line-height:1.7}
</style>
