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
  fs.writeFileSync(file,'first\r\nlast');git('add','.');git('commit','-qm','base')
  fs.writeFileSync(file,'first\r\nchange A\r\nchange B\r\nlast')
  const listener=net.createServer()
  await new Promise(resolve=>listener.listen(0,'127.0.0.1',resolve))
  const port=listener.address().port
  await new Promise(resolve=>listener.close(resolve))
  const child=spawn(path.resolve(process.argv[2]),[repo],{windowsHide:true,env:{...process.env,
    WEBVIEW2_USER_DATA_FOLDER:path.join(temp,'webview'),WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--remote-debugging-port='+port,
    LOOMGIT_STATE_DIR:path.join(temp,'state')}})
  let socket
  async function until(fn,label) {
    const start=Date.now()
    while(Date.now()-start<55000) {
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
    console.log('PASS desktop CLI repository, selected line, multiline commit, discard, trash restore, CRLF and no final newline')
  } finally {
    if(socket?.readyState===1) socket.send(JSON.stringify({id:100000,method:'Runtime.evaluate',params:{expression:"window.__TAURI_INTERNALS__.invoke('plugin:window|close',{label:'main'})"}}))
    socket?.close()
    for(let i=0;child.exitCode===null && i<30;i++)await delay(100)
    if(child.exitCode===null)child.kill()
    try{fs.rmSync(temp,{recursive:true,force:true,maxRetries:10,retryDelay:180})}
    catch(error){console.warn('Test profile cleanup pending:',temp,error.code)}
  }
}
run().catch(error=>{console.error(error);process.exitCode=1})
