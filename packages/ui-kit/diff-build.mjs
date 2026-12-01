// The diff renderer imports every Lowlight grammar by default. Keep its adapter and
// select the upstream common language set (C/C++, Java, Rust, JS/TS, XML and others).
export const diffBuild = {
  name: 'loomgit-diff-languages',
  transform(code, id) {
    if (!id.replaceAll('\\','/').includes('/@git-diff-view/lowlight/dist/esm/')) return
    return code.replace("import { createLowlight, all } from 'lowlight'", "import { createLowlight, common as all } from 'lowlight'")
  },
}
export const diffChunks = {
  rollupOptions: {output: {onlyExplicitManualChunks:true, manualChunks(id) {
    if (/[/\\](?:highlight\.js|lowlight)[/\\]/.test(id)) return 'diff-languages'
    if (id.includes('@git-diff-view')) return 'diff-view'
  }}},
}
