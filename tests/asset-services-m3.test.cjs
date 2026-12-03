const {test} = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs/promises')
const os = require('node:os')
const path = require('node:path')
const http = require('node:http')
const {createHash} = require('node:crypto')
const {execFileSync,spawnSync} = require('node:child_process')
const {createSession} = require('./native-service.cjs')

function command(exe,args,options={}) {
  return execFileSync(exe,args,{encoding:'utf8',windowsHide:true,stdio:['ignore','pipe','pipe'],...options}).trim()
}

async function fixture(t) {
  const root=await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()),'loomgit-services-'))
  const repoPath=path.join(root,'repo')
  await fs.mkdir(repoPath)
  const env={...process.env,GIT_CONFIG_GLOBAL:path.join(root,'gitconfig'),GIT_CONFIG_NOSYSTEM:'1',
    GIT_TERMINAL_PROMPT:'0',GCM_INTERACTIVE:'Never',LOOMGIT_STATE_DIR:path.join(root,'state')}
  const git=(...args)=>command('git',['-C',repoPath,...args],{env})
  git('init','-q','-b','main')
  git('config','user.name','M3 Services')
  git('config','user.email','services@loomgit.invalid')
  git('config','core.autocrlf','false')
  git('commit','--allow-empty','-qm','base')
  const sessions=[]
  async function open(extra={}) {
    const session=createSession({env:{...env,...extra}})
    sessions.push(session)
    await session.rpc('repository.open',{repoPath})
    return (method,params={})=>session.rpc(method,{repoPath,...params})
  }
  t.after(async()=>{
    for (const session of sessions) await session.close()
    await fs.rm(root,{recursive:true,force:true,maxRetries:8,retryDelay:150})
  })
  return {root,repoPath,git,env,open}
}

test('signed tag RPC produces an SSH signature independently verified by Git',async t=>{
  const r=await fixture(t)
  const key=path.join(r.root,'signing-key')
  command('ssh-keygen',['-q','-t','ed25519','-N','','-C','services@loomgit.invalid','-f',key])
  const publicKey=(await fs.readFile(key+'.pub','utf8')).trim()
  const signers=path.join(r.root,'allowed-signers')
  await fs.writeFile(signers,'services@loomgit.invalid '+publicKey+'\n')
  r.git('config','gpg.format','ssh')
  r.git('config','user.signingKey',key)
  r.git('config','gpg.ssh.allowedSignersFile',signers)
  const call=await r.open()
  const head=r.git('rev-parse','HEAD')
  await call('tag.create',{kind:'signed',name:'signed-asset',message:'Verified offline release',revision:head})
  const [tag]=await call('tag.list')
  assert.equal(tag.name,'signed-asset')
  assert.equal(tag.type,'tag')
  assert.equal(r.git('rev-parse','signed-asset^{}'),head)
  assert.match(r.git('cat-file','tag',tag.hash),/-----BEGIN SSH SIGNATURE-----/)
  r.git('verify-tag','--','signed-asset')
  await call('tag.delete',tag)
  assert.deepEqual(await call('tag.list'),[])
})

async function lfsServer(t,payload,oid) {
  let lock
  const visited=new Set()
  const server=http.createServer(async(req,res)=>{
    const route=new URL(req.url,'http://localhost')
    const target=req.method+' '+route.pathname
    visited.add(target)
    const json=(status,data)=>{
      res.writeHead(status,{'content-type':'application/vnd.git-lfs+json'})
      res.end(JSON.stringify(data))
    }
    try {
      const chunks=[]
      for await (const part of req) chunks.push(part)
      const body=chunks.length?JSON.parse(Buffer.concat(chunks).toString()):{}
      if(target==='POST /lfs/locks') {
        if(lock) return json(409,{message:'already locked',lock})
        lock={id:'fixture-lock',path:body.path,locked_at:new Date().toISOString(),owner:{name:'M3 Services'}}
        return json(201,{lock})
      }
      if(target==='GET /lfs/locks') {
        const filter=route.searchParams.get('path')
        return json(200,{locks:lock&&(!filter||filter===lock.path)?[lock]:[]})
      }
      if(target==='POST /lfs/locks/verify') return json(200,{ours:lock?[lock]:[],theirs:[]})
      if(target==='POST /lfs/locks/fixture-lock/unlock'&&lock) {
        const released=lock;lock=undefined
        return json(200,{lock:released})
      }
      if(target==='POST /lfs/objects/batch'&&body.operation==='download'&&body.objects.every(o=>o.oid===oid)) {
        return json(200,{transfer:'basic',objects:[{oid,size:payload.length,actions:{download:{href:url+'/object/'+oid}}}]})
      }
      if(target==='GET /object/'+oid) {
        res.writeHead(200,{'content-type':'application/octet-stream','content-length':payload.length})
        return res.end(payload)
      }
      return json(404,{message:'Unknown fixture route '+target})
    } catch(error) {
      return json(400,{message:error.message})
    }
  })
  await new Promise((resolve,reject)=>server.once('error',reject).listen(0,'127.0.0.1',resolve))
  t.after(()=>new Promise(resolve=>{server.close(resolve);server.closeAllConnections()}))
  const url='http://127.0.0.1:'+server.address().port
  return {url,visited}
}

test('real Git LFS pulls pointer bytes and locks, lists, unlocks through the local HTTP API',async t=>{
  const r=await fixture(t)
  const payload=Buffer.from([0,1,9,31,201,250,255])
  const oid=createHash('sha256').update(payload).digest('hex')
  const {url,visited}=await lfsServer(t,payload,oid)
  r.git('remote','add','origin',url+'/repo.git')
  r.git('config','lfs.url',url+'/lfs')
  r.git('lfs','install','--local')
  const name='board rev.bin'
  r.git('lfs','track','*.bin')
  await fs.writeFile(path.join(r.repoPath,name),payload)
  r.git('add','--','.gitattributes',name)
  r.git('commit','-qm','firmware asset')
  const pointer=r.git('show','HEAD:'+name)+'\n'
  assert.ok(pointer.includes('oid sha256:'+oid))
  const call=await r.open()
  const info=await call('lfs.status')
  assert.equal(info.available,true)
  assert.match(info.version,/git-lfs\//)
  assert.deepEqual(info.files,[name])
  await call('lfs.lock',{path:name})
  const listed=await call('lfs.locks')
  assert.equal(listed.available,true)
  assert.equal(listed.locks.length,1)
  assert.equal(listed.locks[0].path,name)
  assert.equal(listed.locks[0].id,'fixture-lock')
  await call('lfs.unlock',{path:name})
  assert.deepEqual((await call('lfs.locks')).locks,[])
  await fs.rm(path.join(r.repoPath,'.git','lfs','objects',oid.slice(0,2),oid.slice(2,4),oid))
  await fs.writeFile(path.join(r.repoPath,name),pointer)
  await call('lfs.pull')
  assert.deepEqual(await fs.readFile(path.join(r.repoPath,name)),payload)
  for(const route of ['POST /lfs/locks','GET /lfs/locks','POST /lfs/locks/fixture-lock/unlock',
    'POST /lfs/objects/batch','GET /object/'+oid]) assert.ok(visited.has(route),route)
})

test('Git without the LFS executable degrades read-only status and rejects lock writes',async t=>{
  const r=await fixture(t)
  const bin=path.join(r.root,'git-only')
  await fs.mkdir(bin)
  let realGit
  if(process.platform==='win32'){
    const location=r.git('--exec-path')
    const nativeBin=path.resolve(location,'..','..','bin')
    realGit=path.join(nativeBin,'git.exe')
    for(const dll of (await fs.readdir(nativeBin)).filter(f=>f.toLowerCase().endsWith('.dll'))) {
      await fs.copyFile(path.join(nativeBin,dll),path.join(bin,dll))
    }
  } else {
    realGit=command('which',['git'])
  }
  const executable=path.join(bin,path.basename(realGit))
  await fs.copyFile(realGit,executable)
  const env={GIT_EXEC_PATH:bin}
  // Windows environment variables are case-insensitive; preserve the actual PATH spelling.
  const pathKey=Object.keys(r.env).find(k=>k.toLowerCase()==='path') || 'PATH'
  env[pathKey]=bin
  const absent=spawnSync(executable,['-C',r.repoPath,'lfs','version'],{env:{...r.env,...env},encoding:'utf8',windowsHide:true})
  assert.equal(command(executable,['--version'],{env:{...r.env,...env}}).startsWith('git version '),true)
  assert.match(absent.stderr,/not a git command/i)
  const call=await r.open(env)
  assert.deepEqual(await call('lfs.status'),{available:false})
  assert.deepEqual(await call('lfs.locks'),{available:false})
  await assert.rejects(call('lfs.lock',{path:'board.bin'}),/未安装 Git LFS/)
})

test('manual bisect accepts skip, good and bad marks and resets the original branch',async t=>{
  const r=await fixture(t)
  const commits=[r.git('rev-parse','HEAD')]
  for(let i=1;i<=8;i++){
    r.git('commit','--allow-empty','-qm','revision '+i)
    commits.push(r.git('rev-parse','HEAD'))
  }
  const call=await r.open()
  await call('bisect.start',{bad:commits[8],good:commits[0]})
  const start=await call('bisect.status')
  assert.equal(start.head,commits[4])
  await call('bisect.mark',{mark:'skip'})
  const marks=new Set()
  for(let step=0;step<8;step++){
    const status=await call('bisect.status')
    if(status.finished)break
    const index=commits.indexOf(status.head)
    assert.ok(index>0&&index<8)
    const mark=index<6?'good':'bad'
    marks.add(mark)
    await call('bisect.mark',{mark})
  }
  const final=await call('bisect.status')
  assert.equal(final.finished,true)
  assert.match(final.log,new RegExp("# first (?:bad|'bad') commit: \\["+commits[6]+"\\]"))
  assert.ok(marks.has('good')&&marks.has('bad'))
  assert.ok(final.log.includes('git bisect skip '+commits[4]))
  await call('bisect.reset')
  assert.equal((await call('bisect.status')).active,false)
  assert.equal(r.git('branch','--show-current'),'main')
  assert.equal(r.git('rev-parse','HEAD'),commits[8])
})
