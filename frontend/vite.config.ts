import {fileURLToPath} from 'node:url'
import {defineConfig,searchForWorkspaceRoot} from 'vite'
import vue from '@vitejs/plugin-vue'

export default defineConfig({
  plugins:[vue()],
  base:'./',
  server:{
    fs:{allow:[
      searchForWorkspaceRoot(process.cwd()),
      fileURLToPath(new URL('../providers/presets.json',import.meta.url)),
    ]},
  },
})
