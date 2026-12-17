import {invoke} from '@tauri-apps/api/core'
import {records} from './screens/records.ts'

const reader=records(document.body,input=>invoke('records_page',input ?? {}))
window.addEventListener('pagehide',reader.invalidate)
void reader.load()
