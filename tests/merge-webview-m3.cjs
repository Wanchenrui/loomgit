const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const net = require('node:net')
const {spawn, spawnSync} = require('node:child_process')
const {once} = require('node:events')
const {setTimeout:delay} = require('node:timers/promises')
const {chromium} = require('playwright-core')

async function main() {
  assert(process.argv[2], 'node tests/merge-webview-m3.cjs <installed desktop executable>')
  const binary = path.resolve(process.argv[2])
  const scratch = fs.mkdtempSync(path.join(fs.realpathSync.native(os.tmpdir()),'loomgit-merge-webview-'))
  const repo = path.join(scratch,'repo')
  fs.mkdirSync(repo)
  const env = {...process.env, GIT_CONFIG_NOSYSTEM:'1', GIT_CONFIG_GLOBAL:process.platform === 'win32'?'NUL':'/dev/null'}
  function git(args, input, status = 0) {
    const result = spawnSync('git',args,{cwd:repo,env,input,encoding:'utf8',windowsHide:true})
    assert.equal(result.status,status,args.join(' ')+' '+result.stderr)
    return result.stdout
  }
  function save(source, message) {
    const hash = git(['hash-object','-w','--stdin'],source).trim()
    git(['update-index','--add','--cacheinfo','100644,'+hash+',app.ts'])
    git(['checkout-index','-f','--','app.ts'])
    git(['commit','-qm',message])
  }
  git(['init','-q','-b','main'])
  git(['config','user.name','Workbench'])
  git(['config','user.email','workbench@example.invalid'])
  git(['config','core.autocrlf','false'])
  const base = 'export function a() {return 1;}\nexport function b() {return 2;}\n'
  const ours = base.replace('return 1','return 3')
  const theirs = base.replace('return 2','return 4')
  const expected = ours.replace('return 2','return 4')
  save(base,'base')
  git(['branch','topic'])
  save(ours,'ours')
  git(['switch','topic'])
  save(theirs,'theirs')
  git(['switch','main'])
  git(['merge','topic'],undefined,1)
  const markers = git(['hash-object','--no-filters','app.ts']).trim()

  const listener = net.createServer().listen(0,'127.0.0.1')
  await once(listener,'listening')
  const port = listener.address().port
  await new Promise(resolve => listener.close(resolve))
  const child = spawn(binary,[repo],{windowsHide:true,env:{...env,LOOMGIT_STATE_DIR:path.join(scratch,'state'),
    WEBVIEW2_USER_DATA_FOLDER:path.join(scratch,'webview'),WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--remote-debugging-address=127.0.0.1 --remote-debugging-port='+port}})
  const stopped = once(child,'close')
  let browser, page
  try {
    const deadline = Date.now()+90000
    while (!browser && Date.now()<deadline) {
      try {browser=await chromium.connectOverCDP('http://127.0.0.1:'+port,{timeout:2000})}
      catch {if(child.exitCode!==null) throw Error('Desktop exited '+child.exitCode);await delay(150)}
    }
    assert(browser,'WebView2 connection timed out')
    const pages=browser.contexts()[0].pages()
    page=pages.find(p=>p.url().includes('tauri.localhost')) ?? pages[0]
    page.setDefaultTimeout(60000)
    const grid=page.locator('.lg-merge-grid')
    await grid.waitFor()
    assert.deepEqual(await grid.locator('header strong').allTextContents(),['Ours','Base','Theirs','Result'])
    assert.deepEqual(await grid.locator('pre').allTextContents(),[ours,base,theirs])
    await page.getByRole('button',{name:'语法魔杖',exact:true}).click()
    await page.waitForFunction(s=>document.querySelector('textarea[aria-label="合并结果"]')?.value===s,expected,{timeout:60000})
    if (process.argv[3]) await page.locator('.lg-merge').screenshot({path:path.resolve(process.argv[3])})
    await page.getByRole('button',{name:'标记解决',exact:true}).click()
    const next=page.getByRole('button',{name:'Continue',exact:true})
    await next.click()
    await page.waitForFunction(()=>!document.querySelector('.lg-merge'),undefined,{timeout:60000})
    assert.equal(git(['show','HEAD:app.ts']),expected)
    const refs=git(['for-each-ref','--format=%(refname)','refs/loomgit/trash']).trim().split('\n')
    assert(refs.some(ref=>git(['rev-parse',ref+':data']).trim()===markers))
    console.log(JSON.stringify({panes:4,source:'app.ts',result:'matched HEAD bytes',trash:'matched original conflict blob',sequencer:'continued'}))
  } finally {
    if (page) await page.evaluate(() => { void window.__TAURI_INTERNALS__.invoke('plugin:window|close',{label:'main'}) }).catch(()=>{})
    if (browser) await browser.close().catch(()=>{})
    for(let i=0; child.exitCode===null && i<50; i++) await delay(100)
    if(child.exitCode===null) child.kill()
    await stopped
    assert(path.basename(scratch).startsWith('loomgit-merge-webview-') && path.dirname(scratch)===fs.realpathSync.native(os.tmpdir()))
    fs.rmSync(scratch,{recursive:true,force:true,maxRetries:8,retryDelay:300})
  }
}
main().catch(error=>{console.error(error); process.exitCode=1})
