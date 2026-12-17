import type {Elements,Identity} from './dom.ts'
import type {ObjectRow} from '../display.ts'
import {groupIndex,regionAfter,type Region} from './keyboard.ts'

export type Place = ObjectRow & {selection:string}
export function frame(ui:Elements, actor:Identity, content:HTMLElement, options:{
  client:string, waiting?:number, fleets?:Place[], selected?:Place, forms?:boolean,
  dashboard?:()=>void, reads?:()=>void, select?:(place:Place)=>void, refresh?:()=>void, records?:()=>void
}) {
  const {el,button,mark,identity}=ui
  const binding=el('button','binding',{type:'button','data-region':'identity','aria-expanded':'false'},
    el('span','person',{'aria-hidden':'true'}),identity(actor))
  const client=el('span','client mono',{},'Client · '+options.client)
  binding.addEventListener('click',()=>{
    if(client.parentNode) binding.removeChild(client)
    else binding.appendChild(client)
    binding.setAttribute('aria-expanded',String(!!client.parentNode))
  })
  const rail=el('nav','rail',{'aria-label':'Places','data-region':'places'})
  const tools=el('div','tools')
  if (options.dashboard) {
    const dashboard=el('button','place',{type:'button','aria-current':!options.selected&&!options.forms?'page':undefined},
      el('span','grid-icon',{'aria-hidden':'true'},'⊞'),el('span','place-label',{},'Dashboard'),
      options.waiting ? el('span','count total',{},String(options.waiting),el('span','sr-only',{},' waiting')) : undefined)
    dashboard.addEventListener('click',options.dashboard)
    rail.appendChild(dashboard)
    const group=el('div','rail-group',{},el('h2','label',{},'Fleets'))
    for (const place of options.fleets ?? []) {
      const pick=el('button','place',{type:'button','aria-current':options.selected?.id===place.id?'page':undefined},
        mark('cobalt','small'),el('span','place-label',{},place.name))
      pick.addEventListener('click',()=>options.select?.(place))
      group.appendChild(pick)
    }
    if (options.fleets?.length) rail.appendChild(group)
    const segments=el('div','segments',{role:'group','aria-label':'View','data-region':'views'})
    for(const [name,active,go] of [['Interact',!options.forms,options.dashboard],['Read forms',!!options.forms,options.reads]] as const) {
      const tab=el('button','segment',{type:'button','aria-pressed':String(active)},name)
      if(go) tab.addEventListener('click',go)
      segments.appendChild(tab)
    }
    tools.appendChild(segments)
  } else {
    rail.appendChild(el('h2','label',{},options.refresh?'Dashboard':'Records'))
  }
  const actions=el('div','inline',{'data-region':'command'})
  for(const [name,go] of [['Refresh',options.refresh],['Records',options.records]] as const) {
    if (!go) continue
    const action=button(name)
    action.addEventListener('click',go)
    actions.appendChild(action)
  }
  tools.appendChild(actions)
  content.setAttribute('data-region','content')
  content.classList.add('content')
  return el('div','frame',{},binding,rail,tools,content)
}

export function keyboard(root:HTMLElement, close:()=>void) {
  // Disabling the native drop handler alone can leave HTML input drops enabled.
  for(const name of ['dragover','drop']) root.addEventListener(name,event=>event.preventDefault(),true)
  root.addEventListener('keydown',event=>{
    if (event.key==='Escape') { close(); return }
    const current = root.ownerDocument.activeElement
    const region = current?.closest<HTMLElement>('[data-region]')?.getAttribute('data-region') as Region|null
    if (!current || !region) return
    if (event.key==='F6' || (event.ctrlKey && event.shiftKey && ['BracketLeft','BracketRight'].includes(event.code))) {
      event.preventDefault()
      let next=region
      for(let n=0;n<6;n++){
        next=regionAfter(next,event.key==='F6'?event.shiftKey:event.code==='BracketLeft',!!root.querySelector('.dock'))
        const area=root.querySelector<HTMLElement>('[data-region="'+next+'"]')
        const target=area?.matches('button')?area:area?.querySelector<HTMLElement>('h1,button,summary')
        if(target) { target.focus(); break }
      }
    } else if(region==='places'||region==='views') {
      const buttons=Array.from(root.querySelectorAll<HTMLButtonElement>('[data-region="'+region+'"] button'))
      const index=groupIndex(event.key,buttons.findIndex(b=>b===current),buttons.length)
      if (index!==undefined) {event.preventDefault(); buttons[index]?.focus()}
    }
  })
}
