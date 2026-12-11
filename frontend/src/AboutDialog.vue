<script setup lang="ts">
import {onUnmounted,ref,watch} from 'vue'
import {request} from './modelhub/client'
import {apiBases,jsonResponse} from './http-client.js'
import {mountRustView} from './rust-view'

const props=defineProps<{locale:string,t:(text:string)=>string}>()
const dialog=ref<HTMLDialogElement>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined

async function aboutRequest(path:string){
 return path==='/setup'
  ?jsonResponse(await fetch(apiBases(location.pathname).scheduler+'setup'))
  :request(path)
}
function open(){
 dialog.value?.showModal()
 if (view&&!failed.value) {
  view.refresh()
 } else if (host.value) {
  view?.dispose()
  failed.value=false
  view=mountRustView(host.value,'about',{
   request:aboutRequest,
   translate:props.t,
   failed:()=>{failed.value=true},
  })
 }
}
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>
<template>
 <button class="quiet about-trigger" @click="open">{{t('关于')}}</button>
 <dialog ref="dialog" class="about-dialog">
  <div class="about-title"><h2>{{t('关于 V-Scheduler')}}</h2><button class="quiet" :aria-label="t('关闭')" @click="dialog?.close()">×</button></div>
  <p v-if="failed" class="error" role="alert">{{t('加载失败')}}</p>
  <div ref="host" class="about-body" v-show="!failed"/>
 </dialog>
</template>
<style scoped>
.about-trigger{white-space:nowrap}.about-dialog{border:1px solid #dce5ef;border-radius:16px;padding:24px;width:min(690px,calc(100vw - 36px));max-height:85vh;overflow:auto;box-sizing:border-box;color:#21354d;background:#fff;box-shadow:0 20px 80px #18293b33}.about-dialog::backdrop{background:#16263c66}.about-title{display:flex;align-items:center;justify-content:space-between;gap:14px}.about-title h2{margin:0;font-size:21px}.about-title button{font-size:24px}:deep(.version-summary){display:flex;gap:35px;padding:12px 0}:deep(.version-summary dt){font-size:12px;color:#72839a}:deep(.version-summary dd){margin:5px 0;font-weight:650}:deep(.image-version){padding:13px 0;border-top:1px solid #e6ecf3}:deep(.image-version>div){display:flex;justify-content:space-between;gap:16px;flex-wrap:wrap}:deep(.image-version span){font-size:12px;color:#476680;background:#f1f5fa;padding:3px 7px;border-radius:6px}:deep(.image-version code){display:block;overflow-wrap:anywhere;line-height:1.7;font-size:11px;margin-top:5px;color:#5c7189}:deep(.version-note){font-size:12px;color:#72839a;line-height:1.7}
</style>
