import type {Elements, Tone} from './dom.ts'
import type {Local, Outcome} from '../display.ts'

const responses = {
  loading:['Loading','info'], clear:['Nothing waiting for this Interface','success'],
  unread:['Read incomplete','warning'], replaced:['Connection changed','warning'],
  offline:['Offline','warning'], stale:['Stale','warning'], superseded:['Superseded','warning'],
  refused:['Refused','error'], uncertain:['Outcome unknown · Needs checking','unknown'],
  gap:['History gap','unknown'], accepted:['Task accepted','info'],
  invalid:['Invalid','error'], unauthenticated:['Authentication required','warning'],
  frozen:['Client frozen','warning'], conflict:['Conflict','warning'], failed:['Failed','error'],
  unknown:['Outcome unknown · Needs checking','unknown'], unavailable:['Unavailable','warning'],
  paused:['Client paused','warning'], withheld:['Withheld locally','warning']
} as const satisfies Record<string,readonly [string,Tone]>

export function response(ui:Elements, state:keyof typeof responses, text:string, basis?:string) {
  const {el,status}=ui
  const [label,tone]=responses[state]
  return el('div','response',{'data-state':state},
    el('div','message',{role:'status','aria-live':'polite',tabindex:'0'},
      status(label,tone),el('p','',{},text),basis ? el('code','basis',{},basis) : undefined))
}

export function local(ui:Elements, reason:Local) {
  if(reason.kind==='action-unavailable')return response(ui,'refused',reason.detail,reason.rule)
  if(reason.kind==='unread'||reason.kind==='replaced') return response(ui,reason.kind,reason.detail,reason.rule)
  const state = reason.kind === 'uncertain' ? 'uncertain' : reason.kind === 'local-unavailable' ? 'offline'
    : reason.rule === 'LIF-031' ? 'stale' : reason.rule === 'IFC-062' ? 'superseded' : 'withheld'
  return response(ui,state, reason.detail + ' Refresh to check access or use the CLI.',reason.rule)
}

export function explanation(ui:Elements, outcome:Exclude<Outcome,{state:'succeeded'}>) {
  if (outcome.state==='local') return local(ui,outcome.result)
  if (outcome.state==='accepted') return response(ui,'accepted','Task '+outcome.result.taskId+' is still pending. Check its status in the CLI.')
  const d=outcome.result
  return response(ui,outcome.state,d.title+' · '+d.detail+' Check the original request in the CLI.',d.status+' · '+d.rule)
}

export function failure(reason:unknown):Local {
  if (reason && typeof reason==='object' && 'rule' in reason && typeof reason.rule==='string'
    && 'detail' in reason && typeof reason.detail==='string' && 'kind' in reason && typeof reason.kind==='string') {
    return {rule:reason.rule,detail:reason.detail,kind:reason.kind}
  }
  return {kind:'local-unavailable',rule:'IFC-061',detail:'The native reader is unavailable or the reply was lost.'}
}

export function bindingLost(reason:Local) {
  return reason.kind==='replaced' ||
    (reason.rule==='IFC-062' && reason.kind!=='unread' && reason.kind!=='uncertain')
}

export function revoked(outcome: Outcome) {
  return ['unauthenticated','frozen','paused','refused'].includes(outcome.state)
    || (outcome.state==='local' && bindingLost(outcome.result))
}
