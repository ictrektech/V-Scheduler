import {browserOperation} from './gateway/playground-stream.js'

let read
export function useNodeIdentity(browserRust){
 read=browserOperation(browserRust,'node_identity')
}
export function nodeIdentity(node){
 return read(JSON.stringify(node??null))
}
