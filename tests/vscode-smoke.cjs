// Install the actual VSIX into a fresh profile and drive its webview inside desktop VS Code.
// Requires playwright-core in NODE_PATH (or the local module tree).
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const {execFileSync} = require('node:child_process')
const {setTimeout: delay} = require('node:timers/promises')
const { _electron: electron } = require('playwright-core')

const [code, artifact, mode = 'standalone'] = process.argv.slice(2)
assert(code && artifact && ['standalone','builtin'].includes(mode), 'vscode-smoke.cjs <Code.exe> <VSIX> standalone|builtin')
const scratch = fs.mkdtempSync(path.join(fs.realpathSync.native(os.tmpdir()),'loomgit-vscode-test-'))
const repo = path.join(scratch,'fixture')
const data = path.join(scratch,'profile')
const extensions = path.join(scratch,'extensions')
const main = path.join(repo,'main.txt')
const launchArgs = ['--user-data-dir',data,'--extensions-dir',extensions]
const git = (...args) => execFileSync('git',['-C',repo,...args],{encoding:'utf8',windowsHide:true})
const timed = async (read, label, timeout = 120000) => {
  const end = Date.now()+timeout
  while (Date.now()<end) {
    const result = await read()
    if (result) return result
    await delay(100)
  }
  throw new Error('Timed out waiting for ' + label)
}
const editorTests = process.argv.includes('--editor')
const windows = process.platform === 'win32'
const sources = ['cursor.c','cursor.ts']
const digest = file => require('node:crypto').createHash('sha256').update(fs.readFileSync(file)).digest('hex')

async function prepareEditorFixture(hostEnv) {
  const installation = fs.readdirSync(extensions).find(name => name.startsWith('loomgit.vscode-'))
  const bin = path.join(extensions,installation,'bin',process.platform + '-x64',windows ? 'loomgit-daemon.exe' : 'loomgit-daemon')
  assert.ok(fs.existsSync(bin),bin)
  if (!windows) fs.accessSync(bin,fs.constants.X_OK)
  const version = require('../extensions/vscode/package.json').version
  assert.equal(execFileSync(bin,['--version'],{encoding:'utf8',windowsHide:true}).trim(),'loomgit-daemon ' + version)
  process.env.LOOMGIT_DAEMON = bin
  const session = require('./native-service.cjs').createSession({env:hostEnv})
  try {
    const file = sources[0]
    fs.appendFileSync(path.join(repo,file),'// timeline-original\n')
    const diff = await session.call(repo,'repository.diff',{request:{kind:'worktree',path:file,interactive:true,contextLines:3}})
    await session.call(repo,'repository.applyPatch',{scope:'discard',path:file,selection:{hunkIndex:0},expectedFileSha:diff.fileSha})
    assert.ok(!fs.readFileSync(path.join(repo,file),'utf8').includes('timeline-original'))
    return {platform:process.platform,daemonSha256:digest(bin),vsixSha256:digest(artifact),version}
  } finally { await session.close() }
}

async function exerciseEditor(page,work) {
  const select = async name => {
    await page.keyboard.press('Control+p')
    const input = page.locator('.quick-input-widget input:visible').first()
    await input.fill(name)
    await page.locator('.quick-input-widget .monaco-list-row').filter({hasText:name}).first().click()
    await page.locator('.tabs-container .tab.active').filter({hasText:name}).waitFor()
    await page.locator('.monaco-editor.focused').first().waitFor()
    await page.keyboard.press('Control+Home')
    await page.keyboard.press('ArrowDown')
    await timed(() => page.evaluate(() =>
      [...document.querySelectorAll('.monaco-editor.focused .view-line span')].some(el =>
        getComputedStyle(el,'::after').content.includes('VS Code Test') &&
        getComputedStyle(el,'::after').content.includes('fixture')
      )),name + ' inline blame',30000)
    const lens = page.locator('.codelens-decoration').filter({hasText:/演进\s*1\s*次\s*VS Code Test/}).first()
    await lens.waitFor({timeout:30000})
    return lens
  }
  const header = page.locator('.pane-header').filter({hasText:'织仓文件时间线'}).first()
  await header.waitFor()
  if (await header.getAttribute('aria-expanded') === 'false') await header.click()
  const tree = header.locator('..').locator('.monaco-list-row')
  const lens = await select(sources[1])
  await tree.filter({hasText:'fixture'}).first().waitFor()
  const word = page.locator('.monaco-editor.focused .view-line span').filter({hasText:'return'}).last()
  await word.hover()
  await page.getByText('在织仓图谱查看',{exact:true}).first().waitFor({timeout:20000})
  await page.getByText('查看函数演进',{exact:true}).first().waitFor({timeout:20000})
  await page.keyboard.press('Escape')
  await lens.locator('a').first().click()
  await timed(async () => work.locator('input').evaluateAll(inputs =>
    inputs.some(input => input.value==='cursor.ts') && inputs.some(input => input.value==='1,3')
  ),'CodeLens history -L 1,3:cursor.ts',30000)
  await work.locator('.loomgit').press('Escape')
  await page.locator('.tabs-container .tab.active').filter({hasText:sources[1]}).waitFor()
  await page.locator('.monaco-editor.focused').first().waitFor()
  await select(sources[0])
  for (const label of ['fixture','恢复点','回收站原件']) {
    await tree.filter({hasText:label}).first().click()
    await page.locator('.monaco-diff-editor').first().waitFor({timeout:30000})
    if (label !== 'fixture') await page.locator('.monaco-diff-editor .original .view-line').filter({hasText:'timeline-original'}).first().waitFor({timeout:30000})
    await page.keyboard.press('Control+w')
    await page.locator('.monaco-editor.focused').first().waitFor()
  }
  return {inlineBlame:sources,hoverLinks:true,codeLens:sources,openFileLine:4,openCompare:true,historyRange:'1,3:cursor.ts',timelineDiff:['git','oplog','trash']}
}

async function run() {
  fs.mkdirSync(repo)
  fs.mkdirSync(path.join(data,'User'),{recursive:true})
  fs.writeFileSync(path.join(data,'User','settings.json'),JSON.stringify({
    'security.workspace.trust.enabled':false,'workbench.startupEditor':'none','workbench.welcomePage.walkthroughs.openOnInstall':false,
    'window.restoreWindows':'none','git.enabled':mode==='builtin','git.autofetch':false,'telemetry.telemetryLevel':'off',
    'extensions.autoCheckUpdates':false,'extensions.autoUpdate':false,'update.mode':'none','window.commandCenter':false,
    'editor.accessibilitySupport':'off','workbench.enableExperiments':false,'chat.disableAIFeatures':true
  }))
  git('init','-b','main')
  git('config','core.autocrlf','false')
  git('config','user.name','VS Code Test')
  git('config','user.email','vscode@example.invalid')
  git('config','commit.gpgsign','false')
  fs.writeFileSync(main,'anchor\nkeep\ntail\n')
  if (editorTests) {
    fs.writeFileSync(path.join(repo,sources[0]),'int answer(void) {\n  return 42;\n}\n')
    fs.writeFileSync(path.join(repo,sources[1]),'function answer(): number {\n  return 42;\n}\n')
  }
  git('add','-A')
  git('commit','-m','fixture')
  fs.writeFileSync(main,'anchor\nselected line\nkeep\nlocal only\ntail\n')
  const env = {...process.env,
    LOOMGIT_TEST_CLI:path.join(path.dirname(code),'bin','code.cmd'),
    LOOMGIT_TEST_PROFILE:data, LOOMGIT_TEST_EXTENSIONS:extensions, LOOMGIT_TEST_VSIX:path.resolve(artifact)}
  // Only fixed switches enter the command. Paths are quoted environment variables for cmd.exe.
  const call = switches => windows ? execFileSync(process.env.ComSpec || 'cmd.exe',[
    '/d','/v:off','/s','/c',
    `""%LOOMGIT_TEST_CLI%" --user-data-dir "%LOOMGIT_TEST_PROFILE%" --extensions-dir "%LOOMGIT_TEST_EXTENSIONS%" ${switches}"`
  ],{env,cwd:scratch,encoding:'utf8',windowsHide:true,windowsVerbatimArguments:true,timeout:180000})
    : execFileSync(path.join(path.dirname(code),'bin','code'),[...launchArgs,...switches],{
      env,cwd:scratch,encoding:'utf8',timeout:180000
    })
  call(windows ? '--install-extension "%LOOMGIT_TEST_VSIX%" --force' : ['--install-extension',env.LOOMGIT_TEST_VSIX,'--force'])
  const expected = 'loomgit.vscode@' + require('../extensions/vscode/package.json').version
  assert.ok(call(windows ? '--list-extensions --show-versions' : ['--list-extensions','--show-versions']).toLowerCase().split(/\r?\n/).includes(expected), 'VSIX version ' + expected)
  const hostEnv = {...process.env,LOOMGIT_STATE_DIR:path.join(scratch,'loomgit-state')}
  // The fixture simulates an independently launched IDE, without the runner's per-process Git overrides.
  for (const key of Object.keys(hostEnv)) {
    if (/^GIT_CONFIG_(COUNT|KEY_\d+|VALUE_\d+)$/.test(key)) delete hostEnv[key]
  }
  const installation = editorTests ? await prepareEditorFixture(hostEnv) : {}
  const app = await electron.launch({executablePath:code,env:hostEnv,cwd:scratch,args:[
    ...launchArgs,...(windows ? [] : ['--no-sandbox','--disable-dev-shm-usage','--disable-gpu']),'--new-window','--skip-release-notes','--skip-welcome','--disable-workspace-trust',
    '--disable-updates','--disable-telemetry',...(mode === 'standalone' ? ['--disable-extension','vscode.git'] : []),repo,'--goto',main+':2:3'
  ],timeout:120000})
  const proc=app.process()
  let page, work
  try {
    page = await app.firstWindow({timeout:120000})
    page.setDefaultTimeout(120000)
    page.on('pageerror', e=>console.error('Renderer:',e.message))
    page.on('requestfailed', r=>{if (r.url().includes('vscode-resource') || r.url().includes('/assets/')) console.error('Webview request:',r.url().split('/').at(-1),r.failure()?.errorText)})
    await page.locator('.monaco-workbench').waitFor()
    await page.locator('.tabs-container .tab.active').filter({hasText:'main.txt'}).waitFor()
    await page.locator('.monaco-editor.focused').first().waitFor()
    const selection = await page.locator('[id="status.editor.selection"]').innerText()
    if (mode === 'standalone') await page.locator('.statusbar-item').filter({hasText:/main · 1/}).first().waitFor()
    await timed(() => {
      const logs = path.join(data,'logs')
      return fs.readdirSync(logs,{recursive:true}).filter(p=>path.basename(p)==='exthost.log').some(p=>
        fs.readFileSync(path.join(logs,p),'utf8').includes('ExtensionService#_doActivateExtension loomgit.vscode'))
    },'installed LoomGit extension host activation')
    await page.keyboard.press('Alt+g')
    work = await timed(async () => {
      for (const frame of page.frames()) {
        if (await frame.locator('.lg-repo-label').count().catch(()=>0)) return frame
      }
    },'Alt+G to show repository via bundled daemon')
    const root = work.locator('.loomgit')
    assert.equal((await root.locator('.lg-repo-label').getAttribute('title')).toLowerCase(),repo.toLowerCase())
    await work.locator('[data-section=collaboration]').click()
    await work.getByRole('button',{name:'插件管理',exact:true}).click()
    const embedded = work.locator('.lg-plugin').filter({hasText:'loomgit.embedded-diff'})
    assert(await embedded.getByRole('checkbox').isChecked())
    assert.match(await embedded.innerText(), /diff\.structured/)
    fs.appendFileSync(path.join(repo,'.git','info','exclude'),'\nDebug/\n')
    const cache = path.join(repo,'Debug','main.o')
    fs.mkdirSync(path.dirname(cache))
    fs.writeFileSync(cache,Buffer.from([0xff,0,1,2]))
    const original = fs.statSync(cache,{bigint:true}).mtimeNs
    const newPath = path.join(scratch,'worktree-ui')
    await work.locator('[data-section=shelves]').click()
    await work.getByPlaceholder('分身目录的绝对路径').fill(newPath)
    await work.getByLabel('创建后在新窗口打开').uncheck()
    const addStarted=performance.now()
    await work.getByRole('button',{name:'创建工作树',exact:true}).click()
    const rows=work.locator('[data-row]')
    const row=rows.filter({hasText:newPath}).or(rows.filter({hasText:newPath.split(path.sep).join('/')}))
    await row.waitFor()
    const worktreeAddMs=performance.now()-addStarted
    assert.equal(fs.statSync(cache,{bigint:true}).mtimeNs,original)
    assert.deepEqual(fs.readFileSync(cache),Buffer.from([0xff,0,1,2]))
    await row.click()
    const observeWindow = () => app.evaluate(({app}) => {
      // Keep the click boundary and the native visibility observation on one monotonic clock.
      const times = {submitted:performance.now(),created:0,shown:0}
      globalThis.loomgitWorktreeWindowTimes = times
      app.once('browser-window-created',(_event,window) => {
        times.created = performance.now()
        const check = () => {
          if (window.isDestroyed()) return
          if (window.isVisible()) times.shown = performance.now()
          else if (performance.now() - times.submitted < 15000) setTimeout(check,5)
        }
        check()
      })
    })
    const windowTimes = () => timed(async () => {
      const times = await app.evaluate(() => globalThis.loomgitWorktreeWindowTimes)
      return times.shown && times
    },'native BrowserWindow.isVisible()',16000)
    const openButton=work.getByRole('button',{name:'在新窗口打开',exact:true})
    await openButton.waitFor()
    await observeWindow()
    const started=Date.now()
    await openButton.click()
    const next=await timed(async()=> {
      const warning=await work.locator('.lg-alert, .lg-assets [role=alert]').first().textContent({timeout:80}).catch(()=>null)
      if(warning)throw Error(warning)
      return app.windows().find(w=>w!==page)
    },'worktree window')
    const nativeWindowMs=Date.now()-started
    next.setDefaultTimeout(120000)
    console.log('Worktree window created in',nativeWindowMs,'ms')
    await next.locator('.monaco-workbench').waitFor()
    await timed(()=>fs.readdirSync(path.join(data,'logs'),{recursive:true}).filter(f=>path.basename(f)==='exthost.log' &&
      fs.readFileSync(path.join(data,'logs',f),'utf8').includes('ExtensionService#_doActivateExtension loomgit.vscode')).length>=2,
      'new window extension activation')
    await next.bringToFront()
    await next.keyboard.press('Alt+g')
    await timed(async()=> {
      for(const frame of next.frames()) {
        const label=await frame.locator('.lg-repo-label').getAttribute('title',{timeout:200}).catch(()=>null)
        if(label && label.toLowerCase()===newPath.toLowerCase())return true
      }
    },'verified repository in new VS Code window')
    const openWorktreeMs=Date.now()-started
    const events=await windowTimes()
    const submitted=events.submitted
    assert.ok(submitted>0 && events.created>=submitted && events.shown>=events.created)
    const electronCreatedMs=events.created-submitted, electronShownMs=events.shown-submitted
    assert.equal(fs.statSync(cache,{bigint:true}).mtimeNs,original)
    assert.deepEqual(fs.readFileSync(cache),Buffer.from([0xff,0,1,2]))
    console.log(JSON.stringify({mode,worktreeAddMs,electronShownMs,openWorktreeVisibleMs:electronShownMs,repositoryReadyMs:openWorktreeMs,cachePreserved:true}))
    assert.equal(execFileSync('git',['-C',newPath,'rev-parse','HEAD'],{encoding:'utf8',windowsHide:true}),git('rev-parse','HEAD'))
    await next.close()
    await page.bringToFront()
    await work.locator('.lg-assets summary').filter({hasText:'移除工作树'}).click()
    await work.getByRole('button',{name:/^确认移除 /}).click()
    await timed(async () => {
      const alert = await work.locator('.lg-alert').count()
      if (alert) throw Error(await work.locator('.lg-alert').first().innerText())
      return !fs.existsSync(newPath) && !git('worktree','list','--porcelain').includes('worktree-ui')
    }, 'single worktree.remove after closing the linked window')
    let cli
    if(process.argv.includes('--compare-host')){
      const existing=path.join(scratch,'worktree-cli')
      git('worktree','add','--quiet','--detach','--',existing,'HEAD')
      env.LOOMGIT_TEST_WORKTREE=existing
      await observeWindow()
      call(windows ? '--new-window "%LOOMGIT_TEST_WORKTREE%"' : ['--new-window',existing])
      const direct=await timed(()=>app.windows().find(w=>w!==page),'direct CLI window')
      await direct.locator('.monaco-workbench').waitFor()
      await direct.waitForFunction(()=>document.title.includes('worktree-cli'))
      const host=await windowTimes()
      cli={electronCreatedMs:host.created-host.submitted,electronShownMs:host.shown-host.submitted}
      await direct.close()
      await page.bringToFront()
    }
    if(process.argv.includes('--worktrees-only')) {
      console.log(JSON.stringify({mode,installed:true,worktreeAddMs,openWorktreeVisibleMs:electronShownMs,nativeWindowMs,electronCreatedMs,electronShownMs,openWorktreeMs,cachePreserved:true,removedOnFirstAttempt:true,cli}));assert.ok(electronShownMs<2000, 'Electron worktree window took '+electronShownMs+' ms');return
    }
    await work.locator('[data-section=changes]').click()
    const line = root.locator('.lg-code-line.add').filter({hasText:'selected line'})
    await root.locator('.lg-selection-tools button:not(:disabled)').first().waitFor()
    await line.click()
    await line.press('Space')
    await timed(()=>git('show',':main.txt')==='anchor\nselected line\nkeep\ntail\n','only selected line staged')
    await root.locator('.lg-selection-tools button:enabled').first().waitFor()
    await root.click({position:{x:15,y:8}})
    await page.keyboard.press('c')
    await root.locator('textarea').fill('feat: VS Code stage\n\nVerified multiline body.')
    await root.locator('.lg-drawer footer button.lg-primary').click()
    await timed(()=>git('log','-1','--format=%B').trim()==='feat: VS Code stage\n\nVerified multiline body.','multiline commit')
    assert.equal(git('show','HEAD:main.txt'),'anchor\nselected line\nkeep\ntail\n')
    assert.match(fs.readFileSync(main,'utf8'),/local only/)
    fs.writeFileSync(path.join(repo,'external.txt'),'external\n')
    await root.locator('.lg-row').filter({hasText:'external.txt'}).first().waitFor()
    if(mode==='standalone') {
      await page.locator('.statusbar-item').filter({hasText:/main · 2/}).first().waitFor()
    } else {
      assert.equal(await page.locator('.statusbar-item').filter({hasText:/main · 2/}).count(),0)
    }
    await root.locator('.lg-drawer').waitFor({state:'hidden'})
    await root.focus()
    await root.press('Escape')
    await page.locator('.tabs-container .tab.active').filter({hasText:'main.txt'}).waitFor()
    await page.locator('.monaco-editor.focused').first().waitFor()
    assert.equal(await page.locator('[id="status.editor.selection"]').innerText(),selection)
    if (editorTests) {
      await page.keyboard.press('Alt+g')
      await work.locator('[data-section=changes]').click()
      await work.locator('.lg-row').filter({hasText:'main.txt'}).first().click()
      await work.getByLabel('源文件行号').fill('4')
      await work.getByRole('button',{name:'打开源文件',exact:true}).click()
      await page.locator('.tabs-container .tab.active').filter({hasText:'main.txt'}).waitFor()
      await timed(async () => /4\D+1\b/.test(await page.locator('[id="status.editor.selection"]').innerText()),'host.openFile line 4 column 1',15000)
      await page.keyboard.press('Alt+g')
      await work.getByRole('button',{name:'原生对比',exact:true}).click()
      await page.locator('.monaco-diff-editor').first().waitFor()
      await page.locator('.monaco-diff-editor .modified .view-line').filter({hasText:'local only'}).first().waitFor()
      await page.keyboard.press('Control+w')
    }
    await page.locator('.activitybar [aria-label^="Source Control"], .activitybar [aria-label^="源代码管理"]').first().click()
    const header = page.locator('.pane-header').filter({hasText:'织仓工作台'}).first()
    await header.waitFor()
    if (await header.getAttribute('aria-expanded') === 'false') await header.click()
    await timed(async () => {
      for (const frame of page.frames()) {
        if (frame !== work && await frame.locator('.lg-repo-label').getAttribute('title',{timeout:300}).then(p=>p?.toLowerCase() === repo.toLowerCase()).catch(()=>false)) return frame
      }
    }, 'docked SCM workbench')
    const editor = editorTests ? await exerciseEditor(page,work) : {}
    const result = {...installation,...editor,mode,installed:true,scmView:true,worktreeAddMs,openWorktreeVisibleMs:electronShownMs,nativeWindowMs,electronCreatedMs,electronShownMs,openWorktreeMs,cachePreserved:true,removedOnFirstAttempt:true,bundledPluginEnabled:true,shortcut:'Alt+G',handshake:true,staged:1,multilineCommit:true,externalRefresh:true,focusRestored:selection,cli,hostVersion:call(windows ? '--version' : ['--version']).split(/\s+/)[0]}
    console.log(JSON.stringify(result))
    if (editorTests && process.env.GITHUB_ACTIONS) fs.writeFileSync('vscode-result-'+mode+'.json',JSON.stringify(result,null,2))
    assert.ok(electronShownMs<2000, 'Electron worktree window took '+electronShownMs+' ms')
  } catch(e) {
    console.error('VS Code acceptance failed:',e)
    for (const f of page?.frames() || []) {
      console.error('Frame:',f.url().split('?')[0], await f.locator('body').innerText({timeout:1200}).then(s=>s.slice(-1100)).catch(()=>''))
    }
    console.error('Fixture:',scratch,'UI:',await page?.locator('body').innerText().then(s=>s.slice(-2400)).catch(()=>''),'workbench:', await work?.locator('body').innerText().then(s=>s.slice(-1500)).catch(()=>''))
    throw e
  } finally {
    if(proc.exitCode===null && proc.signalCode===null) {
      // Closing the second window can race the CDP close event on Windows.
      const exited=new Promise(resolve=>proc.once('exit',resolve))
      await Promise.race([
        app.evaluate(({app})=>{setImmediate(()=>app.quit())}).catch(()=>{}),
        exited,delay(3000,null,{ref:false})
      ])
      await Promise.race([exited,delay(15000,null,{ref:false})])
      if(proc.exitCode===null && proc.signalCode===null) {
        proc.kill()
        await Promise.race([exited,delay(3000,null,{ref:false})])
      }
    }
  }
}
run().then(async()=> {
  // Electron utility processes can close their log handles after the main process exits.
  const removed=fs.promises.rm(scratch,{recursive:true,force:true,maxRetries:2,retryDelay:250})
    .then(()=>true,error=>{
      if(!['EBUSY','EPERM','ENOTEMPTY'].includes(error.code))throw error
      return false
    })
  if(!await Promise.race([removed,delay(10000,false,{ref:false})])) {
    console.warn('VS Code test profile still in use:',scratch)
  }
  process.exit(0)
}).catch(e=>{console.error(e);process.exit(1)})
