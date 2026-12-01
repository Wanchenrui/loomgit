export const diffBuild: {name:string;transform(code:string,id:string):string|undefined}
export const diffChunks: {rollupOptions:{output:{onlyExplicitManualChunks:boolean;manualChunks(id:string):string|undefined}}}
