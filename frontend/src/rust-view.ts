import {browserOperation,loadBrowserRust} from './gateway/playground-stream.js'

type ViewEvent = {type:string, value?:unknown, image?:string, action?:string}
type Effect = {event:ViewEvent} & (
 {kind:'request',path:string,body?:unknown,method?:string} | {kind:'copy'|'confirm',text:string} | {kind:'focus',target:string}
) | (
 {kind:'notify',name:string,value?:unknown}
)
type ViewReply = {html:string, state:unknown, effects:Effect[]}

export function mountRustView(host: HTMLElement, name: string, options: {
 request: (path:string,body?:unknown,method?:string)=>Promise<unknown>
 translate: (label:string)=>string
 context?: ()=>unknown
 receive?: (state:unknown)=>void
 notify?: (name:string,value:unknown)=>void
 detailErrors?: boolean
 pollMs?: number
 failed: ()=>void
}) {
 let disposed = false
 let update: ((input:string)=>unknown)|undefined
 let keys: string[] = []
 let state: unknown
 let markup = ''

 function dispatch(event: ViewEvent) {
  if (disposed || !update) return
  try {
   const labels=Object.fromEntries(keys.map(key=>[key,options.translate(key)]))
   const reply=update(JSON.stringify({state,event,labels,context:options.context?.()})) as ViewReply
   state=reply.state
   if (reply.html!==markup) {
    const focus = host.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.focus : undefined
    host.innerHTML=markup=reply.html
    if (focus) {
     Array.from(host.querySelectorAll<HTMLElement>('[data-focus]'))
      .find(element=>element.dataset.focus===focus)?.focus({preventScroll:true})
    }
   }
   options.receive?.(state)
   for (const effect of reply.effects) void perform(effect)
  } catch {
   options.failed()
  }
 }

 async function perform(effect: Effect) {
  if (effect.kind==='notify') {
   options.notify?.(effect.name,effect.value)
   return
  }
  try {
   let value: unknown
   let ok=true
   if (effect.kind==='request') value=await options.request(effect.path,effect.body,effect.method)
   else if (effect.kind==='copy') await navigator.clipboard.writeText(effect.text)
   else if (effect.kind==='confirm') ok=window.confirm(effect.text)
   else if (effect.kind==='focus') {
    const target=host.querySelector<HTMLElement>('#'+CSS.escape(effect.target))
    target?.focus({preventScroll:true})
    target?.scrollIntoView({block:'start'})
   }
   dispatch({...effect.event,...{ok,value}})
  } catch (error) {
   const failure=error as {code?:string,status?:number,session?:boolean,message?:string}
   const result={ok:false,code:failure?.code,status:failure?.status,session:failure?.session,
    message:options.detailErrors?failure?.message:undefined}
   dispatch({...effect.event,...result})
  }
 }

 function click(event: MouseEvent) {
  const target=event.target instanceof Element?event.target.closest<HTMLButtonElement>('button[data-action]'):null
  if (!target || !host.contains(target) || target.disabled) return
  dispatch({type:target.dataset.action??'',value:target.dataset.value,image:target.dataset.image,action:target.dataset.operation})
 }

 function change(event: Event) {
  const target=event.target
  if (target instanceof HTMLSelectElement && target.dataset.action) {
   dispatch({type:target.dataset.action,value:target.value})
  }
 }

 host.addEventListener('click',click)
 host.addEventListener('change',change)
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
   window.clearInterval(timer)
  },
 }
}
