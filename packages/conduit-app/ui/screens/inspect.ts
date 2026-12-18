import type {Elements} from '../components/dom.ts'
import {activity} from '../components/activity.ts'
import type {Record as Row, ObjectRow, Relation} from '../display.ts'
import type {Place} from '../components/frame.ts'
import {key,reach,type Inspection,type Evidence} from './snapshot.ts'

export function recordFacts(ui:Elements,row:Row){
  const parts=activity(ui)
  const detail=ui.el('section','details surface',{},ui.el('h2','subhead',{tabindex:'-1'},row.id),
    parts.facts([['Source',row.source],['Time',row.time],['Type',row.kind??null],['Operation',row.operation??null],
      ['Interface',row.interface],['Caller',row.caller??null],['Requester',row.requester],['Approver',row.approver],
      ['Invocation',row.invocation],['Serving',row.serving??null],['Attempt',row.attempt],['Outcome',row.outcome],
      ['Action',row.action??null],['Subject',row.subject??null],['Subject IDs',row.subjects?.join(', ')||null],['Target',row.target??null],['Fleet',row.fleet??null],['Effect',row.effect??null],
      ['Reason',row.reason],['Rule',row.rule]]))
  if(row.outcome==='unknown') detail.appendChild(parts.withheld('retry','Retry',
    'The outcome is unknown. Check the original invocation before any further action.','OPS-009'))
  return detail
}

export function dock(ui:Elements,detail:HTMLElement,close:()=>void){
  const dismiss=ui.button('Close inspector')
  ui.onClick(dismiss,close)
  return ui.el('div','dock',{open:''},dismiss,
    ui.el('aside','inspector',{'aria-label':'Inspector','data-region':'inspector'},detail))
}

// Remember positions by durable identity. Never save a row's body or a request handle.
export function positions(){
  const saved=new Map<string,{top:number,id?:string,offset:number,focus?:string|null,expanded:Set<string>}>()
  const turns=(area:HTMLElement)=>Array.from(area.querySelectorAll('details[data-turn]'))
  function items(area:HTMLElement){return Array.from(area.querySelectorAll<HTMLElement>('[data-stable]'))}
  function offset(item:HTMLElement,area:HTMLElement){
    return (item.getBoundingClientRect?.().top??0)-(area.getBoundingClientRect?.().top??0)
  }
  function save(area:HTMLElement|null,view:string){
    if(!area)return
    const first=items(area).find(i=>offset(i,area)+(i.offsetHeight||1)>0)
    const expanded=new Set(turns(area).filter(t=>t.hasAttribute('open')).map(t=>t.getAttribute('data-turn')!))
    saved.set(view,{expanded,top:area.scrollTop,id:first?.getAttribute('data-stable')??undefined,
      offset:first?offset(first,area):0,focus:area.ownerDocument.activeElement?.getAttribute('data-stable')})
  }
  function restore(area:HTMLElement,view:string){
    const place=saved.get(view)
    if(!place)return
    for(const turn of turns(area)){
      if(place.expanded.has(turn.getAttribute('data-turn')!))turn.setAttribute('open','')
    }
    const rows=items(area)
    const first=rows.find(i=>i.getAttribute('data-stable')===place.id)
    area.scrollTop=first?area.scrollTop+offset(first,area)-place.offset:place.top
    if(place.focus)rows.find(i=>i.getAttribute('data-stable')===place.focus)?.focus({preventScroll:true})
  }
  return {save,restore,clear:()=>saved.clear()}
}

export function recordButton(ui:Elements,row:Row,selected:boolean,open:(button:HTMLButtonElement)=>void){
  const item=activity(ui).record(row,selected)
  item.setAttribute('data-stable',key(row))
  ui.onClick(item,()=>open(item))
  return item
}

// A declaration revision does not date connection state. Once inspected,
// missing current facts stay unknown even when the list showed readiness.
export function readiness(row:ObjectRow,inspection?:Inspection){
  if(!inspection)return {available:String(row.available??'unknown'),reachable:row.reachable??'unknown'}
  const fact=(name:string)=>inspection.facts?.find(f=>f.name===name)?.value??'unknown'
  return {available:fact('Available'),reachable:fact('Reachable')}
}

export function describe(ui:Elements,inspection:Inspection,rows:ObjectRow[],data:Evidence,select:(row:Place)=>void){
  const {el,button}=ui
  const {facts}=activity(ui)
  const detail=el('section','inspect-group')
  const active=rows.find(o=>o.id===inspection.id)
  const chip=(id:string,title:string)=>{
    const other=rows.find(o=>!o.template && o.id===id)
    if(!other?.selection || id===inspection.id)return el('span','muted',{},title+' · '+id+(id===inspection.id?'':' · inspection unavailable (ACC-033)'))
    const target=button(title+' · '+other.name+' · '+id)
    ui.onClick(target,()=>select(other as Place))
    return target
  }
  if(active){
    detail.appendChild(facts([['Kind',active.kind],['Owner',active.owner],['Placed on',active.machine],
      ['Run condition',active.running],['Last heartbeat',active.heartbeat??null],['Declared isolation',active.isolation]]))
    if(active.kind==='Resource') detail.appendChild(el('strong','',{},inspection.inventory?reach(inspection,rows):'Consumer inventory unavailable (LIF-013)'))
    if(active.kind==='Machine'){
      const current=readiness(active,inspection)
      detail.appendChild(facts([['Declared host',active.host??null],['Declared platform',active.platform??null],
        ['Effective availability',current.available],
        ['Reachable',current.reachable],['Prepared','No preparation report'],['Price','No price reported'],['Actual isolation','No Instance evidence']]))
      detail.appendChild(el('h3','label',{},'Placed Resources'))
      for(const row of rows.filter(o=>o.machine===active.id && o.kind==='Resource')) detail.appendChild(chip(row.id,row.name))
      detail.appendChild(el('p','muted',{},'Placement does not establish a running Instance. Current runs unavailable without Instance IDs.'))
    }
  }
  for(const fact of inspection.facts??[]) {
    if(active?.kind==='Machine' && ['Available','Reachable'].includes(fact.name))continue
    detail.appendChild(facts([[fact.name,[fact.value,fact.source,fact.time].filter(Boolean).join(' · ')]]))
  }
  for(const invocation of inspection.unresolved??[]) detail.appendChild(facts([['Needs checking',invocation]]))
  const relations=new Map<string,Relation>()
  for(const g of inspection.relations??[])relations.set(g.id,g)
  if(active?.kind==='Conduit')for(const sibling of data.inspections.values()){
    for(const g of sibling.relations??[]) if(g.id===active.id)relations.set(g.id,g)
  }
  for(const grant of relations.values()){
    const links=el('article','link',{},chip(grant.id,grant.name),facts([
      ['Grant',grant.state==='ready'?'Open · current usability unverified':grant.state],
      ['Protocol',grant.protocol],['Operations',grant.operations.join(', ')],['Enforcement','No enforcement report'],
      ['Ended',grant.end],['Opening',grant.provenance.join(' · ')||null]]))
    links.appendChild(chip(grant.consumer,'Consumer'))
    links.appendChild(chip(grant.target,'Target'))
    detail.appendChild(links)
  }
  return detail
}
