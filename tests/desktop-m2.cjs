// Exercise a packaged desktop build through the same WebView2 controls a user operates.
const fs=require('node:fs')
const os=require('node:os')
const path=require('node:path')
const {spawn,execFileSync}=require('node:child_process')
const {setTimeout:delay}=require('node:timers/promises')
const assert=require('node:assert/strict')
const net=require('node:net')

async function run(){
  const temp=fs.mkdtempSync(path.join(fs.realpathSync.native(os.tmpdir()),'loomgit-desktop-m2-')), repo=path.join(temp,'仓库')
  fs.mkdirSync(repo)
  const git=(...args)=>execFileSync('git',args,{cwd:repo,encoding:'utf8',windowsHide:true})
  git('init','-q');git('config','user.name','LoomGit tests');git('config','user.email','tests@example.invalid')
  git('config','core.autocrlf','false')
  const file=path.join(repo,'control.txt')
  const config = path.join(repo,'board.ioc')
  fs.writeFileSync(config,'GPIO.Pin=PA0\r\nRCC.PLL=4\r\n')
  fs.writeFileSync(file,'first\r\nlast');git('add','.');git('commit','-qm','base')
  fs.writeFileSync(file,'first\r\nchange A\r\nchange B\r\nlast')
  const listener=net.createServer()
  await new Promise(resolve=>listener.listen(0,'127.0.0.1',resolve))
  const port=listener.address().port
  await new Promise(resolve=>listener.close(resolve))
  const report=process.argv[4], trace=path.join(temp,'git-trace.jsonl')
  const child=spawn(path.resolve(process.argv[2]),[repo],{windowsHide:true,env:{...process.env,
    WEBVIEW2_USER_DATA_FOLDER:path.join(temp,'webview'),WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--remote-debugging-port='+port,
    LOOMGIT_STATE_DIR:path.join(temp,'state'),...(report ? {GIT_TRACE2_EVENT:trace} : {})}})
  let socket, linkedSocket
  async function until(fn,label,timeout=55000) {
    const start=Date.now()
    while(Date.now()-start<timeout) {
      if(child.exitCode!==null)throw Error('Desktop exited '+child.exitCode)
      const value=await fn()
      if(value)return value
      await delay(80)
    }
    throw Error('Timed out waiting for '+label)
  }
  try{
    const target=await until(async()=>{try{return (await (await fetch('http://127.0.0.1:'+port+'/json/list')).json()).find(p=>p.type==='page' && p.url.includes('tauri.localhost'))}catch{}},'desktop WebView')
    socket=new WebSocket(target.webSocketDebuggerUrl)
    await new Promise((resolve,reject)=>{socket.onopen=resolve;socket.onerror=reject})
    let seq=0
    const pending=new Map()
    socket.onmessage=e=>{let r=JSON.parse(e.data); if(pending.has(r.id)){pending.get(r.id)(r);pending.delete(r.id)}}
    const call=(method,params)=>new Promise(resolve=>{const id=++seq;pending.set(id,resolve);socket.send(JSON.stringify({id,method,params}))})
    async function js(expression) {
      const reply=await call('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true})
      if(reply.error || reply.result.exceptionDetails)throw Error(JSON.stringify(reply))
      return reply.result.result.value
    }
    await until(()=>js("document.querySelectorAll('.lg-code-line.add').length===2 && !!document.querySelector('.lg-selection-tools button:not(:disabled)')"),'direct-open multi-line diff')
    assert.equal(await js("document.querySelector('.lg-repo-label').title.toLowerCase()"),repo.toLowerCase())
    await js("document.querySelector('.lg-code-line.add').click()")
    assert.match(await js("document.querySelector('.lg-selection-tools').textContent"),/已选 1 行/)
    if(process.argv[3]){
      const shot=await call('Page.captureScreenshot',{format:'png'})
      fs.writeFileSync(process.argv[3],Buffer.from(shot.result.data,'base64'))
    }
    await js("document.querySelector('.lg-code-line.add').dispatchEvent(new KeyboardEvent('keydown',{key:' ',bubbles:true,cancelable:true}))")
    await until(async()=>{
      const alert=await js("document.querySelector('.lg-alert')?.textContent")
      if(alert)throw Error(alert)
      const index=git('show',':control.txt')
      if(index.includes('change A') && index!=='first\r\nchange A\r\nlast') throw Error('Index after action '+JSON.stringify(index))
      return index==='first\r\nchange A\r\nlast'
    },'single-line index')
    await until(()=>js("!document.querySelector('.lg-footer .lg-keys button:nth-child(2)').disabled"),'commit enabled')
    await js("document.querySelector('.lg-footer .lg-keys button:nth-child(2)').click()")
    await until(()=>js("!!document.querySelector('textarea')"),'commit drawer')
    await js("const area=document.querySelector('textarea');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(area,'feat: desktop\\n\\n正文');area.dispatchEvent(new Event('input',{bubbles:true}))")
    await js("document.querySelector('.lg-drawer footer button').click()")
    await until(()=>git('log','-1','--format=%B').includes('正文'),'multiline commit')
    assert.equal(git('show','HEAD:control.txt'),'first\r\nchange A\r\nlast')
    assert.equal(fs.readFileSync(file,'utf8'),'first\r\nchange A\r\nchange B\r\nlast')
    const original = git('hash-object', '--no-filters', '--', 'control.txt').trim()
    await until(() => js("!document.querySelector('.lg-drawer')"), 'commit drawer closed')
    await js("document.querySelector('[data-section=changes]').click()")
    await until(() => js("document.querySelectorAll('.lg-code-line.add').length === 1"), 'remaining worktree line')
    await js("document.querySelector('.lg-code-line.add').click()")
    await until(() => js("document.querySelector('.lg-selection-tools span')?.textContent.includes('1 行')"), 'discard selection')
    await js("document.querySelector('.lg-code-line.add').dispatchEvent(new KeyboardEvent('keydown', {key:'d', bubbles:true, cancelable:true}))")
    await until(async () => {
      const error = await js("document.querySelector('.lg-alert')?.textContent")
      if (error) throw Error(error)
      return git('hash-object', '--no-filters', '--', 'control.txt').trim() === git('rev-parse', 'HEAD:control.txt').trim()
    }, 'discarded worktree bytes')
    const ref = git('for-each-ref', '--format=%(refname)', 'refs/loomgit/trash/').trim()
    assert.match(ref, /^refs\/loomgit\/trash\/[\w-]+$/)
    assert.equal(git('rev-parse', ref + ':data').trim(), original)
    await js("document.querySelector('[data-section=recovery]').click()")
    await until(() => js("(() => { const row = [...document.querySelectorAll('[data-row]')].find(r => r.textContent.includes('control.txt')); row?.click(); return !!row })()"), 'trash entry')
    await until(() => js("(() => { const button = [...document.querySelectorAll('button')].find(b => b.textContent === '恢复原文件' && !b.disabled); button?.click(); return !!button })()"), 'restore button')
    await until(() => git('hash-object', '--no-filters', '--', 'control.txt').trim() === original, 'restored Git worktree bytes')
    await js("document.querySelector('[data-section=changes]').click()")
    await until(()=>js("!!document.querySelector('.lg-code-line.add')"),'restored worktree diff')
    await js("document.querySelector('.lg-toggle button:last-child').click()")
    await until(()=>js("(() => {const b=[...document.querySelectorAll('.lg-patch-block button')].find(b=>b.textContent==='暂存此块'&&!b.disabled);b?.click();return !!b})()"),'split block stage')
    await until(()=>git('show',':control.txt')===fs.readFileSync(file,'utf8'),'split block reached index')
    const linked=path.join(temp,'linked'), cache=path.join(repo,'Debug','main.o')
    fs.mkdirSync(path.dirname(cache));fs.appendFileSync(path.join(repo,'.git','info','exclude'),'\nDebug/\n');fs.writeFileSync(cache,Buffer.from([0,22,33]))
    const stamp=fs.statSync(cache,{bigint:true}).mtimeNs
    await js("document.querySelector('[data-section=shelves]').click()")
    await until(()=>js("!!document.querySelector('.lg-assets input[name=revision]:enabled')"),'worktree form')
    await js(`(() => {
      const request = window.fetch.bind(window)
      window.loomgitWorktreeTimings = []
      window.fetch = async (url, init) => {
        let method
        if (String(url).endsWith('/rpc') && init?.body) {
          try {
            const body = typeof init.body === 'string' ? init.body : new TextDecoder().decode(init.body)
            method = JSON.parse(body).frame?.method
          } catch {}
        }
        const start = performance.timeOrigin + performance.now()
        try { return await request(url, init) }
        finally { if(method) window.loomgitWorktreeTimings.push({method,start,end:performance.timeOrigin + performance.now()}) }
      }
    })()`)
    const clickedAt=Date.now(), addStarted=performance.now()
    await js("document.querySelector('.lg-assets input[type=checkbox]:checked')?.click()")
    await js("(()=>{const input=document.querySelector('.lg-assets input[name=path]');input.value="+JSON.stringify(linked)+";input.form.requestSubmit()})()")
    const selectLinked = "(()=>{const row=[...document.querySelectorAll('[data-row]')].find(r=>r.querySelector('small')?.textContent.replaceAll(String.fromCharCode(92),'/').toLowerCase()==="+JSON.stringify(linked.split(path.sep).join('/').toLowerCase())+");row?.click();return !!row})()"
    await until(async()=>{
      const error=await js("document.querySelector('.lg-alert, .lg-assets [role=alert]')?.textContent")
      if(error)throw Error(error)
      return js(selectLinked)
    },'created worktree row')
    const worktreeAddMs=performance.now()-addStarted
    const checkCache=()=>{
      assert.equal(fs.statSync(cache,{bigint:true}).mtimeNs,stamp)
      assert.deepEqual(fs.readFileSync(cache),Buffer.from([0,22,33]))
    }
    checkCache()
    const openButton="[...document.querySelectorAll('.lg-assets button')].find(b=>b.textContent==='在新窗口打开' && !b.disabled)"
    await until(()=>js("!!("+openButton+")"),'open linked worktree button')
    const nativeWindows="window.__TAURI_INTERNALS__.invoke('plugin:window|get_all_windows')"
    const started=performance.now()
    await js("("+openButton+").click()")
    const label=await until(()=>js("(async()=>{const labels=await "+nativeWindows+";for(const label of labels)if(label.startsWith('worktree-') && await window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible',{label}))return label})()"),'native linked window visible')
    const visibleMs=performance.now()-started
    const visibilityMethod='tauri.isVisible'
    const opened=await until(async()=>{
      const issue=await js("document.querySelector('.lg-alert')?.textContent || document.querySelector('.lg-assets [role=alert]')?.textContent")
      if(issue)throw Error(issue)
      const pages=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json()
      return pages.find(p=>p.id!==target.id && p.type==='page' && p.url.includes('tauri.localhost'))
    },'new desktop worktree window')
    const windowMs=performance.now()-started
    linkedSocket=new WebSocket(opened.webSocketDebuggerUrl)
    await new Promise((resolve,reject)=>{linkedSocket.onopen=resolve;linkedSocket.onerror=reject})
    async function linkedRead(expression){
      const reply=new Promise((resolve,reject)=>{linkedSocket.onmessage=e=>{const r=JSON.parse(e.data);if(r.id===42)resolve(r.result?.result?.value)};linkedSocket.onerror=reject})
      linkedSocket.send(JSON.stringify({id:42,method:'Runtime.evaluate',params:{expression,returnByValue:true,awaitPromise:true}}))
      return reply
    }
    const ownLabel="window.__TAURI_INTERNALS__.metadata.currentWindow.label"
    assert.equal(await linkedRead(ownLabel),label)
    assert.equal(await linkedRead("window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible',{label:"+ownLabel+"})"),true)
    await until(async()=>(await linkedRead("document.querySelector('.lg-repo-label')?.title"))?.toLowerCase()===linked.toLowerCase(),'new window connected to linked repository')
    const repositoryReadyMs=performance.now()-started
    checkCache()
    if(report) {
      const events=fs.readFileSync(trace,'utf8').trim().split(/\r?\n/).map(line=>JSON.parse(line))
      const add=events.find(e=>e.event==='start' && e.argv.includes('worktree') && e.argv.includes('add'))
      const exit=events.find(e=>e.event==='exit' && e.sid===add?.sid)
      assert(add && exit && exit.code===0,'git trace2 recorded worktree add')
      const rpc=(await js("window.loomgitWorktreeTimings")).map(row=>({method:row.method,startMs:row.start-clickedAt,endMs:row.end-clickedAt}))
      const measured={rpc,capturedAt:new Date().toISOString(),sha256:require('node:crypto').createHash('sha256').update(fs.readFileSync(process.argv[2])).digest('hex'),
        gitStartMs:Date.parse(add.time)-clickedAt,gitDurationMs:exit.t_abs*1000,gitExitMs:Date.parse(exit.time)-clickedAt,
        worktreeAddMs,webViewTargetMs:windowMs,visibleMs,openWorktreeVisibleMs:visibleMs,visibilityMethod,repositoryReadyMs,cachePreserved:true}
      fs.writeFileSync(report,JSON.stringify(measured,null,2)+'\n')
      console.log(JSON.stringify(measured))
    }
    assert.ok(visibleMs<2000, 'Native linked window took '+visibleMs.toFixed(1)+' ms')
    await js("("+openButton+").click()")
    await until(()=>js("window.loomgitWorktreeTimings.filter(row=>row.method==='host.openWorktree').length===2 && !!document.querySelector('.lg-assets fieldset:not(:disabled)')"),'reopen completed')
    assert.deepEqual((await js(nativeWindows)).sort(),['main',label].sort())
    await js("window.__TAURI_INTERNALS__.invoke('plugin:window|close',{label:"+JSON.stringify(label)+"})")
    await until(()=>js("("+nativeWindows+").then(labels=>!labels.includes("+JSON.stringify(label)+"))"),'linked window closed')
    await until(()=>js(selectLinked),'select linked worktree for removal')
    const remove="[...document.querySelectorAll('.lg-assets details button')].find(b=>b.textContent.startsWith('确认移除 ') && b.matches(':enabled'))"
    await until(()=>js("!!("+remove+")"),'linked worktree removal enabled')
    await js("("+remove+").click()")
    await until(async()=>{
      const error=await js("document.querySelector('.lg-alert, .lg-assets [role=alert]')?.textContent")
      if(error)throw Error(error)
      return !fs.existsSync(linked)
    },'worktree removed on the first request')
    checkCache()
    if(report) {
      const measured=JSON.parse(fs.readFileSync(report,'utf8'))
      measured.removeAfterCloseAttempts=1
      measured.removedOnFirstAttempt=true
      fs.writeFileSync(report,JSON.stringify(measured,null,2)+'\n')
    }
    // Exercise the combined create-and-open action through the same rendered form.
    const combined=path.join(temp,'combined')
    await until(()=>js("window.loomgitWorktreeTimings.some(row=>row.method==='worktree.remove') && !!document.querySelector('.lg-top-actions button:enabled')"),'worktree removal refreshed')
    await js("document.querySelector('[data-section=shelves]').click()")
    await until(()=>js("(()=>{const row=[...document.querySelectorAll('[data-row]')].find(r=>r.querySelector('small')?.textContent.replaceAll(String.fromCharCode(92),'/').toLowerCase()==="+JSON.stringify(repo.split(path.sep).join('/').toLowerCase())+");row?.click();return !!row})()"),'main worktree after removal')
    await until(()=>js("(()=>{const input=document.querySelector('.lg-assets input[type=checkbox]:enabled'); if(!input)return false; if(!input.checked)input.click(); return true})()"),'combined checkbox enabled')
    await until(()=>js("(()=>{const input=document.querySelector('.lg-assets input[name=path]:enabled'); if(!input || !document.querySelector('.lg-assets input[type=checkbox]:enabled:checked'))return false; input.value="+JSON.stringify(combined)+"; input.form.querySelector('button.lg-primary:enabled').click();return true})()"),'combined submit enabled')
    const combinedLabel=await until(async()=>{
      const error=await js("document.querySelector('.lg-alert, .lg-assets [role=alert]')?.textContent")
      if(error)throw Error(error)
      if(!fs.existsSync(path.join(combined,'.git')))return false
      return js("("+nativeWindows+").then(labels=>labels.find(l=>l!=='main' && l!=="+JSON.stringify(label)+"))")
    },'combined create and open',120000)
    assert.equal(git('-C',combined,'rev-parse','HEAD'),git('rev-parse','HEAD'))
    await until(()=>js("window.loomgitWorktreeTimings.filter(row=>row.method==='host.openWorktree').length===3 && !!document.querySelector('.lg-assets fieldset:not(:disabled)')"),'combined create completed')
    checkCache()
    await js("window.__TAURI_INTERNALS__.invoke('plugin:window|close',{label:"+JSON.stringify(combinedLabel)+"})")
    fs.writeFileSync(config,'RCC.PLL=8\r\nGPIO.Pin=PA0\r\n')
    const bytes = fs.readFileSync(config)
    await js("document.querySelector('[data-section=changes]').click()")
    await until(() => js("(() => {const row = [...document.querySelectorAll('[data-row]')].find(r=>r.textContent.includes('board.ioc')); row?.click(); return !!row})()"),'embedded project file')
    await until(() => js("document.querySelectorAll('.lg-semantic tbody tr').length === 1"),'one semantic change')
    const values = await js("[...document.querySelector('.lg-semantic tbody tr').cells].map(cell=>cell.textContent)")
    assert.deepEqual(values.slice(-3),['修改','4','8'])
    await js("document.querySelector('[aria-label=差异视图] button:last-child').click()")
    await until(() => js("!!document.querySelector('.lg-code-line.add')"),'raw lines of the same file')
    await js("document.querySelector('[aria-label=差异视图] button:first-child').click()")
    await until(() => js("document.querySelectorAll('.lg-semantic tbody tr').length === 1"),'return to semantic view')
    assert.deepEqual(fs.readFileSync(config),bytes)
    if(report) {
      const measured=JSON.parse(fs.readFileSync(report,'utf8'))
      measured.combinedCreateAndOpen=true
      measured.semanticChanges=1
      measured.rawTogglePreservedBytes=true
      fs.writeFileSync(report,JSON.stringify(measured,null,2)+'\n')
    }
    console.log('PASS desktop split stage and worktree window, new WebView in '+windowMs.toFixed(1)+' ms')
    console.log('PASS desktop CLI repository, selected line, multiline commit, discard, trash restore, CRLF and no final newline')
  } finally {
    if(linkedSocket?.readyState===1) linkedSocket.send(JSON.stringify({id:99,method:'Runtime.evaluate',params:{expression:"window.__TAURI_INTERNALS__.invoke('plugin:window|close',{label:window.__TAURI_INTERNALS__.metadata.currentWindow.label})"}}))
    linkedSocket?.close()
    if(socket?.readyState===1) socket.send(JSON.stringify({id:100000,method:'Runtime.evaluate',params:{expression:"window.__TAURI_INTERNALS__.invoke('plugin:window|close',{label:window.__TAURI_INTERNALS__.metadata.currentWindow.label})"}}))
    socket?.close()
    for(let i=0;child.exitCode===null && i<30;i++)await delay(100)
    if(child.exitCode===null)child.kill()
    try{fs.rmSync(temp,{recursive:true,force:true,maxRetries:10,retryDelay:180})}
    catch(error){console.warn('Test profile cleanup pending:',temp,error.code)}
  }
}
run().catch(error=>{console.error(error);process.exitCode=1})
