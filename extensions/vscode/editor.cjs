const vscode = require('vscode')
const path = require('node:path')
const fs = require('node:fs/promises')
const {randomUUID} = require('node:crypto')

const sourceLanguages = ['c', 'cpp', 'java', 'rust', 'typescript', 'typescriptreact', 'javascript', 'javascriptreact', 'python']
const historyCommand = 'loomgit.showHistory'
const settings = () => vscode.workspace.getConfiguration('loomgit')
const within = relative => relative && !path.isAbsolute(relative) && relative !== '..' && !relative.startsWith('..' + path.sep)

function localFile(root, uri) {
  if (!root || uri?.scheme !== 'file') return
  const relative = path.relative(root, uri.fsPath)
  if (within(relative)) return {repoPath:root, path:relative.split(path.sep).join('/')}
}

function historyLink(title, target) {
  return '[' + title + '](command:' + historyCommand + '?' + encodeURIComponent(JSON.stringify([target])) + ')'
}

function blameHover(file, info, line) {
  const hover = new vscode.MarkdownString()
  hover.isTrusted = {enabledCommands:[historyCommand]}
  if (info.uncommitted) return hover.appendText('工作区尚未提交')
  hover.appendText(info.author + ' <' + info.authorEmail + '>  ' + info.shortHash)
  if (info.authorTime) hover.appendMarkdown('  ').appendText(new Date(info.authorTime * 1000).toLocaleString())
  hover.appendMarkdown('\n\n').appendText(info.summary)
  hover.appendMarkdown('\n\n' + historyLink('在织仓图谱查看', {...file, commit:info.commit}))
  hover.appendMarkdown(' | ' + historyLink('查看函数演进', {...file, line}))
  return hover
}

// Keep history content immutable while a diff is open, including across branch changes.
function registerEditor(own, rpc, currentRoot, navigate) {
  const blame = vscode.window.createTextEditorDecorationType({
    after:{margin:'0 0 0 2em',color:new vscode.ThemeColor('editorCodeLens.foreground'),fontStyle:'italic'}
  })
  const changes = new vscode.EventEmitter()
  const lensesChanged = new vscode.EventEmitter()
  const originals = new Map()
  let decorated, timer, generation = 0, active
  own(blame, changes, lensesChanged,
    vscode.workspace.registerTextDocumentContentProvider('loomgit-history', {
      provideTextDocumentContent(uri) { return originals.get(uri.query) }
    }),
    vscode.workspace.onDidCloseTextDocument(doc => {
      if (doc.uri.scheme === 'loomgit-history') originals.delete(doc.uri.query)
    }))

  function updateBlame(editor) {
    const ticket = ++generation
    clearTimeout(timer)
    if (decorated && vscode.window.visibleTextEditors.includes(decorated)) decorated.setDecorations(blame, [])
    decorated = undefined
    const file = localFile(currentRoot(), editor?.document.uri)
    if (!file || editor.document.isDirty || !settings().get('inlineBlame',true)) return
    const index = editor.selection.active.line
    const line = index + 1
    timer = setTimeout(async () => {
      try {
        const {lines} = await rpc('repository.blame', {...file, startLine:line, endLine:line})
        if (ticket !== generation || editor !== vscode.window.activeTextEditor || !lines.length) return
        const info = lines[0]
        const text = info.uncommitted ? '未提交' : info.author + '  ' + info.shortHash + '  ' + info.summary
        decorated = editor
        editor.setDecorations(blame, [{
          range:editor.document.lineAt(index).range, hoverMessage:blameHover(file,info,line),
          renderOptions:{after:{contentText:text.replace(/\s+/g,' ').slice(0,180)}}
        }])
      } catch {
        // Untracked files and files outside the checked-out revision have no blame.
      }
    },120)
  }

  async function history(target) {
    if (target?.repoPath !== currentRoot()) return
    const {repoPath, path, line} = target
    if (!line) return navigate(target)
    const {lenses} = await rpc('repository.codeLens', {repoPath,path}).catch(() => ({lenses:[]}))
    const enclosing = lenses.filter(f => f.startLine <= line && line <= f.endLine)
      .sort((a,b) => (a.endLine - a.startLine) - (b.endLine - b.startLine))[0]
    if (repoPath !== currentRoot()) return
    if (enclosing && !enclosing.count) {
      void vscode.window.showInformationMessage('当前声明尚无提交历史。')
      return
    }
    navigate({repoPath,path,startLine:enclosing?.historyStart ?? line,endLine:enclosing?.historyEnd ?? line})
  }
  own(vscode.commands.registerCommand(historyCommand, history),
    vscode.languages.registerCodeLensProvider(sourceLanguages.map(language => ({scheme:'file',language})), {
      onDidChangeCodeLenses:lensesChanged.event,
      async provideCodeLenses(document,token) {
        const file = localFile(currentRoot(),document.uri)
        if (!file || document.isDirty || !settings().get('codeLens',true) || token.isCancellationRequested) return []
        const {lenses} = await rpc('repository.codeLens',file).catch(() => ({lenses:[]}))
        if (token.isCancellationRequested || document.isDirty || currentRoot() !== file.repoPath) return []
        return lenses.filter(f => f.count > 0 && f.startLine > 0 && f.startLine <= document.lineCount).map(f =>
          new vscode.CodeLens(new vscode.Range(f.startLine-1,0,f.startLine-1,0), {
            title:'演进 ' + f.count + ' 次' + (f.author ? '  ' + f.author : ''),
            command:historyCommand, arguments:[{...file,startLine:f.historyStart ?? f.startLine,endLine:f.historyEnd ?? f.endLine}]
          }))
      }
    }))

  async function sourceUri(file) {
    if (!file.repoPath || file.repoPath !== currentRoot() || !file.path || path.isAbsolute(file.path)) throw Error('请选择当前仓库中的文件。')
    const uri = vscode.Uri.file(path.resolve(file.repoPath,file.path))
    if (!localFile(file.repoPath,uri)) throw Error('源文件在仓库之外。')
    const [root,actual] = await Promise.all([fs.realpath(file.repoPath),fs.realpath(uri.fsPath)])
    if (!within(path.relative(root,actual))) throw Error('源文件链接指向仓库之外。')
    return uri
  }
  async function openFile(file) {
    const document = await vscode.workspace.openTextDocument(await sourceUri(file))
    const position = document.validatePosition(new vscode.Position(Math.max(0,(file.line || 1)-1),Math.max(0,(file.column || 1)-1)))
    await vscode.window.showTextDocument(document, {selection:new vscode.Range(position,position)})
    return true
  }
  async function compare(file) {
    const right = await sourceUri(file)
    const revision = file.revision || 'HEAD'
    const {text} = file.id ? await rpc('oplog.file',file) : await rpc('repository.file',{...file,revision})
    if (typeof text !== 'string') throw Error('此版本没有可比较的文本。')
    const left = right.with({scheme:'loomgit-history',query:randomUUID()})
    originals.set(left.query,text)
    const label = file.label || revision.slice(0,12)
    try {
      await vscode.commands.executeCommand('vscode.diff',left,right,path.basename(file.path) + ' (' + label + ' ↔ 工作区)')
    } catch (error) {
      originals.delete(left.query)
      throw error
    }
    return true
  }

  function timelineItem(file, label, icon, timestamp, version) {
    const item = new vscode.TreeItem(label)
    item.iconPath = new vscode.ThemeIcon(icon)
    item.description = new Date(timestamp).toLocaleString()
    item.tooltip = file.path + '\n' + label + '\n' + item.description
    item.command = {command:'loomgit.timelineCompare',title:'与工作区比较',arguments:[{...file,...version}]}
    return {timestamp,item}
  }
  let timeline, cursor, commits = []
  function resetTimeline(file) {
    if (cursor) void rpc('history.query',{repoPath:active.repoPath,cursor,close:true}).catch(() => {})
    active = file
    cursor = undefined
    commits = []
    timeline = undefined
    changes.fire(undefined)
  }
  async function loadTimeline(file) {
    const [page,log,trash] = await Promise.all([
      rpc('history.query', {repoPath:file.repoPath, path:file.path, limit:60, cursor}),
      rpc('oplog.list',file),
      rpc('trash.list',{repoPath:file.repoPath})
    ])
    if (file !== active) {
      if (page.cursor) void rpc('history.query',{repoPath:file.repoPath,cursor:page.cursor,close:true}).catch(() => {})
      return []
    }
    cursor = page.cursor
    commits.push(...page.commits.map(entry => timelineItem(file,entry.shortHash + '  ' + entry.message,
      'git-commit',Date.parse(entry.date),{revision:entry.hash,label:entry.shortHash})))
    const rows = [
      ...commits,
      ...log.entries.map(entry => timelineItem(file,'恢复点  ' + entry.method,
        'history',entry.timestamp,{id:entry.id,label:'恢复点'})),
      ...trash.filter(entry => entry.path === file.path).map(entry => timelineItem(file,'回收站原件',
        'trash',Date.parse(entry.createdAt),{revision:'trash:' + entry.id,label:'回收站原件'}))
    ].sort((a,b) => b.timestamp - a.timestamp).map(row => row.item)
    if (cursor) {
      const more = new vscode.TreeItem('加载更早的提交')
      more.command = {command:'loomgit.timelineMore',title:'加载更早的提交'}
      rows.push(more)
    }
    return rows
  }
  own(vscode.commands.registerCommand('loomgit.timelineCompare', compare),
    vscode.commands.registerCommand('loomgit.timelineMore', () => {
      if (!cursor) return
      timeline = undefined
      changes.fire(undefined)
    }),
    vscode.window.registerTreeDataProvider('loomgit.timeline',{
      onDidChangeTreeData:changes.event,
      getTreeItem(item) { return item },
      getChildren(parent) {
        if (parent || !active) return []
        return timeline ??= loadTimeline(active)
      }
    }))

  function refresh() {
    const editor = vscode.window.activeTextEditor
    updateBlame(editor)
    lensesChanged.fire(undefined)
    const file = localFile(currentRoot(),editor?.document.uri)
    if (file || editor || active?.repoPath !== currentRoot()) resetTimeline(file)
    else if (active) resetTimeline({...active})
  }
  own(vscode.window.onDidChangeActiveTextEditor(refresh),
    vscode.window.onDidChangeTextEditorSelection(event => {
      if (event.textEditor === vscode.window.activeTextEditor) updateBlame(event.textEditor)
    }),
    vscode.workspace.onDidChangeConfiguration(event => { if (event.affectsConfiguration('loomgit')) refresh() }),
    vscode.workspace.onDidChangeTextDocument(event => {
      if (event.document === vscode.window.activeTextEditor?.document) updateBlame(vscode.window.activeTextEditor)
    }),
    vscode.workspace.onDidSaveTextDocument(document => {
      if (document === vscode.window.activeTextEditor?.document) refresh()
    }),
    {dispose(){clearTimeout(timer); generation++}})
  return {refresh,openFile,compare}
}

module.exports = {registerEditor}
