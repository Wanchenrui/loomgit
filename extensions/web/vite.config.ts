import {diffBuild,diffChunks} from '../../packages/ui-kit/diff-build.mjs'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
export default defineConfig({ base: './', plugins: [react(),diffBuild], build:{...diffChunks,outDir:"release-0.8.0",emptyOutDir:false} })
