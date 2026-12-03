// Run with a built host-web bundle, a packaged daemon, and Playwright Chromium.
const { chromium } = require('playwright-core')
const {createSession} = require('./native-service.cjs')
const {execFileSync} = require('node:child_process')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const {setTimeout:delay} = require('node:timers/promises')

async function run() {
  const web = path.resolve(process.argv[2] || 'extensions/web/release-0.8.0')
  assert(fs.existsSync(path.join(web,'index.html')), 'Build @loomgit/host-web before the UI test')
  const dir = fs.mkdtempSync(path.join(fs.realpathSync.native(os.tmpdir()),'loomgit-rebase-web-'))
  const repo = path.join(dir,'stack')
  fs.mkdirSync(repo)
  const git = (...args) => execFileSync('git',['-C',repo,...args],{encoding:'utf8',windowsHide:true,stdio:['ignore','pipe','pipe']}).trimEnd()
  git('init','-q','-b','main'); git('config','user.name','Rebase UI'); git('config','user.email','ui@loomgit.invalid')
  git('config','commit.gpgSign','false')
  function commit(name) {
    fs.writeFileSync(path.join(repo,name), name + '\n'); git('add','--',name); git('commit','-qm',name)
    return git('rev-parse','HEAD')
  }
  commit('base')
  git('switch','-qc','stack-1')
  const first=commit('one'), second=commit('two'), third=commit('three')
  const before=[third]
  for(let n=2;n<=4;n++){git('switch','-qc','stack-'+n);before.push(commit('content-'+n))}
  git('switch','-q','stack-1')
  const browser=await chromium.launch({headless:true,...(process.env.LOOMGIT_BROWSER ? {executablePath:process.env.LOOMGIT_BROWSER} : {})})
  const page=await browser.newPage({viewport:{width:1200,height:850}})
  page.setDefaultTimeout(120000)
  const deliver=frame=>page.evaluate(frame=>window.dispatchEvent(new MessageEvent('message',{data:frame})),frame).catch(()=>{})
  const daemon=createSession({onNotification:deliver})
  const results=[]
  try {
    await page.exposeFunction('loomRpc',async frame=>{
      if(!frame.jsonrpc)return
      try{
        const value=await daemon.rpc(frame.method,frame.params)
        if(['rebase.execute','recovery.rollback'].includes(frame.method))results.push({method:frame.method,ok:value.ok,summary:value.message})
        await deliver({id:frame.id,result:value})
      }catch(e){await deliver({id:frame.id,error:{message:e.message}})}
    })
    await page.addInitScript(({repo})=>{
      window.loomgitRepo=repo
      window.acquireVsCodeApi=()=>({postMessage:frame=>window.loomRpc(frame)})
    },{repo})
    await page.route('http://loomgit.test/**',async route=>{
      const file=path.resolve(web,'.'+decodeURIComponent(new URL(route.request().url()).pathname))
      if(!file.startsWith(web+path.sep) || !fs.existsSync(file))return route.abort()
      await route.fulfill({path:file})
    })
    await page.goto('http://loomgit.test/index.html')
    await page.locator('.lg-repo-label').waitFor()
    await page.locator('[data-section=history]').click()
    await page.getByRole('button',{name:'交互式变基',exact:true}).click()
    const rows=page.locator('.lg-rewrite-steps li')
    await rows.nth(5).waitFor()
    const row=sha=>rows.filter({has:page.locator('code',{hasText:sha.slice(0,8)})})
    await row(second).locator('[draggable=true]').dragTo(row(first))
    assert.equal(await rows.first().locator('code').textContent(),second.slice(0,8))
    await row(first).locator('select').selectOption('reword')
    await row(first).locator('textarea').fill('stack UI reword\n\n编辑说明')
    await row(third).locator('select').selectOption('squash')
    if(process.argv[3])await page.locator('.lg-rewrite').screenshot({path:path.resolve(process.argv[3])})
    await page.getByRole('button',{name:'执行变基',exact:true}).click()
    async function waitResult(method){
      const start=Date.now()
      while(Date.now()-start<240000){
        const result=results.find(r=>r.method===method)
        if(result){assert.equal(result.ok,true,result.summary);return}
        const alert=await page.locator('.lg-alert').first().textContent({timeout:150}).catch(()=>null)
        if(alert)throw Error(alert)
        await delay(100)
      }
      throw Error('Timed out waiting for '+method)
    }
    await waitResult('rebase.execute')
    assert.equal(git('branch','--show-current'),'stack-1')
    assert.match(git('log','-1','--format=%B'),/stack UI reword/)
    assert.equal(git('log','-1','--format=%s','HEAD^'),'two')
    for(let i=0;i<4;i++){
      assert.notEqual(git('rev-parse','stack-'+(i+1)),before[i])
      if(i)assert.equal(git('rev-parse','stack-'+(i+1)+'^'),git('rev-parse','stack-'+i))
    }
    await page.locator('[data-section=recovery]').click()
    await page.locator('[data-row]').filter({hasText:'交互式变基'}).first().click()
    await page.getByRole('button',{name:'核对并恢复'}).click()
    await page.getByRole('button',{name:'确认恢复'}).click()
    await waitResult('recovery.rollback')
    before.forEach((sha,i)=>assert.equal(git('rev-parse','stack-'+(i+1)),sha))
    console.log('PASS rendered host, drag reorder, reword, squash, --update-refs, four-branch UI rollback')
  }finally{
    await browser.close();await daemon.close()
    fs.rmSync(dir,{recursive:true,force:true,maxRetries:8,retryDelay:150})
  }
}
run().catch(e=>{console.error(e);process.exitCode=1})
