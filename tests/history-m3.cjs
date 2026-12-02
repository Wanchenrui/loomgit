// node tests/history-m3.cjs [--create <empty directory> | --query <fixture>]
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const {execFileSync} = require('node:child_process')
const {createSession} = require('./native-service.cjs')

const MAIN = 100001
const MERGES = 53
const git = (cwd, ...args) => execFileSync('git', ['-C', cwd, ...args], {encoding:'utf8', windowsHide:true}).trim()

function createFixture(repo) {
  if (fs.existsSync(repo)) assert.equal(fs.readdirSync(repo).length, 0, 'fixture must be empty')
  else fs.mkdirSync(repo, {recursive:true})
  git(repo, 'init', '-q', '-b', 'main')
  git(repo, 'config', 'user.name', 'Local')
  git(repo, 'config', 'user.email', 'local@example.invalid')
  const stream = []
  const old = Math.floor(Date.now()/1000) - 45 * 86400
  const identity = seconds => 'committer Other <other@example.invalid> ' + seconds + ' +0000\n'
  let mark = 0, previous = 0
  for (let i = 1; i <= MAIN; i++) {
    let side = 0
    if (i % 1800 === 0 && i/1800 <= MERGES) {
      side = ++mark
      stream.push('commit refs/remotes/origin/merged-' + (i/1800) + '\nmark :' + side + '\n' +
        identity(old+i) + 'data 6\nside A\nfrom :' + previous + '\n\n')
    }
    const subject = 'main ' + i
    const changes = i === 1 ? 'M 100644 inline history.txt\ndata 6\nstart\n\n' :
      i === MAIN ? 'M 100644 inline history.txt\ndata 13\nneedle-final\n\n' : ''
    stream.push('commit refs/heads/main\nmark :' + (++mark) + '\n' + identity(old+i) + 'data ' + subject.length + '\n' +
      subject + '\n' + (previous ? 'from :' + previous + '\n' : '') + (side ? 'merge :' + side + '\n' : '') + changes + '\n')
    previous = mark
  }
  stream.push('commit refs/remotes/origin/unmerged\n' + identity(old + MAIN + 2) +
    'data 9\nnotmerged\nfrom :' + previous + '\n\n')
  execFileSync('git', ['-C', repo, 'fast-import', '--quiet'], {input:stream.join(''), windowsHide:true})
  git(repo, 'reset', '--hard', 'HEAD')
  git(repo, 'update-ref', 'refs/remotes/origin/main', 'HEAD')
  git(repo, 'symbolic-ref', 'refs/remotes/origin/HEAD', 'refs/remotes/origin/main')
  git(repo, 'tag', 'sample', 'HEAD~10')
  git(repo, 'pack-refs', '--all')
  git(repo, 'commit-graph', 'write', '--reachable')
  fs.writeFileSync(path.join(repo, 'pending.txt'), 'pending\n')
  assert.equal(Number(git(repo, 'rev-list', '--count', '--all')), MAIN + MERGES + 1)
}

async function measure(repo, report) {
  const client = createSession()
  try {
    const opening = performance.now()
    const snapshot = await client.rpc('repository.open', {repoPath: repo})
    const openSnapshotMs = performance.now() - opening
    const request = params => client.rpc('history.query', {repoPath:repo, ...params})
    const start = performance.now()
    let first = await request({smartlog:false})
    const first250Ms = performance.now() - start
    assert(snapshot.historyVersion)
    const pinnedStart = performance.now()
    const pinned = await request({snapshotVersion:snapshot.historyVersion})
    const snapshotFirst250Ms = performance.now()-pinnedStart
    assert.deepEqual(pinned.commits, first.commits)
    await request({cursor:pinned.cursor,close:true})
    assert.equal(first.commits.length, 250)
    assert.equal(first.workingTree, false)
    let page = first
    const seen = new Set()
    const refs = new Set()
    let lanes = new Map()
    let pages = 0
    do {
      pages++
      for (const row of page.commits) {
        assert(!seen.has(row.hash))
        assert(row.parents.every(id => !seen.has(id)), 'parent appeared before child')
        seen.add(row.hash)
        assert.equal(row.incoming, lanes.get(row.lane) === row.hash)
        if (row.incoming) lanes.delete(row.lane)
        assert.deepEqual([...lanes.keys()].sort((a,b)=>a-b), row.through, 'discontinuous lane')
        row.outgoing.forEach((lane,i) => {
          assert(!lanes.has(lane) || lanes.get(lane) === row.parents[i], 'lane collision')
          lanes.set(lane, row.parents[i])
        })
        row.refs.forEach(ref => refs.add(ref))
      }
      if (!page.cursor) break
      const token = page.cursor
      page = await request({cursor:token})
      if (pages === 1) assert.deepEqual(await request({cursor:token}), page, 'page retry')
    } while (true)
    assert.equal(seen.size, MAIN+MERGES+1)
    assert.equal(lanes.size, 0)
    assert(refs.has('origin/unmerged') && refs.has('origin/main'))
    assert.equal([...refs].filter(ref => ref.startsWith('origin/merged-')).length, MERGES)
    const focusedRefs = new Set()
    const focusStart = performance.now()
    let focused = await request({smartlog:true}), focusedCount = 0
    const focusedFirst250Ms = performance.now() - focusStart
    const pinnedFocusStart = performance.now()
    const pinnedFocus = await request({snapshotVersion:snapshot.historyVersion,smartlog:true})
    const snapshotFocusedFirst250Ms = performance.now()-pinnedFocusStart
    assert.deepEqual(pinnedFocus.commits,focused.commits)
    assert.equal(pinnedFocus.workingTree,focused.workingTree)
    await request({cursor:pinnedFocus.cursor,close:true})
    assert(focused.workingTree)
    do {
      focusedCount += focused.commits.length
      for (const row of focused.commits) row.refs.forEach(ref => focusedRefs.add(ref))
      if (!focused.cursor) break
      focused = await request({cursor:focused.cursor})
    } while (true)
    assert.equal(focusedCount, seen.size - MERGES)
    assert(focusedRefs.has('origin/unmerged') && focusedRefs.has('origin/main'))
    assert(![...focusedRefs].some(ref => ref.startsWith('origin/merged-')))
    const merged = git(repo, 'rev-parse', 'refs/remotes/origin/merged-53')
    const named = await request({branch:'origin/merged-53', limit:1})
    assert(named.commits[0].refs.includes('origin/merged-53'))
    assert.equal(named.commits[0].hash, merged)
    const head = git(repo, 'rev-parse', 'HEAD')
    for (const options of [{search:head.slice(0,14)}, {search:'main 100001',author:'other@'},
      {path:'history.txt'}, {pickaxe:{mode:'S',text:'needle-final'}},
      {pickaxe:{mode:'G',text:'needle-.*'}}, {lineRange:'1,1',path:'history.txt'}]) {
      const result = await request({...options, limit:1})
      assert.equal(result.commits[0]?.hash, head, JSON.stringify(options))
    }
    assert.equal((await request({tag:'sample',limit:1})).commits[0].hash, git(repo,'rev-parse','sample'))
    assert.equal((await request({since:'2099-01-01'})).commits.length, 0)
    const measured = {commits:seen.size, remoteBranches:MERGES+2, pages, openSnapshotMs, first250Ms, snapshotFirst250Ms, focusedFirst250Ms, snapshotFocusedFirst250Ms, openToFirst250Ms:openSnapshotMs+first250Ms,
      allPagesAndSearchMs:performance.now()-start, hiddenRemoteBranches:MERGES,
      capturedAt:new Date().toISOString(), platform:process.platform,arch:process.arch,externalWatcher:true}
    if (process.env.LOOMGIT_DAEMON) measured.sha256 = require('node:crypto').createHash('sha256').update(fs.readFileSync(process.env.LOOMGIT_DAEMON)).digest('hex')
    console.log(JSON.stringify(measured))
    assert(first250Ms < 80 && focusedFirst250Ms < 80, 'first 250 rows >=80 ms: ' + [first250Ms,focusedFirst250Ms])
    if (report) fs.writeFileSync(report,JSON.stringify(measured,null,2)+'\n')
  } finally { await client.close() }
}

// The watcher must invalidate the displayed view across independent JSON-RPC requests.
async function verifyWatcher() {
  const repo = fs.mkdtempSync(path.join(os.tmpdir(), 'loomgit-history-watch-'))
  const notifications = []
  const client = createSession({onNotification:event => notifications.push(event)})
  try {
    git(repo,'init','-q','-b','main')
    git(repo,'config','user.name','History test')
    git(repo,'config','user.email','history@example.invalid')
    for (const name of ['first','second']) git(repo,'-c','commit.gpgsign=false','commit','-q','--allow-empty','-m',name)
    const snapshot = await client.rpc('repository.open',{repoPath:repo})
    assert(snapshot.historyVersion)
    const query = params => client.rpc('history.query',{repoPath:repo,...params})
    const first = await query({snapshotVersion:snapshot.historyVersion,limit:1})
    assert.equal(first.commits[0].message,'second')
    notifications.length = 0
    git(repo,'branch','external','HEAD~1')
    const until = Date.now()+10000
    while (!notifications.some(event => event.method === 'repository.changed' && event.params.scopes.includes('refs'))) {
      assert(Date.now()<until,'external branch did not notify refs')
      await new Promise(resolve => setTimeout(resolve,10))
    }
    const after = await query({snapshotVersion:snapshot.historyVersion,branch:'external',limit:1})
    assert.equal(after.commits[0].message,'first')
    assert(after.commits[0].refs.includes('external'))
    const old = await query({cursor:first.cursor,limit:1})
    assert.equal(old.commits[0].message,'first')
    assert(!old.commits[0].refs.includes('external'))
    assert.deepEqual(await query({cursor:first.cursor,limit:1}),old)
  } finally {
    await client.close()
    fs.rmSync(repo, {recursive:true,force:true,maxRetries:6})
  }
}

async function main() {
  const [mode, arg, report] = process.argv.slice(2)
  if (mode === '--create') { createFixture(path.resolve(arg)); return }
  if (mode === '--watch') { await verifyWatcher(); return }
  if (mode === '--query') { await verifyWatcher(); await measure(path.resolve(arg), report); return }
  const fixture = fs.mkdtempSync(path.join(os.tmpdir(), 'loomgit-history-'))
  try { await verifyWatcher(); createFixture(fixture); await measure(fixture) }
  finally { fs.rmSync(fixture, {recursive:true, force:true, maxRetries:5}) }
}
main().catch(error => { console.error(error); process.exitCode = 1 })
