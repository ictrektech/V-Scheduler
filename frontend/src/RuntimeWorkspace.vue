<script setup lang="ts">
import {computed,onBeforeUnmount,onMounted,ref,watch} from 'vue'
import {mountRustView} from './rust-view'
import EmbeddedImageHub from './EmbeddedImageHub.vue'
import EmbeddedInferenceView from './EmbeddedInferenceView.vue'
import {getVOSBearerToken,clearCachedVOSBearerToken,isRuntimeAuthError,type SchedulerRuntimeFrame} from './vos-auth'

const props=defineProps<{
 kind:'inference'|'image-hub'
 images?:boolean
 sessionRecovering?:boolean
 locale:string
 request:(path:string)=>Promise<unknown>
 t:(value:string)=>string
}>()
const emit=defineEmits<{weights:[];nodes:[];images:[];runtime:[]}>()
type RuntimeState={health:'loading'|'ready'|'session'|'unavailable',started:boolean,initial_route:string,route:string}
const host=ref<HTMLElement>()
const registry=ref<InstanceType<typeof EmbeddedImageHub>>()
const inference=ref<InstanceType<typeof EmbeddedInferenceView>>()
const state=ref<RuntimeState>()
const failed=ref(false)
function rustOperation(route?:string){
 if(route==='/settings')return 'inference_settings'
 if(route==='/runs')return 'inference_deployments'
 return ''
}
const inferenceOperation=computed(()=>rustOperation(state.value?.route))
const title=computed(()=>props.kind==='inference'?'推理部署':'镜像仓库')
const src=computed(()=>new URL(`./${props.kind}/#${state.value?.initial_route??''}`,location.href).href)
let view:ReturnType<typeof mountRustView>|undefined
let frame:SchedulerRuntimeFrame|null=null
let child:Window|null=null

async function request(path:string){
 try{return await props.request(path)}
 catch(error){
  if(isRuntimeAuthError(error))throw {session:true}
  throw error
 }
}

function notify(name:string,value:unknown){
 switch(name){
  case 'nodes':emit('nodes');break
  case 'images':emit('images');break
  case 'runtime':emit('runtime');break
  case 'navigate':if(child&&typeof value==='string'&&!rustOperation(value))child.location.hash=value;break
  case 'session-restored':child?.dispatchEvent(new Event('scheduler:session-restored'));registry.value?.refresh();inference.value?.refresh();break
  case 'locale':child?.dispatchEvent(new Event('scheduler:locale'));break
 }
}

function readRoute(){
 if(child&&!inferenceOperation.value)view?.dispatch({type:'frame-route',value:child.location.hash.slice(1)})
}
function unbindChild(){
 child?.removeEventListener('hashchange',readRoute)
 child=null
}
function setFrame(element:unknown){
 frame=element as SchedulerRuntimeFrame|null
 if(!frame){unbindChild();return}
 frame.schedulerRuntime={
  token:getVOSBearerToken,
  rejectToken:clearCachedVOSBearerToken,
  authenticationRequired:()=>view?.dispatch({type:'authentication'}),
  locale:()=>props.locale,
  openWeights:()=>emit('weights'),
 }
}
function onLoad(){
 unbindChild()
 child=frame?.contentWindow??null
 child?.addEventListener('hashchange',readRoute)
 readRoute()
}

function start(){
 if(!host.value)return
 view?.dispose()
 failed.value=false
 view=mountRustView(host.value,'runtime_workspace',{
  request,notify,detailErrors:true,pollMs:5000,
  translate:props.t,
  context:()=>({kind:props.kind,images:props.images,recovering:props.sessionRecovering}),
  receive:value=>{state.value=value as RuntimeState},
  failed:()=>{failed.value=true},
 })
}
onMounted(start)
onBeforeUnmount(()=>{view?.dispose();unbindChild()})
watch(()=>[props.sessionRecovering,props.images],()=>view?.dispatch({type:'context'}))
watch(()=>props.locale,()=>view?.localize())
</script>

<template>
 <section class="runtime-workspace">
  <p v-if="failed" role="alert">{{t('加载失败')}} <button class="quiet" type="button" @click="start">{{t('重试')}}</button></p>
  <div ref="host"/>
  <slot v-if="images" name="images"/>
  <EmbeddedImageHub v-if="kind==='image-hub'&&state?.started" ref="registry"
    v-show="state.health==='ready'||state.health==='session'"
    :locale="locale" :t="t" @authentication="view?.dispatch({type:'authentication'})"/>
  <EmbeddedInferenceView v-if="kind==='inference'&&state?.started&&inferenceOperation" :key="inferenceOperation" ref="inference"
    v-show="!images&&(state.health==='ready'||state.health==='session')"
    :operation="inferenceOperation" :locale="locale" :t="t" @authentication="view?.dispatch({type:'authentication'})"
    @navigate="view?.dispatch({type:'open',value:$event})" @weights="emit('weights')"/>
  <iframe v-if="kind==='inference'&&state?.started" v-show="!images&&!inferenceOperation&&(state.health==='ready'||state.health==='session')"
    :ref="setFrame" :src="src" :title="t(title)" @load="onLoad"/>
 </section>
</template>

<style scoped>
.runtime-workspace {min-width:0}
.runtime-workspace :deep(.documentation-tabs) {margin-bottom:16px;flex-wrap:wrap}
iframe {display:block;width:100%;height:max(430px,calc(100dvh - 184px));border:0;background:transparent}
</style>
