import {browserOperation, loadBrowserRust} from './gateway/playground-stream.js'

export type Timing={samples:number,p50_ms:number|null,p95_ms:number|null}
export type Statistics={
 window:{hours:number,from:string,until:string},min_p95_samples:number,
 first_queue_wait:Timing,
 attempts:{succeeded:number,failed:number,cancelled:number,failure_rate:number|null,occupancy:Timing},
 permits:{occupancy:Timing}
}
export type Resources={cpu_millicores:number,memory_mib:number,gpu_slots:number,gpu_memory_mib:number}
export type Permit={permit_id:string,app_id:string,executor_id:string,node_id:string,placements?:{node_id:string,resources:Resources}[]|null,state:string,model_id?:string|null,parent_task_id?:string|null,resources:Resources,delegated_resources?:Resources,evidence?:string|null,created_at:string,released_at?:string|null}

type ActivityRow = {budget: Resources; duration: string}
type PermitClock = Pick<Permit, 'state' | 'created_at' | 'released_at'>

function clock(permit: PermitClock, nowMs: number) {
 const createdMs = Date.parse(permit.created_at)
 const releasedMs = permit.released_at ? Date.parse(permit.released_at) : null
 return {state:permit.state, createdMs, releasedMs, nowMs}
}

export function activityRenderer(instance: WebAssembly.Instance) {
 const invoke = browserOperation(instance, 'activity')
 const calculate = (input: unknown) => invoke(JSON.stringify(input))
 return {
  permitBudget: (permit: Permit) => calculate({kind:'budget', permit}) as Resources,
  occupancyMs: (permit: PermitClock, now: number) => calculate({kind:'occupancy', ...clock(permit, now)}) as number | null,
  elapsed: (permit: PermitClock, now: number) => calculate({kind:'elapsed', ...clock(permit, now)}) as string,
  duration: (ms?: number | null) => calculate({kind:'duration', ms}) as string,
  rows: (permits: Permit[], now: number) => calculate({
   items:permits.map(permit=>({permit, ...clock(permit, now)})),
  }) as ActivityRow[],
 }
}

export async function loadActivityRenderer() {
 return activityRenderer(await loadBrowserRust())
}
