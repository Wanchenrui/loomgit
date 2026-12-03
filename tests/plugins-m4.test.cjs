const { test } = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs/promises')
const os = require('node:os')
const path = require('node:path')
const { execFileSync } = require('node:child_process')
const { createSession } = require('./native-service.cjs')

async function fixture(t) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'loomgit-plugin-rpc-'))
  const repoPath = path.join(root, 'repo')
  await fs.mkdir(repoPath)
  const git = (...args) => execFileSync('git', ['-C', repoPath, ...args], { windowsHide:true })
  git('init', '-q')
  git('config', 'core.autocrlf', 'false')
  git('config', 'user.name', 'M4')
  git('config', 'user.email', 'm4@example.invalid')
  const session = createSession({env: {...process.env, LOOMGIT_STATE_DIR: path.join(root,'state')}})
  t.after(async () => {
    await session.close()
    await fs.rm(root, {recursive:true, force:true, maxRetries:8})
  })
  const call = (method, params={}) => session.call(repoPath, method, params)
  const diff = (name, method='plugin.inspectDiff', kind='worktree') => call(method, {request:{kind,path:name}})
  return {repoPath,git,call,diff,write:(name,bytes)=>fs.writeFile(path.join(repoPath,name),bytes)}
}

function xml(encoding, changed, reverse) {
  const title = encoding === 'GBK' ? Buffer.from('b5f7cad4','hex')
    : encoding === 'Shift-JIS' ? Buffer.from('90dd92e8','hex') : Buffer.from('调试')
  const header = '<?xml version="1.0" encoding="' + (encoding === 'UTF-8-BOM' ? 'UTF-8' : encoding) + '"?>'
  const options = [
    '<option valueType="definedSymbols" id="defs"><listOptionValue value="DEBUG"/>' +
      (changed?'<listOptionValue value="HAL"/>':'') + '</option>',
    '<option id="inc" valueType="includePath">' + (changed?'<listOptionValue value="Drivers"/>':'') +
      '<listOptionValue value="src"/></option>',
  ]
  if (reverse) options.reverse()
  return Buffer.concat([encoding === 'UTF-8-BOM' ? Buffer.from('efbbbf','hex') : Buffer.alloc(0),
    Buffer.from(header + '<configuration name="'), title, Buffer.from('">'+options.join('')+'</configuration>')])
}

test('M4 packaged plugin normalizes IOC and encoded project XML through live stdio', async t => {
  const r = await fixture(t)
  const keys = Array.from({length:321}, (_, i) => 'TIM1.Channel'+i+'=0')
  keys.push('PA3.Signal=USART2_RX', 'RCC.PLLN=48')
  const oldIoc = keys.join('\r\n')
  await r.write('board.ioc',oldIoc)
  const files = [['.cproject','GBK'],['chip.scfg','Shift-JIS'],['.project','UTF-8-BOM'],['test.uvprojx','UTF-8']]
  for (const [name,enc] of files) await r.write(name,xml(enc,false,false))
  r.git('add','.')
  r.git('commit','-qm','configuration')
  keys.reverse()
  keys[0]='RCC.PLLN=64'
  keys[1]='PA3.Signal=GPIO_Input'
  const newIoc = keys.join('\n')
  await r.write('board.ioc',newIoc)
  const raw = await r.diff('board.ioc','repository.diff')
  const diff = raw.structured
  const changes = result => result.groups.flatMap(group=>group.changes)
  assert.deepEqual(changes(diff).map(({key,old,new:value})=>[key,old,value]).sort(), [
    ['PA3.Signal','USART2_RX','GPIO_Input'],['RCC.PLLN','48','64']])
  assert.equal(diff.rawBefore,oldIoc)
  assert.equal(diff.rawAfter,newIoc)
  for (const [name,enc] of files) {
    await r.write(name,xml(enc,false,true))
    assert.equal(changes(await r.diff(name)).length,0)
    const after = xml(enc,true,true)
    await r.write(name,after)
    const changed = await r.diff(name)
    const added = changes(changed)
    assert.equal(added.length,2)
    assert.deepEqual(added.map(x=>x.kind),['added','added'])
    assert.ok(added.some(x=>x.key.endsWith('[HAL]')))
    assert.ok(added.some(x=>x.key.endsWith('[Drivers]')))
    assert.ok(changed.rawBefore.includes(enc==='Shift-JIS'?'設定':'调试'))
    assert.deepEqual(await fs.readFile(path.join(r.repoPath,name)),after)
  }
  r.git('add','board.ioc')
  assert.deepEqual(changes(await r.diff('board.ioc','plugin.inspectDiff','staged')),changes(diff))
  r.git('commit','-qm','change pins and clocks')
  const hash = r.git('rev-parse','HEAD').toString().trim()
  const historical = await r.call('repository.diff',{request:{kind:'commit',hash,path:'board.ioc'}})
  assert.deepEqual(changes(historical.structured),changes(diff))
  await r.call('plugin.toggle',{id:diff.pluginId,enabled:false})
  assert.equal(await r.diff('board.ioc','plugin.inspectDiff','staged'),null)
})

// Small Wasm fixtures built from named sections. alloc returns address 64.
// normalize_diff runs the supplied instruction sequence before returning an empty slice.
function moduleBytes(instructions, importsClock) {
  const name = s => [s.length,...Buffer.from(s)]
  const section = (id,data) => [id,data.length,...data]
  const types = [2,0x60,1,0x7f,1,0x7f,0x60,2,0x7f,0x7f,1,0x7e]
  const imported = importsClock ? section(2,[1,...name('clock'),...name('now'),0,0]) : []
  const first = importsClock ? 1 : 0
  const exports = [3,...name('memory'),2,0,...name('alloc'),0,first,...name('normalize_diff'),0,first+1]
  const alloc = [0,0x41,0xc0,0,0x0b]
  const normalize = [0,...instructions,0x42,0,0x0b]
  const bytes = Buffer.from([0,97,115,109,1,0,0,0,...section(1,types),...imported,
    ...section(3,[2,0,1]),...section(5,[1,0,1]),...section(7,exports),
    ...section(10,[2,alloc.length,...alloc,normalize.length,...normalize])])
  assert.equal(WebAssembly.validate(bytes),true)
  return bytes
}

test('M4 daemon remains responsive after plugin fuel, memory and import errors', async t => {
  const r = await fixture(t)
  await r.write('input.fixture','tracked')
  await r.write('ordinary.txt','original\n')
  r.git('add','.')
  r.git('commit','-qm','base')
  await r.write('ordinary.txt','changed\n')
  await fs.mkdir(path.join(r.repoPath,'.loomgit'))
  await r.write('.loomgit/plugins.json',JSON.stringify({id:'probe',name:'Limits',capabilities:['diff.structured'],
    trusted:true,patterns:['*.fixture'],wasm:'probe.wasm'}))
  for (const [instructions,imports,error] of [
    [[0x03,0x40,0x0c,0,0x0b],false,/fuel/i], // loop; br 0; end
    [[0x41,0x81,0x02,0x40,0,0x1a],false,/grow|memory/i], // 257 pages; memory.grow; drop
    [[0x41,0x80,0x80,0x04,0x28,2,0,0x1a],false,/bound/i], // Read the first byte beyond the single page.
    [[],true,/导入/],
  ]) {
    await r.write('.loomgit/probe.wasm',moduleBytes(instructions,imports))
    const records = await r.call('plugin.list')
    assert.equal(records.find(p=>p.id==='probe').trusted,false)
    assert.equal(await r.diff('input.fixture'),null)
    await r.call('plugin.toggle',{id:'probe',trusted:true})
    const start = process.hrtime.bigint()
    await assert.rejects(r.diff('input.fixture','plugin.inspectDiff','staged'),error)
    const elapsedMs = Number(process.hrtime.bigint() - start) / 1e6
    t.diagnostic('sandbox staged RPC ' + error.source + ' ' + elapsedMs.toFixed(3) + ' ms')
    if (error.source === 'fuel') assert.ok(elapsedMs < 100, 'fuel cutoff took ' + elapsedMs + ' ms')
    await assert.rejects(r.diff('input.fixture'),error)
    const next = await r.diff('ordinary.txt','repository.diff')
    assert.match(JSON.stringify(next),/changed/)
  }
})
