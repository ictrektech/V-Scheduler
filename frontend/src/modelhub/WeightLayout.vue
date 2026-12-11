<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {mountRustView} from '../rust-view'

const props=defineProps<{t:(text:string)=>string,locale:string}>()
const emit=defineEmits<{weightDocs:[]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'weight_layout',{
  translate:props.t,
  notify(name){if(name==='weightDocs')emit('weightDocs')},
  failed:()=>{failed.value=true},
 })
})
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <p v-if="failed" role="alert">{{t('加载失败')}}</p>
 <div ref="host"/>
</template>

<style scoped>
:deep(.weight-layout){ padding: 1.25rem; }
:deep(.weight-layout h2){ margin-top: 0; }
:deep(.weight-layout dl){ margin: 1rem 0; border: 1px solid #d6e0eb; border-radius: 8px; }
:deep(.weight-layout dl > div){ display: grid; grid-template-columns: minmax(10rem,1fr) 3fr; gap: .5rem 1rem; padding: .75rem 1rem; }
:deep(.weight-layout dl > div + div){ border-top: 1px solid #d6e0eb; }
:deep(.weight-layout dt){ font-weight: 600; }
:deep(.weight-layout dt code){ display: block; font-weight: 400; }
:deep(.weight-layout dd){ margin: 0; }
:deep(.weight-layout code){ overflow-wrap: anywhere; white-space: pre-wrap; }
:deep(.weight-layout li + li){ margin-top: .5rem; }
@media(max-width:600px){ :deep(.weight-layout dl > div){ grid-template-columns: 1fr; } }
</style>
