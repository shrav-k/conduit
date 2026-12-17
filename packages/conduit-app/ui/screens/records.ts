import {activity} from '../components/activity.ts'
import {elements} from '../components/dom.ts'
import {frame,keyboard} from '../components/frame.ts'
import {explanation,local,failure,response,revoked} from '../components/response.ts'
import {sameActor} from './interact.ts'
import type {Identity,Next,Page,Record as Row,Gap} from '../display.ts'

type Records = Extract<Page,{page:'records'}>

export function records(root:HTMLElement, read:(request?:Next)=>Promise<Records>) {
  const ui=elements(root.ownerDocument)
  const {el,button}=ui
  const parts=activity(ui)
  let actor:Identity|undefined
  let generation:string|undefined
  let invocation:string|null=null
  let next:Next|undefined
  let complete=false
  let busy=false
  let notice:HTMLElement|undefined
  const rows:Row[]=[]
  const gaps:Gap[]=[]
  let selected:Row|undefined
  let closed=false

  function clear(message:HTMLElement) {
    closed=true
    actor=generation=next=selected=undefined
    invocation=null
    rows.length=gaps.length=0
    notice=message
    render()
    root.querySelector<HTMLElement>('.message')?.focus()
  }

  function render() {
    const body=el('main','records',{},el('h1','heading',{tabindex:'-1'},'Records'))
    if(generation) {
      body.appendChild(el('p','muted',{},invocation?'Invocation · '+invocation:'Filtered Interface records'))
      body.appendChild(el('p','label',{},complete && !gaps.length?'Complete for this selection':'Partial · Loaded pages only'))
    }
    if(notice) body.appendChild(notice)
    for(const gap of gaps) body.appendChild(response(ui,'gap',
      [gap.source,gap.cause,...gap.ids].join(' · ')+'. Check history in the CLI.','REC-008'))
    for(const row of rows) {
      const item=parts.record(row,row===selected)
      item.addEventListener('click',()=>{
        selected=row
        render()
        root.querySelector<HTMLElement>('.details h2')?.focus()
      })
      body.appendChild(item)
    }
    if(!rows.length && generation) body.appendChild(el('p','',{},'No matching records on the loaded pages.'))
    if(selected) {
      const row=selected
      const detail=el('section','details surface',{},el('h2','subhead',{tabindex:'-1'},row.id),
        parts.facts([['Source',row.source],['Time',row.time],['Interface',row.interface],
          ['Requester',row.requester],['Approver',row.approver],['Invocation',row.invocation],
          ['Attempt',row.attempt],['Outcome',row.outcome],['Reason',row.reason],['Rule',row.rule]]))
      if(row.outcome==='unknown') detail.appendChild(parts.withheld('retry','Retry',
        'The outcome is unknown. Check the original invocation before any further action.','OPS-009'))
      body.appendChild(el('div','panels',{},detail))
    }
    if(next) {
      const more=button('Next page')
      more.addEventListener('click',()=>void load())
      body.appendChild(more)
    }
    root.textContent=''
    root.appendChild(frame(ui,{installation:actor?.installation ?? 'No installation',
      actingAs:actor?.interface ?? 'No Interface',selectionOnly:!!actor&&!generation},body,{client:actor?.admission ?? 'No active client'}))
  }
  function invalidate(){
    clear(response(ui,'superseded','This view is no longer current. Reopen Records from the main window.','IFC-062'))
  }
  async function load() {
    if(busy||closed||(generation&&!next)) return
    busy=true
    const previous=rows.length
    try {
      const page=await read(next)
      if(closed) return
      if(page.page!=='records'||(generation!==undefined && (page.generation!==generation||page.invocation!==invocation))
        || (actor && !sameActor(actor,page.report.actor))) return invalidate()
      const outcome=page.report.outcome
      if(outcome.state!=='succeeded') {
        if(revoked(outcome)) return clear(explanation(ui,outcome))
        actor=page.report.actor
        notice=explanation(ui,outcome)
        next=undefined
        closed=true
      } else {
        const view=outcome.result
        if(view.view!=='records') return invalidate()
        actor=page.report.actor
        invocation=page.invocation
        generation=page.generation
        for(const row of view.data.records) {
          if(invocation!==null && row.invocation!==invocation) return invalidate()
          if(!rows.some(r=>r.source===row.source && r.id===row.id)) rows.push(row)
        }
        gaps.push(...view.data.gaps)
        complete=view.data.complete
        next=view.data.next?{generation,next:view.data.next}:undefined
        notice=undefined
      }
      render()
      const target=notice ? root.querySelector<HTMLElement>('.message') :
        (previous ? root.querySelectorAll<HTMLButtonElement>('.record')[previous] : undefined)
      const destination=target ?? root.querySelector('h1')
      destination?.focus()
    } catch(reason) {
      clear(local(ui,failure(reason)))
    } finally {busy=false}
  }
  keyboard(root,()=>root.querySelector<HTMLElement>('.record[aria-pressed=true]')?.focus())
  return {load,invalidate}
}
