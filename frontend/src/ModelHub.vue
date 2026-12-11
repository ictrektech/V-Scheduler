<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {mountRustView} from './rust-view'
import {messages} from './modelhub/messages'
import {translateAdditional} from './translations.js'
import type {Locale} from './locale'
import ModelHubGuide from './modelhub/Guide.vue'
import WeightLayout from './modelhub/WeightLayout.vue'
import References from './modelhub/References.vue'
import Downloads from './modelhub/Downloads.vue'
import ModelInventory from './modelhub/Inventory.vue'
import ModelLifecycle from './ModelLifecycle.vue'
import ModelRuntime from './modelhub/Runtime.vue'
const props=defineProps<{locale:Locale,t:(text:string)=>string,docsOnly?:boolean,targetService?:string}>()
const emit=defineEmits<{serviceFocused:[], weightDocs:[]}>()
const stateLabels:Record<string,string>={all:'全部',ready:'就绪',pulling:'下载中',failed:'失败',deleting:'删除中',PENDING:'等待中',DOWNLOADING:'下载中',VERIFYING:'校验中',READY:'就绪',FAILED:'失败'}
function t(text:string){text=stateLabels[text]||text;return props.locale==='zh-CN'?text:translateAdditional('modelhub', text, props.locale) || messages[text]?.[props.locale==='zh-TW'?0:1] || props.t(text)}
const tab=ref(props.docsOnly?'guide':props.targetService?'runtime':'models')
const notice=ref('')
type DownloadDraft={source:string,model_id:string,display_name:string,generation:number}
const downloadDraft=ref<DownloadDraft>()
const navigation=ref<HTMLElement>()
const navigationFailed=ref(false)
let tabs:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!navigation.value)return
 tabs=mountRustView(navigation.value,'model_hub_tabs',{
  translate:t,context:()=>({tab:tab.value}),
  notify(name,value){if(name==='tab')tab.value=String(value)},
  failed:()=>{navigationFailed.value=true},
 })
})
watch(()=>[tab.value,props.locale],()=>tabs?.localize())
onUnmounted(()=>tabs?.dispose())


function addFiles(model:{source:string,model_id:string,name:string}){
 downloadDraft.value={source:model.source,model_id:model.model_id.replace(/^(hf|ms):\/\//,''),display_name:model.name,
  generation:(downloadDraft.value?.generation??0)+1}
 tab.value='pull'
}
function downloadNotice(result:{tab?:string,notice:string,value?:string|null}){
 notice.value=t(result.notice)+(result.value??'')
 if(result.tab)tab.value=result.tab
}
watch(()=>props.locale,()=>{notice.value=''})
watch(()=>props.targetService,id=>{if(id)tab.value='runtime'})
</script>
<template>
 <div class="model-hub">
  <div v-if="!docsOnly" ref="navigation"/>
  <p v-if="navigationFailed" role="alert">{{t('加载失败')}}</p>
  <WeightLayout v-if="tab==='layout'" :t="t" :locale="locale" @weight-docs="emit('weightDocs')"/>
  <p v-if="notice" class="hub-notice" role="status">{{notice}}</p>
  <ModelInventory v-if="!docsOnly" :enabled="tab==='models'" :t="t" :locale="locale" @tab="tab=$event" @append="addFiles"/>
  <Downloads v-if="!docsOnly" :tab="tab" :t="t" :locale="locale" :draft="downloadDraft" @notice="downloadNotice"/>
  <ModelRuntime v-if="!docsOnly" :enabled="tab==='runtime'" :target="targetService" :t="t" :locale="locale" @focused="emit('serviceFocused')"/>
  <References v-if="!docsOnly" :enabled="tab==='references'" :t="t" :locale="locale"/>
  <ModelLifecycle v-if="tab==='lifecycle'" :t="t" :locale="locale"/>
  <ModelHubGuide v-if="docsOnly" :t="t" :locale="locale"/>

 </div>
</template>
<style>
.model-hub{min-width:0}.model-hub .hub-tabs{display:flex;gap:6px;flex-wrap:wrap;margin-bottom:20px}.model-hub .hub-tabs button{color:#50627b;background:#fff;border:1px solid #d6e0eb;border-radius:8px;padding:10px 13px}.model-hub .hub-tabs button.current{background:#e8f1ff;color:#1959b8;border-color:#a8c5ef}.model-hub .hub-toolbar,.model-hub .hub-actions{display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin:14px 0}.model-hub .hub-toolbar.panel{padding:14px}.model-hub .hub-toolbar input{flex:1;min-width:150px}.model-hub .hub-cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,420px),1fr));gap:18px}.model-hub .hub-card{padding:22px;margin-bottom:18px;min-width:0}.model-hub .hub-card-title{display:flex;justify-content:space-between;gap:12px;align-items:start}.model-hub .hub-card h2,.model-hub .hub-card h3{margin-top:0}.model-hub .hub-card code{overflow-wrap:anywhere;font-size:12px}.model-hub .hub-state{font-size:12px;border-radius:20px;background:#eef2f6;padding:4px 9px;white-space:nowrap}.model-hub .hub-state.ready{color:#087d5a;background:#e2f5ec}.model-hub .hub-state.failed{color:#b72f3d;background:#ffeaed}.model-hub .hub-state.downloaded{color:#2563b8;background:#e6f0ff}.model-hub .hub-state.pulling,.model-hub .hub-state.downloading{color:#956314;background:#fff4da}.model-hub .hub-form{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:16px;margin:18px 0}.model-hub .hub-form label,.model-hub .hub-card>label{display:grid;gap:7px;color:#5c6b7e}.model-hub input:not([type=checkbox]):not([type=radio]),.model-hub select,.model-hub textarea{padding:10px;border:1px solid #d6e0eb;border-radius:8px;background:white;max-width:100%;min-width:0;color:#24354b}.model-hub textarea{display:block;width:100%;box-sizing:border-box;margin:10px 0}.model-hub .hub-scope{display:flex;gap:18px;flex-wrap:wrap;align-items:center;margin:20px 0}.model-hub .hub-scope label,.model-hub .hub-check{display:flex;align-items:center;gap:8px}.model-hub .hub-file-list{max-height:430px;overflow:auto;border:1px solid #e2e8f0;border-radius:10px;margin:15px 0}.model-hub .hub-file-list>label,.model-hub .hub-file-list>div{display:flex;align-items:center;gap:10px;padding:12px;border-bottom:1px solid #edf1f5}.model-hub .hub-file-list code{flex:1}.model-hub .hub-file-list span,.model-hub .hub-file-list small{white-space:nowrap;color:#64748b}.model-hub .hub-path{display:flex;align-items:center;gap:10px;padding:10px;background:#f6f8fb;border-radius:8px;margin:8px 0}.model-hub .hub-path code{flex:1}.model-hub .hub-empty{padding:40px;text-align:center;color:#64748b}.model-hub .hub-notice{padding:12px 16px;border:1px solid #b6dfcf;background:#effaf5;border-radius:10px}.model-hub progress{width:100%;height:10px;accent-color:#08999b}.model-hub .hub-runtime-model{border:1px solid #e2e8f0;padding:13px;border-radius:9px;margin:12px 0}.model-hub .hub-runtime-model .hub-state{margin-left:10px}.model-hub pre{white-space:pre-wrap;overflow-wrap:anywhere;font-size:12px;max-height:330px;overflow:auto}.model-hub .hub-chat{max-height:550px;overflow:auto;margin:20px 0}.model-hub .hub-chat article{padding:15px;border-radius:12px;background:#f2f6fb;margin:12px 0}.model-hub .hub-chat article.user{background:#eaf4ff}.model-hub .hub-chat p{white-space:pre-wrap;margin-bottom:0}.model-hub .hub-check{margin:18px 0}.model-hub .danger{color:#b72f3d}.model-hub details summary{cursor:pointer;font-weight:600;margin-bottom:12px}.model-hub .hub-budget{border:1px solid #e2e8f0;border-radius:10px;padding:13px;margin:14px 0;background:#f8fafc;display:grid;gap:10px}.model-hub .hub-budget-head{display:flex;justify-content:space-between;gap:10px;align-items:baseline;flex-wrap:wrap}.model-hub .hub-budget-head small{color:#64748b}.model-hub .hub-budget-row{display:flex;justify-content:space-between;gap:12px;align-items:center;flex-wrap:wrap;border-top:1px solid #e8eef5;padding-top:10px}.model-hub .hub-budget-row:first-of-type{border-top:0;padding-top:0}.model-hub .hub-budget-info{display:flex;gap:10px;align-items:center;flex-wrap:wrap;min-width:0}.model-hub .hub-budget-row .hub-actions{margin:0}.model-hub .hub-modal-backdrop{position:fixed;inset:0;background:rgba(15,23,42,.45);display:flex;align-items:center;justify-content:center;padding:20px;z-index:50}.model-hub .hub-modal{width:min(100%,560px);max-height:90vh;overflow:auto}.model-hub .hub-warning{border:1px solid #f0c36d;background:#fff8e6;color:#7a4d00;border-radius:9px;padding:12px 14px}.model-hub .hub-budget-limits{color:#64748b;font-size:12px}.model-hub .hub-budget-subtitle{margin:18px 0 0;font-size:15px}@media(max-width:700px){.model-hub .hub-tabs{gap:5px}.model-hub .hub-tabs button{padding:8px;font-size:12px}.model-hub .hub-card{padding:15px}.model-hub .hub-form{grid-template-columns:1fr}.model-hub .hub-file-list>label,.model-hub .hub-file-list>div{flex-wrap:wrap}.model-hub .hub-card-title{flex-wrap:wrap}}

</style>
