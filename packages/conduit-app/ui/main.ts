import {invoke} from '@tauri-apps/api/core'
import {interact} from './screens/interact.ts'

const reader=interact(document.body,{
  refresh:()=>invoke('refresh'),
  submit:input=>invoke('submit_read',input),
  select:input=>invoke('select_entry',input),
  records:input=>invoke('open_records',input)
})
window.addEventListener('pagehide',reader.invalidate)
window.addEventListener('focus',reader.resume)
window.addEventListener('online',reader.refresh)
void reader.refresh()
