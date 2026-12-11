import {loadBrowserRust} from './gateway/playground-stream.js'
import {useBrowserLocale} from './locale.js'
import {mountScheduler} from './browser-shell.js'

const root=document.getElementById('app')
void loadBrowserRust().then(browserRust=>{
 useBrowserLocale(browserRust)
 mountScheduler(root,browserRust)
}).catch(()=>{
 const message=document.createElement('p')
 message.setAttribute('role','alert')
 message.textContent='Unable to start V-Scheduler. Refresh to retry.'
 root.replaceChildren(message)
})
