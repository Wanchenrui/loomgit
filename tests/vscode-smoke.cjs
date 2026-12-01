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
const scratch = fs.mkdtempSync(path.join(os.tmpdir(),'loomgit-vscode-test-'))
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
  git('add','-A')
  git('commit','-m','fixture')
  fs.writeFileSync(main,'anchor\nselected line\nkeep\nlocal only\ntail\n')
  const installation = path.dirname(code)
  let cli = path.join(installation,'resources','app','out','cli.js')
  if (!fs.existsSync(cli)) {
    const launch = fs.readFileSync(path.join(installation,'bin','code.cmd'),'utf8')
    const versionDir = launch.match(/%~dp0\.\.\\([a-f0-9]+)\\resources\\app\\out\\cli\.js/i)?.[1]
    assert(versionDir,'Could not locate VS Code CLI')
    cli = path.join(installation,versionDir,'resources','app','out','cli.js')
  }
  const env = {...process.env, ELECTRON_RUN_AS_NODE:'1'}
  const call = args => execFileSync(code,[cli,...launchArgs,...args],{env,cwd:scratch,encoding:'utf8',windowsHide:true,timeout:180000})
  call(['--install-extension',path.resolve(artifact),'--force'])
  assert.match(call(['--list-extensions','--show-versions']),/loomgit\.vscode@0\.5\.0/i)
  const hostEnv = {...process.env,LOOMGIT_STATE_DIR:path.join(scratch,'loomgit-state')}
  // The fixture simulates an independently launched IDE, without the runner's per-process Git overrides.
  for (const key of Object.keys(hostEnv)) {
    if (/^GIT_CONFIG_(COUNT|KEY_\d+|VALUE_\d+)$/.test(key)) delete hostEnv[key]
  }
  const app = await electron.launch({executablePath:code,env:hostEnv,cwd:scratch,args:[
    ...launchArgs,'--new-window','--skip-release-notes','--skip-welcome','--disable-workspace-trust',
    '--disable-updates','--disable-telemetry',...(mode === 'standalone' ? ['--disable-extension','vscode.git'] : []),repo,'--goto',main+':2:3'
  ],timeout:120000})
  let page, work
  try {
    page = await app.firstWindow()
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
    await root.click({position:{x:15,y:8}})
    await page.keyboard.press('Escape')
    await page.locator('.tabs-container .tab.active').filter({hasText:'main.txt'}).waitFor()
    await page.locator('.monaco-editor.focused').first().waitFor()
    assert.equal(await page.locator('[id="status.editor.selection"]').innerText(),selection)
    await page.locator('.activitybar [aria-label^="Source Control"], .activitybar [aria-label^="源代码管理"]').first().click()
    const header = page.locator('.pane-header').filter({hasText:'织仓工作台'}).first()
    await header.waitFor()
    if (await header.getAttribute('aria-expanded') === 'false') await header.click()
    await timed(async () => {
      for (const frame of page.frames()) {
        if (frame !== work && await frame.locator('.lg-repo-label').getAttribute('title',{timeout:300}).then(p=>p?.toLowerCase() === repo.toLowerCase()).catch(()=>false)) return true
      }
    }, 'docked SCM workbench')
    console.log(JSON.stringify({mode,installed:true,scmView:true,shortcut:'Alt+G',handshake:true,staged:1,multilineCommit:true,externalRefresh:true,focusRestored:selection,version:call(['--version']).split(/\s+/)[0]}))
  } catch(e) {
    for (const f of page?.frames() || []) {
      console.error('Frame:',f.url().split('?')[0], await f.locator('body').innerText({timeout:1200}).then(s=>s.slice(-1100)).catch(()=>''))
    }
    console.error('Fixture:',scratch,'UI:',await page?.locator('body').innerText().then(s=>s.slice(-2400)).catch(()=>''),'workbench:', await work?.locator('body').innerText().then(s=>s.slice(-1500)).catch(()=>''))
    throw e
  } finally {
    await app.close()
  }
}
run().then(()=>fs.rmSync(scratch,{recursive:true,force:true,maxRetries:12,retryDelay:200})).catch(e=>{console.error(e);process.exitCode=1})
