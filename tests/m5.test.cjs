const assert = require('node:assert/strict')
const {test} = require('node:test')
const {execFileSync} = require('node:child_process')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const {createHash} = require('node:crypto')
const {createSession} = require('./native-service.cjs')

function git(cwd, ...args) {
  return execFileSync('git', ['-C', cwd, ...args], {windowsHide: true, encoding: 'utf8'}).trim()
}
function sha(bytes) {return createHash('sha256').update(bytes).digest('hex')}
function configure(cwd) {
  git(cwd,'config','user.name','LoomGit QA')
  git(cwd,'config','user.email','m5@example.invalid')
  git(cwd,'config','core.autocrlf','false')
}
async function fixture(t) {
  const dir = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'loomgit-m5-'))
  const repoPath = path.join(dir, 'source')
  git(dir,'init','-q','-b','main',repoPath)
  configure(repoPath)
  const name = 'firmware.c'
  const file = path.join(repoPath, name)
  const original = Buffer.concat([Buffer.from('// '),Buffer.from('d6d0cec4','hex'), Buffer.from('\r\nint value(void) {\r\n  return 1;\r\n}\r\n')])
  fs.writeFileSync(file,original)
  git(repoPath,'add',name)
  git(repoPath,'commit','-qm','base')
  const base = git(repoPath,'rev-parse','HEAD')
  const session = createSession({env:{...process.env,LOOMGIT_STATE_DIR:path.join(dir,'state')}})
  t.after(async () => {
    await session.close()
    fs.rmSync(dir,{force:true,recursive:true,maxRetries:5})
  })
  async function open(cwd) {
    await session.rpc('repository.open',{repoPath:cwd})
    return (method, params = {}) => session.rpc(method,{repoPath:cwd,...params})
  }
  const rpc = await open(repoPath)
  function image() {
    return {head:git(repoPath,'rev-parse','HEAD'),index:sha(fs.readFileSync(path.join(repoPath,'.git','index'))),
      work:sha(fs.readFileSync(file)),stash:git(repoPath,'stash','list','--format=%H')}
  }
  return {repoPath,dir,rpc,base,name,file,original,open,image}
}

test('M5 native blame, syntax ranges, strict team recipes and concurrent edit guard', async t => {
  const {repoPath,rpc,base,name,file,original} = await fixture(t)
  const {lines} = await rpc('repository.blame',{path:name,startLine:2,endLine:3})
  assert.equal(lines.length,2)
  assert.equal(lines[0].commit,base)
  assert.equal(lines[0].author,'LoomGit QA')
  assert.equal(lines[1].origLine,3)
  const {lenses} = await rpc('repository.codeLens',{path:name})
  assert.deepEqual(lenses.map(l => [l.name,l.startLine,l.endLine,l.count]),[['value',2,4,1]])
  fs.appendFileSync(file,'// edit\n')
  assert.equal((await rpc('repository.blame',{path:name})).lines.at(-1).uncommitted,true)
  fs.mkdirSync(path.join(repoPath,'.loomgit'))
  const recipe = path.join(repoPath,'.loomgit','recipes.toml')
  const source = '[[recipes]]\nid="feature"\ntitle="Feature"\n[[recipes.steps]]\noperation="branch"\n[recipes.steps.params]\nbranch="$' + '{name}"\n'
  fs.writeFileSync(recipe,source)
  assert.deepEqual((await rpc('recipe.list')).recipes[0].parameters,['name'])
  const args = {id:'feature',args:{name:'topic/test'}}
  const plan = await rpc('recipe.preview',args)
  assert.equal(plan.steps[0].params.branch,'topic/test')
  assert.equal(git(repoPath,'branch','--show-current'),'main')
  fs.writeFileSync(recipe,source + 'shell="echo untrusted"\n')
  await assert.rejects(rpc('recipe.preview',args))
  await rpc('repository.changeIndex',{file:name,action:'stage'})
  fs.writeFileSync(file,original)
  await assert.rejects(rpc('oplog.undo'))
  assert.deepEqual(fs.readFileSync(file),original)
})

test('GBK single line, basket, commit, isolated bundle/patch delivery and byte-exact undo', async t => {
  const {repoPath,dir,rpc,base,name,file,open,image} = await fixture(t)
  const clone = path.join(dir,'clone')
  git(dir,'clone','--no-local','-q',repoPath,clone)
  git(clone,'remote','remove','origin')
  configure(clone)
  const receiver = await open(clone)
  const {baskets} = await rpc('changelist.save',{name:'firmware'})
  const basketId = baskets.find(b => b.name === 'firmware').id
  fs.appendFileSync(file,Buffer.from('// extra line\r\n'))
  const before = [image()]
  const diff = await rpc('repository.diff',{request:{path:name,kind:'worktree',interactive:true}})
  const line = diff.hunks[0].lines.find(l => l.kind !== 'context')
  await rpc('repository.applyPatch',{path:name,scope:'stage',selection:{hunkIndex:0,lineIndices:[line.lineIndex]},expectedFileSha:diff.fileSha})
  before.push(image())
  await rpc('changelist.assign',{path:name,basketId})
  before.push(image())
  const result = await rpc('plan.execute',{steps:[{operation:'commit',params:{message:'feat: offline',stagedOnly:true,basketId}}]})
  assert.equal(result.ok,true,result.message)
  const tip = image()
  assert.notEqual(tip.head,base)
  const bundle = path.join(dir,'firmware.bundle')
  const patch = path.join(dir,'firmware.patch')
  await rpc('shuttle.exportBundle',{path:bundle,base})
  await rpc('shuttle.exportPatch',{path:patch,base})
  const check = await receiver('shuttle.inspectBundle',{path:bundle})
  assert.equal(check.verified,true)
  assert.ok(check.heads.some(h => h.name==='HEAD' && h.hash===tip.head))
  await receiver('shuttle.importBundle',{path:bundle,branch:'delivered',hash:tip.head})
  assert.equal(git(clone,'rev-parse','delivered'),tip.head)
  await receiver('oplog.undo')
  assert.equal(git(clone,'branch','--list','delivered'),'')
  const applied = await receiver('shuttle.applyPatchSeries',{paths:[patch]})
  assert.equal(applied.conflict,false,applied.output)
  assert.equal(sha(fs.readFileSync(path.join(clone,name))),tip.work)
  const journal = (await rpc('oplog.list')).entries
  assert.deepEqual(journal.slice(0,3).map(e => e.method),['plan.execute','changelist.assign','repository.applyPatch'])
  const undo = process.env.LOOMGIT_M5_WEB ? await keyboardUndo(t,repoPath,rpc) : () => rpc('oplog.undo')
  const restored = []
  for (const expected of before.reverse()) {
    const start = performance.now()
    const key = restored.length === 1 ? 'Control+z' : 'z'
    await undo(key)
    const milliseconds = performance.now()-start
    const actual = image()
    assert.deepEqual(actual,expected)
    restored.push({expected,actual,milliseconds,trigger:process.env.LOOMGIT_M5_WEB ? key : 'oplog.undo'})
  }
  const proof = {tip,restored,bundle:sha(fs.readFileSync(bundle)),patch:sha(fs.readFileSync(patch))}
  if (process.env.LOOMGIT_M5_REPORT) fs.writeFileSync(process.env.LOOMGIT_M5_REPORT,JSON.stringify(proof,null,2)+'\n')
  t.diagnostic(JSON.stringify(proof))
})

test('missing bundle base is rejected and conflicting patch enters the am sequencer', async t => {
  const {repoPath,dir,rpc,base,file,name,open} = await fixture(t)
  const clone = path.join(dir,'isolated')
  git(dir,'init','-q','-b','main',clone)
  configure(clone)
  const receiver = await open(clone)
  const incoming = path.join(dir,'incoming.patch')
  const bundle = path.join(dir,'increment.bundle')
  fs.writeFileSync(file,'int value(void) { return 2; }\n')
  git(repoPath,'commit','-qam','incoming')
  await rpc('shuttle.exportPatch',{base,path:incoming})
  await rpc('shuttle.exportBundle',{base,path:bundle})
  await assert.rejects(receiver('shuttle.inspectBundle',{path:bundle}))
  await assert.rejects(receiver('shuttle.importBundle',{path:bundle,branch:'bad'}))
  assert.equal(git(clone,'branch','--list','bad'),'')
  git(repoPath,'switch','-qc','divergent',base)
  fs.writeFileSync(file,'int value(void) { return 3; }\n')
  git(repoPath,'commit','-qam','ours')
  const result = await rpc('shuttle.applyPatchSeries',{paths:[incoming]})
  assert.equal(result.conflict,true)
  assert.equal(result.state.operationInProgress,'am')
  const view = await rpc('merge.inspect',{path:name})
  assert.equal(view.sequencer.operation,'am')
  assert.ok(view.base && view.ours && view.theirs)
  const abort = await rpc('sequencer.abort',{sequenceId:view.sequencer.id})
  assert.equal(abort.ok,true)
  assert.equal(fs.readFileSync(file,'utf8'),'int value(void) { return 3; }\n')
})

test('undo restores a tracked symbolic link without following its target', {skip:process.platform==='win32'}, async t => {
  const {repoPath, rpc, name, file} = await fixture(t)
  const link = path.join(repoPath,'alias.c')
  const bytes = fs.readFileSync(file)
  git(repoPath,'branch','without-link')
  fs.symlinkSync(name,link)
  git(repoPath,'add','alias.c')
  git(repoPath,'commit','-qm','add symlink')
  const switched = await rpc('plan.execute',{steps:[{operation:'switch',params:{branch:'without-link'}}]})
  assert.equal(switched.ok,true)
  assert.equal(fs.existsSync(link),false)
  await rpc('oplog.undo')
  assert.equal(fs.readlinkSync(link),name)
  assert.deepEqual(fs.readFileSync(file),bytes)
})

async function keyboardUndo(t, repoPath, rpc) {
  const {chromium} = require('playwright-core')
  const web = path.resolve(process.env.LOOMGIT_M5_WEB)
  const browser = await chromium.launch({headless:true, executablePath:process.env.LOOMGIT_BROWSER})
  t.after(() => browser.close())
  const page = await browser.newPage({viewport:{width:1100,height:840}})
  page.setDefaultTimeout(90000)
  let completed = 0
  await page.exposeFunction('loomRpc',async frame => {
    if (!frame.jsonrpc) return
    let reply
    try {
      const result = await rpc(frame.method,frame.params)
      if (frame.method === 'oplog.undo') completed++
      reply = {id:frame.id,result}
    } catch (e) {
      reply = {id:frame.id,error:{message:e.message}}
    }
    await page.evaluate(data => window.dispatchEvent(new MessageEvent('message',{data})),reply)
  })
  await page.addInitScript(root => {
    window.loomgitRepo = root
    window.acquireVsCodeApi = () => ({postMessage:frame => window.loomRpc(frame)})
  },repoPath)
  await page.route('**/*', async route => {
    const url = new URL(route.request().url())
    const file = path.resolve(web,'.'+decodeURIComponent(url.pathname))
    if (url.hostname !== 'loomgit.test' || !file.startsWith(web+path.sep) || !fs.existsSync(file)) return route.abort()
    await route.fulfill({path:file})
  })
  await page.goto('http://loomgit.test/index.html')
  await page.locator('[data-section=recovery]').click()
  await page.locator('.lg-oplog button').first().waitFor()
  return async key => {
    const count = await page.locator('.lg-oplog button').count()
    const previous = completed
    await page.locator('.loomgit').focus()
    await page.keyboard.press(key)
    await page.waitForFunction(n => document.querySelectorAll('.lg-oplog button').length === n-1 ||
      document.querySelector('.lg-alert'), count)
    assert.equal(await page.locator('.lg-alert').count(),0,await page.locator('.lg-alert').allTextContents().then(t=>t.join(' ')))
    assert.equal(completed,previous+1)
  }
}
