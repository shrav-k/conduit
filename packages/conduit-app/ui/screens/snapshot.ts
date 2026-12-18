import type {Instance, ObjectRow, Record as Row, Snapshot, View, Delay, ClientRow} from '../display.ts'

type Data<T extends View['view']> = Extract<View,{view:T}>['data']
export type Inspection=Data<'inspection'>
export const key=(row:Row)=>JSON.stringify([row.source,row.id])

// Keep source order. Shared timestamps, labels and actors are never joins.
export function turns(records:Row[],kind:string,id:string){
  const direct=(row:Row)=>row.subjects?.includes(id)||row.target===id||row.subject===id||
    (kind==='Fleet'&&row.fleet===id)
  const roots=new Set(records.filter(direct).flatMap(r=>r.invocation?[r.invocation]:[]))
  const groups=new Map<string,Row[]>()
  const separate:Row[]=[]
  for(const row of records){
    const turn=row.serving && roots.has(row.serving)?row.serving:
      row.invocation && roots.has(row.invocation)?row.invocation:null
    if(turn && !(kind==='Fleet' && row.fleet && row.fleet!==id)){
      const group=groups.get(turn) ?? []
      group.push(row)
      groups.set(turn,group)
    }else if(direct(row)) separate.push(row)
  }
  return {groups,separate}
}

export function evidence(snapshot?:Snapshot|null){
  const inspections=new Map<string,Inspection>()
  const details=new Map<string,Data<'detail'>>()
  const pending=new Map<string,Delay>()
  const delays=new Map<string,Delay>()
  const records=new Map<string,Row>()
  const unresolved=new Set<string>()
  const failures=new Map<string,Row>()
  const historical=new Map<string,Row>()
  let clients:ClientRow[]|undefined
  let listed:ObjectRow[]|undefined
  let complete=false
  let gaps=false
  let unidentified=false
  function subjects(data:Inspection|Data<'objects'>){
    for(const p of data.pending??[]) pending.set(p.id,p)
    for(const d of data.delays) delays.set(d.id,d)
  }
  for(const report of snapshot?.reports??[]) {
    if(report.outcome.state!=='succeeded')continue
    const view=report.outcome.result
    switch(view.view){
      case 'objects':listed=view.data.objects;subjects(view.data);break
      case 'inspection':
        inspections.set(view.data.id,view.data)
        subjects(view.data)
        for(const id of view.data.unresolved??[]) unresolved.add(id)
        break
      case 'detail':details.set(view.data.id,view.data);break
      case 'clients':clients=view.data;break
      case 'records':
        for(const row of view.data.records) records.set(key(row),row)
        gaps ||= view.data.gaps.length>0
        complete=view.data.complete && !view.data.next && !gaps
        break
    }
  }
  for(const row of records.values()){
    if(row.outcome==='failed' && !row.reason){
      if(row.invocation && row.attempt) failures.set(JSON.stringify([row.invocation,row.attempt]),row)
      else unidentified=true
    }
    if(row.invocation && row.outcome==='unknown') historical.set(row.invocation,row)
  }
  // Only current unreconciled IDs establish outstanding work. An old unknown
  // Record remains visible even after a later reconciliation.
  const runs=new Map<string,Instance>()
  for(const run of snapshot?.instances??[]) if(run.id) runs.set(run.id,run)
  const instances=[...runs.values()]
  return {listed,inspections,details,clients,pending,delays,records:[...records.values()],
    complete,failedComplete:complete&&!unidentified,inspected:snapshot?.inspected??false,
    unresolved,historical,failed:[...failures.values()],instances,known:snapshot?.instances!=null,
    running:instances.filter(r=>r.state==='running'),ended:instances.filter(r=>r.state==='ended')}
}

export type Evidence=ReturnType<typeof evidence>

export function reach(inspection:Inspection,rows:ObjectRow[]){
  const open=inspection.relations.filter(g=>g.target===inspection.id && g.state==='ready')
  const consumers=new Set(open.map(g=>g.consumer))
  if(!consumers.size) return 'No one can use this yet'
  const visible=rows.filter(r=>!r.template && consumers.has(r.id))
  const agents=visible.every(r=>r.kind==='Agent')
  const noun=agents?'Agent':'consumer'
  return (visible.length?'Used by '+visible.length+' '+noun+(visible.length===1?'':'s'):'Used by others you can’t see')+
    (visible.length && visible.length<consumers.size?' and others you can’t see':'')
}

export function members(rows:ObjectRow[],fleet:string,subjects:string[]){
  return subjects.some(id=>id===fleet||rows.some(o=>o.id===id && o.kind==='Agent' && o.owner===fleet))
}

export function range(rows:Row[]){
  const ends=[rows[0],rows.at(-1)]
  return rows.length?'Loaded in source order · '+ends.map(r=>r!.source+' / '+r!.id+' · '+r!.time).join(' to '):'No Records loaded'
}
