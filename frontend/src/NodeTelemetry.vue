<script setup lang="ts">
import {computed,onMounted,onUnmounted,ref,watch} from 'vue'
import {browserOperation,loadBrowserRust} from './gateway/playground-stream.js'

const props=defineProps<{node:any,demo:boolean,compact?:boolean,t:(value:string)=>string}>()
const root=ref<HTMLElement>(),expanded=ref(false)
const history=ref<{cpu:number|null,gpu:number|null}[]>([])
const renderer=ref<((payload:string)=>unknown)|null>(null),failed=ref(false)
let disposed=false, focused=false

const input=computed(()=>{
 const node=props.node
 return {node, demo:props.demo, compact:props.compact, now:Date.now(),
  heartbeat:Date.parse(node.heartbeat??''), hostTime:Date.parse(node.modelinfer_source?.node?.host_resources?.observed_at??'')}
})
const result=computed(()=>{
 if(!renderer.value)return ''
 const node=props.node
 const timestamps=[node.heartbeat,node.report?.observed_at,node.vos_metrics?.observed_at,
  node.modelinfer_source?.node?.host_resources?.observed_at,
  ...Object.values(node.report?.executor_health??{}).map((probe:any)=>probe.observed_at)]
 const times=Object.fromEntries(timestamps.filter((time):time is string=>typeof time==='string'&&!!time)
  .map(time=>[time,new Date(time).toLocaleString()]))
 const t=props.t
 const labels={
  unavailable:t('节点实际资源采样暂不可用'), cpu:t('CPU 使用率'),logical:t('逻辑处理器'),
  memory:t('内存已用 / 总量'),available:t('可用'),gpu:t('GPU 使用率'),
  vram:t('显存使用率'), unified:t('与系统共享内存'),dedicated:t('独立显存'),unknown_memory:t('内存类型未知'),
  core_aria:t('逐逻辑处理器占用'),core_description:t('来自宿主机的逐逻辑处理器采样'),core_empty:t('逐核心采样暂不可用'),
  history:t('最近一分钟负载'),interval:t('每 2.5 秒采样'),chart_aria:t('CPU 与 GPU 使用率变化'),
  shared_note:t('GPU 与 CPU 共用系统内存；只按一份内存计算占用。'),
  resources:t('资源采样'),baseline:t('常驻基线'),heartbeat:t('采集心跳'),v_os:t('VOS 采样'),
  fresh:t('新鲜'),stale:t('已过期'),apps:t('本机已安装应用'),executors:t('已绑定执行器'),
  probe_ok:t('探测正常'),probe_failed:t('探测异常'),
 }
 return renderer.value(JSON.stringify({...input.value,expanded:expanded.value,history:history.value,times,labels})) as string
})
watch([renderer,()=>props.node.report?.observed_at,()=>props.node.vos_metrics?.observed_at,
 ()=>props.node.modelinfer_source?.node?.host_resources?.observed_at],()=>{
 if(!renderer.value||props.compact)return
 const sample=renderer.value(JSON.stringify({...input.value,operation:'sample'})) as {available:boolean,cpu:number|null,gpu:number|null}
 if(sample.available)history.value=[...history.value.slice(-23),{cpu:sample.cpu,gpu:sample.gpu}]
})
function toggle(event:MouseEvent){
 if(event.target instanceof Element && event.target.closest('[data-core-toggle]'))expanded.value=!expanded.value
}
watch(result,()=>{focused=document.activeElement===root.value?.querySelector('[data-core-toggle]')},{flush:'pre'})
watch(result,()=>{
 if(focused&&document.activeElement===document.body)root.value?.querySelector<HTMLElement>('[data-core-toggle]')?.focus({preventScroll:true})
},{flush:'post'})
onMounted(()=>{
 void loadBrowserRust().then(instance=>{if(!disposed)renderer.value=browserOperation(instance,'node_telemetry')})
  .catch(()=>{if(!disposed)failed.value=true})
})
onUnmounted(()=>{disposed=true})
</script>
<template>
 <div v-if="failed" class="resource-observability"><p role="alert">{{t('加载失败')}}</p></div>
 <div v-else ref="root" class="resource-observability" v-html="result" @click="toggle"/>
</template>
<style>
.resource-observability{grid-column:1/-1;border-top:1px solid #edf0f2;padding-top:18px;min-width:0}.resource-observability .resource-gauges{display:grid;grid-template-columns:repeat(auto-fit,minmax(175px,1fr));gap:12px}.resource-observability .gauge-card{display:flex;align-items:center;gap:12px;background:#f8fafc;border:1px solid #e7edf3;border-radius:9px;padding:12px;min-width:0}.resource-observability .donut{--value:0%;width:66px;height:66px;flex:none;border-radius:50%;display:grid;place-items:center;background:conic-gradient(#078a8c var(--value),#e0e9ef 0);position:relative}.resource-observability .donut:before{content:'';position:absolute;inset:8px;background:#f8fafc;border-radius:50%}.resource-observability .donut strong{position:relative;font-size:14px;color:#193a50}.resource-observability .donut.memory{background:conic-gradient(#27a899 var(--value),#e0e9ef 0)}.resource-observability .donut.gpu{background:conic-gradient(#6964db var(--value),#e0e9ef 0)}.resource-observability .donut.vram{background:conic-gradient(#8a78d9 var(--value),#e0e9ef 0)}.resource-observability .gauge-card>div:last-child{min-width:0}.resource-observability .gauge-card span{display:block;color:#6b7e91;font-size:11px;margin-bottom:6px}.resource-observability .gauge-card>div:last-child strong{font-size:12px;color:#263d53;line-height:1.4}.resource-observability .core-toggle{display:inline-flex;align-items:center;gap:7px;border:0;background:transparent;color:#263d53;font:inherit;font-size:12px;font-weight:650;padding:3px 0;cursor:pointer}.resource-observability .core-toggle span{display:inline!important;margin:0!important;color:#078a8c!important;font-size:14px!important}.resource-observability .core-toggle:focus-visible{outline:2px solid #078a8c;outline-offset:4px;border-radius:3px}.resource-observability .core-panel{margin-top:12px;padding:14px;border:1px solid #e7edf3;border-radius:9px}.resource-observability .core-panel p{font-size:11px;color:#73869a;margin:0 0 12px}.resource-observability .core-panel p:last-child{margin-bottom:0}.resource-observability .core-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(125px,1fr));gap:10px}.resource-observability .core-cell{padding:9px 10px;background:#f8fafc;border-radius:6px}.resource-observability .core-cell>div:first-child{display:flex;justify-content:space-between;gap:8px;font-size:11px;color:#50657a}.resource-observability .core-cell strong{font-size:11px;font-variant-numeric:tabular-nums}.resource-observability .core-track{height:5px;background:#e0e9ef;border-radius:4px;margin-top:7px;overflow:hidden}.resource-observability .core-track i{display:block;height:100%;background:#078a8c;border-radius:4px}.resource-observability .resource-history{margin-top:13px;padding:12px 14px;border:1px solid #e7edf3;border-radius:9px;display:grid;grid-template-columns:135px minmax(0,1fr) 65px;align-items:center;gap:15px}.resource-observability .resource-history span{font-size:11px;color:#50657a}.resource-observability .resource-history small{display:block;color:#8c9cab;font-size:10px;margin-top:4px}.resource-observability .resource-history svg{width:100%;height:42px}.resource-observability .legend{display:flex;gap:8px;flex-wrap:wrap}.resource-observability .legend span{display:flex;gap:5px;align-items:center;font-size:10px}.resource-observability .legend i{width:7px;height:7px;border-radius:50%;display:block}.resource-observability .cpu-key{background:#078a8c}.resource-observability .gpu-key{background:#6964db}.resource-observability .resource-note{font-size:11px;margin-top:10px}.resource-observability .resource-related{display:flex;flex-wrap:wrap;gap:10px 18px;margin-top:10px;font-size:11px;color:#73869a}.resource-observability .resource-related span{overflow-wrap:anywhere}@media(max-width:700px){.resource-observability .resource-history{grid-template-columns:1fr 55px}.resource-observability .resource-history>div:first-child{grid-column:1/-1}}.resource-observability .gauge-card small{display:block;margin-top:4px;color:#60758d}
</style>
