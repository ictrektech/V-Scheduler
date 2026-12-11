<script setup lang="ts">
import {computed,onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,recordDiagnostic} from './diagnostics.js'
import {gatewayRequest} from './gateway-client'
import {browserOperation,loadBrowserRust} from './gateway/playground-stream.js'
const props=defineProps<{t:(text:string)=>string,enabled:boolean}>()
const items=ref<any[]>([]),error=ref(''),busy=ref(false),loaded=ref(false)
const render=ref<((payload:string)=>unknown)|null>(null),renderFailed=ref(false),tableBody=ref<HTMLTableSectionElement>()
const rows=computed(()=>render.value?.(JSON.stringify({items:items.value,loaded:loaded.value,labels:{
 high:props.t('高优先级'),interactive:props.t('交互'),background:props.t('后台'),
 cancel:props.t('取消'),empty:props.t('没有等待中的推理请求'),loading:props.t('正在读取推理等待队列…'),
}})) as string|undefined)
let focusedRequest:string|undefined
let timer:ReturnType<typeof setInterval>,disposed=false
async function refresh(){
 if(!props.enabled||busy.value)return
 busy.value=true
 try{const result=await gatewayRequest('/api/v1/inference-queue');if(!disposed){items.value=result.items;loaded.value=true;error.value=''}}
 catch(e){if(!disposed){if(isSessionError(e))recordDiagnostic('AUTH_REQUEST_REJECTED','inference_queue');else error.value=props.t('暂时无法刷新推理等待队列。')}}
 finally{busy.value=false}
}
async function cancel(id:string){try{await gatewayRequest('/api/v1/inference-queue/'+encodeURIComponent(id),undefined,'DELETE');await refresh()}catch(e){if(isSessionError(e)){recordDiagnostic('AUTH_REQUEST_REJECTED','inference_queue');error.value=props.t('连接恢复后可重试，输入已保留。')}else error.value=props.t('取消推理请求失败，请刷新队列后重试。')}}
function activate(event:MouseEvent){
 const request=event.target instanceof Element?event.target.closest<HTMLButtonElement>('button[data-queue-request]')?.dataset.queueRequest:undefined
 if(request)void cancel(request)
}
watch(rows,()=>{
 const active=document.activeElement
 focusedRequest=active instanceof HTMLButtonElement&&tableBody.value?.contains(active)?active.dataset.queueRequest:undefined
},{flush:'pre'})
watch(rows,()=>{
 if(focusedRequest&&document.activeElement===document.body){
  const replacement=Array.from(tableBody.value?.querySelectorAll<HTMLButtonElement>('button[data-queue-request]')??[])
    .find(button=>button.dataset.queueRequest===focusedRequest)
  replacement?.focus({preventScroll:true})
 }
},{flush:'post'})
onMounted(()=>{
 void loadBrowserRust().then(instance=>{if(!disposed)render.value=browserOperation(instance,'inference_queue')})
  .catch(()=>{if(!disposed)renderFailed.value=true})
 void refresh();timer=setInterval(refresh,2500)
})
onUnmounted(()=>{disposed=true;clearInterval(timer)})
</script>
<template>
 <section class="section panel">
  <div class="section-head"><h2>{{t('推理等待队列')}}</h2><button class="quiet" :disabled="busy||!enabled" @click="refresh">{{t('刷新')}}</button></div>
  <p>{{t('交互请求优先；后台请求随等待时间提升优先级。仅显示当前身份可见的请求。')}}</p>
  <p v-if="error" role="status">{{error}}</p>
  <div class="table-wrap"><table><thead><tr><th>{{t('位置')}}</th><th>{{t('模型 / 应用')}}</th><th>{{t('优先级')}}</th><th>{{t('等待')}}</th><th>{{t('原因')}}</th><th>{{t('操作')}}</th></tr></thead>
  <tbody v-if="rows" ref="tableBody" v-html="rows" @click="activate"/>
  <tbody v-else><tr><td colspan="6">{{t(renderFailed?'加载失败':'正在读取推理等待队列…')}}</td></tr></tbody></table></div>
 </section>
</template>
<style scoped>p,:deep(small){font-size:12px;color:#64748b}:deep(small){display:block}:deep(td){overflow-wrap:anywhere}</style>
