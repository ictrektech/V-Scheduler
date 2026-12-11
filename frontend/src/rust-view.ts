import {browserOperation,loadBrowserRust} from './gateway/playground-stream.js'

type ViewEvent = {type:string, value?:unknown, image?:string, action?:string, ok?:boolean,done?:boolean}
type Effect = {event:ViewEvent} & (
 {kind:'stream',path:string}|{kind:'stop_stream'} | {kind:'request',path:string,body?:unknown,method?:string,headers?:Record<string,string>} | {kind:'copy'|'confirm',text:string} | {kind:'focus',target:string,block?:ScrollLogicalPosition}
 | {kind:'requests',requests:{path:string,optional?:boolean}[]}
 | {kind:'upload',path:string,slot:string,field:string,fields:Record<string,string>,progress_event?:ViewEvent}
 | {kind:'delay',milliseconds:number,form?:string}
) | (
 {kind:'notify',name:string,value?:unknown}|{kind:'clear_file',slot:string}|{kind:'download',text:string,filename:string,mime:string}
)
type ViewReply = {html:string, state:unknown, effects:Effect[], privateFields?:Record<string,string>}

export function mountRustView(host: HTMLElement, name: string, options: {
 request?: (path:string,body?:unknown,method?:string,headers?:Record<string,string>)=>Promise<unknown>
 stream?: (path:string,signal:AbortSignal,onChunk:(chunk:string)=>void)=>Promise<void>
 upload?: (path:string,body:FormData,progress:(percent:number)=>void)=>Promise<unknown>
 translate: (label:string)=>string
 context?: (event:ViewEvent)=>unknown
 receive?: (state:unknown)=>void
 notify?: (name:string,value:unknown)=>void
 detailErrors?: boolean
 errorMessage?: (error:unknown)=>string
 errorFlags?: (error:unknown)=>Record<string,boolean>
 dateLocale?: ()=>string
 dateFormat?: Intl.DateTimeFormatOptions
 pollMs?: number
 failed: ()=>void
}) {
 let disposed = false
 let update: ((input:string)=>unknown)|undefined
 let keys: string[] = []
 let state: unknown
 let markup = ''
 const files = new Map<string,File>()
 const timeouts = new Set<number>()
 let stream:AbortController|undefined

 function dispatch(event: ViewEvent) {
  if (disposed || !update) return
  try {
   const labels=Object.fromEntries(keys.map(key=>[key,options.translate(key)]))
   const reply=update(JSON.stringify({state,event,labels,context:options.context?.(event)})) as ViewReply
   state=reply.state
   if (reply.html!==markup) {
    const previous = host.contains(document.activeElement) ? document.activeElement as HTMLElement : undefined
    const focus = previous?.dataset.focus
    const range = previous instanceof HTMLInputElement || previous instanceof HTMLTextAreaElement
     ? [previous.selectionStart,previous.selectionEnd,previous.selectionDirection] as const
     : null
    const scrollTop=previous?.scrollTop
    const scroll=new Map(Array.from(host.querySelectorAll<HTMLElement>('[data-scroll]'))
     .map(element=>[element.dataset.scroll,[element.scrollTop,element.scrollLeft] as const]))
    const disclosures = new Set(Array.from(host.querySelectorAll<HTMLDetailsElement>('details[open][data-disclosure]'))
     .map(element=>element.dataset.disclosure))
    host.innerHTML=markup=reply.html
    host.querySelectorAll<HTMLInputElement|HTMLTextAreaElement>('[data-private-field]').forEach(input=>{
     input.value=reply.privateFields?.[input.dataset.privateField??'']??''
    })
    host.querySelectorAll<HTMLDialogElement>('dialog[data-modal]').forEach(dialog=>dialog.showModal())
    host.querySelectorAll<HTMLInputElement>('input[type=file][data-file]').forEach(input=>{
     const selected=files.get(input.dataset.file??'')
     if(selected){
      const transfer=new DataTransfer()
      transfer.items.add(selected)
      input.files=transfer.files
     }
    })
    host.querySelectorAll<HTMLDetailsElement>('details[data-disclosure]').forEach(element=>{
     if(disclosures.has(element.dataset.disclosure))element.open=true
    })
    options.receive?.(state)
    host.querySelectorAll<HTMLElement>('[data-scroll]').forEach(element=>{
     const position=scroll.get(element.dataset.scroll)
     if(position)element.scrollTo(position[1],position[0])
    })
    if (focus) {
     const next=Array.from(host.querySelectorAll<HTMLElement>('[data-focus]'))
      .find(element=>element.dataset.focus===focus)
     next?.focus({preventScroll:true})
     if(range&&range[0]!==null&&range[1]!==null&&(next instanceof HTMLInputElement||next instanceof HTMLTextAreaElement)){
      next.setSelectionRange(range[0],range[1],range[2]??undefined)
     }
     if(next&&scrollTop!==undefined)next.scrollTop=scrollTop
    }
   } else options.receive?.(state)
   if(options.dateLocale){
    const formatter=new Intl.DateTimeFormat(options.dateLocale(),options.dateFormat??{dateStyle:'short',timeStyle:'short'})
    host.querySelectorAll<HTMLTimeElement>('time[data-local-date]').forEach(element=>{
     const instant=new Date(element.dateTime)
     if(Number.isFinite(instant.getTime()))element.textContent=formatter.format(instant)
    })
   }
   for (const effect of reply.effects) void perform(effect)
  } catch {
   options.failed()
  }
 }

 async function perform(effect: Effect) {
  if(effect.kind==='stop_stream'){
   stream?.abort()
   stream=undefined
   return
  }
  if(effect.kind==='stream'){
   stream?.abort()
   const active=new AbortController()
   stream=active
   try{
    if(!options.stream)throw new Error('Stream transport unavailable')
    await options.stream(effect.path,active.signal,chunk=>{
     if(stream===active)dispatch({...effect.event,value:chunk,ok:true})
    })
    if(stream===active)dispatch({...effect.event,done:true,ok:true})
   }catch(error){
    if(stream===active)dispatch({...effect.event,done:true,ok:false,value:error instanceof Error?error.message:String(error)})
   }finally{
    if(stream===active)stream=undefined
   }
   return
  }
  if (effect.kind==='delay') {
   const timer=window.setTimeout(()=>{
    timeouts.delete(timer)
    const pattern=effect.form ? '#'+CSS.escape(effect.form) : undefined
    const ok=!pattern||host.querySelector<HTMLFormElement>(pattern)?.checkValidity()===true
    dispatch({...effect.event,ok})
   },effect.milliseconds)
   timeouts.add(timer)
   return
  }
  if (effect.kind==='notify') {
   options.notify?.(effect.name,effect.value)
   return
  }
  if (effect.kind==='download') {
   const url=URL.createObjectURL(new Blob([effect.text],{type:effect.mime}))
   const link=document.createElement('a')
   link.href=url
   link.download=effect.filename
   link.click()
   window.setTimeout(()=>URL.revokeObjectURL(url),1000)
   return
  }
  if (effect.kind==='clear_file') {
   files.delete(effect.slot)
   host.querySelectorAll<HTMLInputElement>('input[type=file][data-file]').forEach(input=>{
    if(input.dataset.file===effect.slot)input.value=''
   })
   return
  }
  try {
   let value: unknown
   let ok=true
   if (effect.kind==='request'&&options.request) value=await options.request(effect.path,effect.body,effect.method,effect.headers)
   else if (effect.kind==='request') throw new Error('Missing request transport')
   else if (effect.kind==='requests') {
    const request=options.request
    if (!request) throw new Error('Missing request transport')
    value=await Promise.all(effect.requests.map(async ({path,optional})=>{
     try{return await request(path)}
     catch(error){if(!optional)throw error;return null}
    }))
   }
   else if (effect.kind==='upload') {
    const file=files.get(effect.slot)
    if (!file||!options.request)throw new Error('Missing upload input')
    const body=new FormData()
    body.set(effect.field,file)
    for (const [name,value] of Object.entries(effect.fields))body.set(name,value)
    value=options.upload
     ? await options.upload(effect.path,body,percent=>{
        if(effect.progress_event)dispatch({...effect.progress_event,value:percent})
       })
     : await options.request(effect.path,body,'POST')
   }
   else if (effect.kind==='copy') await navigator.clipboard.writeText(effect.text)
   else if (effect.kind==='confirm') ok=window.confirm(effect.text)
   else if (effect.kind==='focus') {
    const target=host.querySelector<HTMLElement>('#'+CSS.escape(effect.target))
    target?.focus({preventScroll:true})
    target?.scrollIntoView({block:effect.block??'start'})
   }
   dispatch({...effect.event,...{ok,value}})
  } catch (error) {
   const failure=error as {code?:string,status?:number,session?:boolean,message?:string,requestId?:string,data?:unknown}
   const result={ok:false,code:failure?.code,status:failure?.status,session:failure?.session,request_id:failure?.requestId,
    message:options.errorMessage?.(error)??(options.detailErrors?failure?.message:undefined),data:options.detailErrors?failure?.data:undefined}
   dispatch({...effect.event,...result,...options.errorFlags?.(error)})
  }
 }

 function click(event: MouseEvent) {
  const target=event.target instanceof Element?event.target.closest<HTMLElement>('button[data-action],a[data-action],[data-self][data-action]'):null
  if (!target || !host.contains(target) || (target instanceof HTMLButtonElement && target.disabled)
    || (target.hasAttribute('data-self') && event.target!==target)) return
  if (target instanceof HTMLAnchorElement) {
   if (event.metaKey||event.ctrlKey||event.shiftKey||event.altKey) return
   event.preventDefault()
  }
  dispatch({type:target.dataset.action??'',value:target.dataset.value,image:target.dataset.image,action:target.dataset.operation})
 }

 function change(event: Event) {
  const target=event.target
  if (!(target instanceof HTMLSelectElement||target instanceof HTMLInputElement||target instanceof HTMLTextAreaElement))return
  if (!target.dataset.action || (target.dataset.event||'change')!==event.type)return
  if (target instanceof HTMLInputElement&&target.type==='file'&&target.dataset.file) {
   const file=target.files?.[0]
   if(file)files.set(target.dataset.file,file)
   else files.delete(target.dataset.file)
   dispatch({type:target.dataset.action,value:file?{name:file.name,size:file.size}:null})
   return
  }
  const checkbox=target instanceof HTMLInputElement&&target.type==='checkbox'
  const number=target instanceof HTMLInputElement&&target.type==='number'
  const value=target instanceof HTMLSelectElement&&target.multiple?Array.from(target.selectedOptions,option=>option.value)
   :checkbox&&target.dataset.value===undefined?target.checked
   :number?(target.value===''?null:target.valueAsNumber)
   :target.dataset.value??target.value
  dispatch({type:target.dataset.action,value,image:target.dataset.image,action:target.dataset.operation})
 }

 function submit(event: SubmitEvent) {
  const form=event.target
  if (!(form instanceof HTMLFormElement)||!form.dataset.submit)return
  event.preventDefault()
  dispatch({type:form.dataset.submit})
 }

 function cancel(event: Event) {
  const dialog=event.target
  if (!(dialog instanceof HTMLDialogElement)||!dialog.dataset.cancel)return
  event.preventDefault()
  dispatch({type:dialog.dataset.cancel})
 }

 host.addEventListener('click',click)
 host.addEventListener('change',change)
 host.addEventListener('input',change)
 host.addEventListener('submit',submit)
 host.addEventListener('cancel',cancel,true)
 const timer=options.pollMs ? window.setInterval(()=>dispatch({type:'poll'}),options.pollMs) : undefined
 void loadBrowserRust().then(instance=>{
  if (disposed) return
  update=browserOperation(instance,name)
  keys=update(JSON.stringify({event:{type:'labels'}})) as string[]
  dispatch({type:'load'})
 }).catch(()=>{if(!disposed)options.failed()})
 return {
  dispatch,
  localize:()=>dispatch({type:'localize'}),
  refresh:()=>dispatch({type:'refresh'}),
  dispose() {
   disposed=true
   host.removeEventListener('click',click)
   host.removeEventListener('change',change)
   host.removeEventListener('input',change)
   host.removeEventListener('submit',submit)
   host.removeEventListener('cancel',cancel,true)
   stream?.abort()
   timeouts.forEach(timer=>window.clearTimeout(timer))
   files.clear()
   window.clearInterval(timer)
  },
 }
}
