<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import {mountRustView} from './rust-view'

const props = defineProps<{
 request: (path: string, body?: unknown) => Promise<unknown>
 locale: string
 t: (value: string) => string
}>()

const host=ref<HTMLElement>()
const failed=ref(false)
let view: ReturnType<typeof mountRustView>|undefined
function mount(){
 const element=host.value
 if(!element)return
 view?.dispose()
 failed.value=false
 view=mountRustView(element,'image_catalog',{
  request:props.request,
  translate:props.t,
  pollMs:2500,
  failed:()=>{failed.value=true},
 })
}
onMounted(mount)
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <p v-if="failed" class="error" role="alert">{{t('加载失败')}} <button class="quiet" type="button" @click="mount">{{t('重试')}}</button></p>
 <div ref="host"/>
</template>

<style scoped>
:deep(.catalog-toolbar),:deep(.catalog-actions) {display:flex;align-items:center;gap:10px;flex-wrap:wrap}
:deep(.catalog-toolbar) {justify-content:space-between;margin-bottom:16px}
:deep(.catalog-toolbar select) {margin-inline-start:8px;padding:8px 10px;border:1px solid #d9e3ee;border-radius:7px;background:#fff;color:inherit}
:deep(.catalog-state) {display:inline-block;border-radius:5px;padding:3px 7px;background:#eef2f7;color:#455c75}
:deep(.catalog-state.ready) {background:#dff3e7;color:#17613f}
:deep(.catalog-state.damaged),:deep(.catalog-state.failed) {background:#fce8e6;color:#9b2929}
:deep(td code) {overflow-wrap:anywhere}
</style>
