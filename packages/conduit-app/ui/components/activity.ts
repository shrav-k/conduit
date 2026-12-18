import type {Elements, Identity, Tone} from './dom.ts'
import type {Action, Delay, Record as RecordRow} from '../display.ts'
import {receiptVisible} from './keyboard.ts'
import {tokens} from './tokens.ts'

export function activity(ui:Elements) {
  const {el, button, identity, mark, status} = ui

  function withheld(id:string, label:string, message:string, basis:string) {
    const description=id+'-why'
    return el('div','withheld',{'data-state':'withheld'},
      button(label,'secondary',{'aria-disabled':'true','aria-describedby':description}),
      el('div','explanation',{id:description},el('strong','',{},'Withheld locally'),' · ',message,
        el('span','basis mono',{},basis)))
  }

  function queue(item:Action, actor:Identity, shape:'card'|'row', select:(source:HTMLButtonElement)=>void,reason='Eligible action · Interface') {
    const pick=el('button','pick',{type:'button','data-stable':'action-'+item.id},
      el('span','item-kind label',{},reason),
      el('span','item-title',{},item.id),el('span','deadline',{},'Inspect current status'))
    ui.onClick(pick,()=>select(pick))
    return el('article','queue '+shape,{},el('div','item-body',{},mark('ember','small'),pick),
      el('div','item-bottom',{},identity(actor)))
  }

  function delay(d:Delay) {
    return el('section','delay surface',{'aria-label':'Inspection-only delay'},
      el('h3','label',{},'Status · Inspection only'),
      el('div','inline',{},el('code','',{},d.id),el('strong','',{},d.kind),
        el('span','',{},d.subjects.join(' · ')),el('span','',{},'Expires '+d.expiry),status(d.state,'warning')))
  }

  function facts(rows:[string,string|null][]) {
    return el('dl','facts',{},...rows.flatMap(([label,value])=>value===null ? [] :
      [el('dt','label',{},label),el('dd','',{},value)]))
  }

  function record(row:RecordRow, selected:boolean) {
    const result=row.outcome ?? row.reason ?? 'No outcome reported'
    const tone:Tone=result==='succeeded'?'success':result==='failed'?'error':result==='unknown'?'unknown':'neutral'
    return el('button','record',{type:'button','aria-pressed':String(selected)},
      el('span','record-time mono',{},row.time),mark('pearl'),
      el('span','record-body',{},el('strong','',{},row.interface ?? row.requester ?? 'Actor unavailable'),
        el('code','',{},row.invocation ?? 'Invocation unavailable'),
        el('span','meta mono',{},[row.source,row.id,row.rule].filter(Boolean).join(' · '))),
      status(result,tone))
  }

  function receipt(actor:Identity, message:string, invocation:string, open?:()=>void) {
    const view=button('View record')
    if(open) ui.onClick(view,open)
    const receipt=el('div','receipt',{role:'status','aria-live':'polite','aria-atomic':'true'},
      el('div','receipt-body',{},identity(actor),el('strong','',{},message),el('code','',{},invocation)),
      open ? view : undefined)
    let hovered=false
    let expired=false
    const start=performance.now()
    function expire(){
      if (!receiptVisible(performance.now()-start,hovered,receipt.contains(receipt.ownerDocument.activeElement))) {
        expired=true
        receipt.parentNode?.removeChild(receipt)
      }
    }
    receipt.addEventListener('mouseenter',()=>{hovered=true})
    receipt.addEventListener('mouseleave',()=>{hovered=false; expire()})
    receipt.addEventListener('focusout',()=>queueMicrotask(expire))
    const timer=setTimeout(expire,tokens.motion.receiptMinimum+1)
    return {node:receipt,expired:()=>expired,cancel:()=>clearTimeout(timer)}
  }
  return {withheld,queue,delay,facts,record,receipt}
}
