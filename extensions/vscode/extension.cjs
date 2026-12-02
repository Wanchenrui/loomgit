const vscode = require('vscode')
const {spawn} = require('node:child_process')
const readline = require('node:readline')
const fs = require('node:fs')
const path = require('node:path')
const {randomBytes} = require('node:crypto')

function activate(context) {
  let child, panel, editor, sequence = 0
  let git = null, repoPath = '', latest, epoch = 0
  const clients = new Set(), pending = new Map()
  const renderedRepo = new WeakMap()
  const pathKey = value => process.platform === 'win32' ? path.normalize(value).toLowerCase() : value
  const changes = new vscode.EventEmitter()
  const status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 40)
  status.command = 'loomgit.open'
  const own = (...items) => context.subscriptions.push(...items)
  own(changes, status)
  const decorations = vscode.window.registerFileDecorationProvider({
    onDidChangeFileDecorations: changes.event,
    provideFileDecoration(uri) {
      if (git || !latest || uri.scheme !== 'file') return
      const relative = path.relative(latest.path, uri.fsPath).split(path.sep).join('/')
      const file = latest.files.find(f => f.path === relative)
      if (file) return {badge: (file.workingDir.trim() || file.index.trim() || 'M')[0], tooltip:'LoomGit · 工作区变更', propagate:true}
    }
  })
  own(decorations)
  function publish(snapshot) {
    latest = snapshot
    changes.fire(undefined)
    status.text = snapshot ? '$(git-branch) ' + snapshot.currentBranch + ' · ' + snapshot.files.length : '$(git-branch) LoomGit'
    if (git || !snapshot) status.hide()
    else status.show()
  }
  function start() {
    if (child) return child
    const bin = path.join(context.extensionPath, 'bin', process.platform === 'win32' ? 'loomgit-daemon.exe' : 'loomgit-daemon')
    const proc = spawn(bin, ['--stdio'], {stdio:['pipe','pipe','ignore'],windowsHide:true})
    child = proc
    function stopped(error) {
      if (child !== proc) return
      child = null
      for (const call of pending.values()) call.reject(error)
      pending.clear()
    }
    proc.once('error', stopped)
    proc.once('exit', () => stopped(new Error('LoomGit 守护进程已退出。')))
    readline.createInterface({input:proc.stdout}).on('line', line => {
      let frame
      try { frame = JSON.parse(line) } catch {return}
      if (frame.id !== undefined) {
        const call = pending.get(frame.id)
        pending.delete(frame.id)
        if (frame.error) call?.reject(new Error(frame.error.message))
        else call?.resolve(frame.result)
      } else if (frame.method === 'auth.prompt') {
        void vscode.window.showInputBox({prompt:String(frame.params.prompt),password:true,ignoreFocusOut:true})
          .then(value => rpc('auth.reply',{requestId:frame.params.requestId,value:value ?? null})).then(undefined, report)
      } else {
        for (const web of clients) void web.postMessage(frame)
        if (frame.method === 'repository.changed' && frame.params.repoPath === repoPath) void refresh(false).catch(report)
      }
    })
    return proc
  }
  function rpc(method, params = {}) {
    const proc = start(), id = ++sequence
    return new Promise((resolve,reject) => {
      pending.set(id,{resolve,reject})
      proc.stdin.write(JSON.stringify({jsonrpc:'2.0',id,method,params}) + '\n', error => {
        if (error) {pending.delete(id); reject(error)}
      })
    })
  }
  function report(e) { void vscode.window.showErrorMessage(String(e.message || e)) }
  function selectedPath() {
    const uri = vscode.window.activeTextEditor?.document.uri
    const repository = uri && git?.getRepository(uri) || git?.repositories?.[0]
    return repository?.rootUri.fsPath || (uri && vscode.workspace.getWorkspaceFolder(uri)?.uri.fsPath) || vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || ''
  }
  async function refresh(open = true) {
    const version = ++epoch
    const selected = open ? selectedPath() : repoPath
    if (!selected) {repoPath = ''; publish(null); return}
    const snapshot = await rpc(open ? 'repository.open' : 'repository.snapshot', {repoPath:selected})
    if (version !== epoch) return
    const switched = pathKey(repoPath) !== pathKey(snapshot.path)
    repoPath = snapshot.path
    publish(snapshot)
    if (switched) for (const web of clients) render(web)
  }
  let gitListeners = []
  async function syncGit() {
    const extension = vscode.extensions.getExtension('vscode.git')
    const enabled = vscode.workspace.getConfiguration('git').get('enabled',true)
    const api = extension && enabled ? (await extension.activate()).getAPI(1) : null
    for (const item of gitListeners) item.dispose()
    gitListeners = []
    git = api
    if (api) gitListeners.push(api.onDidOpenRepository(() => void refresh().catch(report)),api.onDidCloseRepository(() => void refresh().catch(report)))
    await refresh()
  }
  const assets = vscode.Uri.joinPath(context.extensionUri, 'web')
  function render(web) {
    const target = repoPath || selectedPath()
    const key = pathKey(target)
    // The Git extension may discover the active repository after this panel opens.
    // Keep its existing iframe (and pending edits) when both paths denote the same root.
    if (renderedRepo.get(web) === key) return
    const nonce = randomBytes(16).toString('hex')
    const source = fs.readFileSync(path.join(assets.fsPath,'index.html'),'utf8')
    const url = name => web.asWebviewUri(vscode.Uri.joinPath(assets,...name.replace(/^\.\//,'').split('/'))).toString()
    const html = source.replace(/(src|href)="([^"]+)"/g, (_, attr, file) => attr+'="'+url(file)+'"').replace(/<script /g,'<script nonce="'+nonce+'" ')
    web.html = html.replace('<head>', '<head><meta http-equiv="Content-Security-Policy" content="default-src \'none\'; script-src \'nonce-'+nonce+'\' '+web.cspSource+'; style-src '+web.cspSource+' \'unsafe-inline\'; font-src '+web.cspSource+'; img-src '+web.cspSource+' data:"><script nonce="'+nonce+'">window.loomgitRepo='+JSON.stringify(target).replace(/</g,'\\u003c')+'</script>')
    renderedRepo.set(web,key)
  }
  function mount(web, parent) {
    web.options = {enableScripts:true,localResourceRoots:[assets]}
    clients.add(web)
    const subscription = web.onDidReceiveMessage(async frame => {
      if (frame.method === 'host.escape') {await hide(); return}
      if (frame.jsonrpc !== '2.0' || !Number.isSafeInteger(frame.id)) return
      let reply
      try {
        const result = await rpc(frame.method, frame.params)
        if (frame.method === 'host.openWorktree') {
          await vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.file(result.path), true)
        }
        reply = {result}
      } catch(e){reply = {error:{code:-32000,message:e.message}}}
      await web.postMessage({jsonrpc:'2.0',id:frame.id,...reply})
    })
    parent.onDidDispose(() => {clients.delete(web); subscription.dispose()})
    render(web)
  }
  async function hide() {
    if (editor && !editor.document.isClosed) await vscode.window.showTextDocument(editor.document, {viewColumn:editor.viewColumn,preserveFocus:false,selection:editor.selection})
    else if (panel?.active) panel.dispose()
    else await vscode.commands.executeCommand('workbench.action.focusActiveEditorGroup')
  }
  function show() {
    if (vscode.window.activeTextEditor) editor = vscode.window.activeTextEditor
    if (panel) {panel.reveal(vscode.ViewColumn.Active); return}
    panel = vscode.window.createWebviewPanel('loomgit.workbench','LoomGit 织仓',vscode.ViewColumn.Active,{enableScripts:true,retainContextWhenHidden:true})
    mount(panel.webview,panel)
    panel.onDidDispose(() => {panel = null})
  }
  own(vscode.commands.registerCommand('loomgit.open',show),vscode.commands.registerCommand('loomgit.hide',hide),
    vscode.window.registerWebviewViewProvider('loomgit.sidebar',{resolveWebviewView(view){mount(view.webview,view)}},{webviewOptions:{retainContextWhenHidden:true}}),
    vscode.workspace.onDidChangeConfiguration(event => {if(event.affectsConfiguration('git.enabled')) void syncGit().catch(report)}),
    vscode.window.onDidChangeActiveTextEditor(next => {if(next && pathKey(selectedPath()) !== pathKey(repoPath)) void refresh().catch(report)}),
    vscode.extensions.onDidChange(() => void syncGit().catch(report)),
    {dispose(){gitListeners.forEach(item=>item.dispose());child?.stdin.end();panel?.dispose()}})
  void syncGit().catch(report)
}
exports.activate = activate
