// Exercise the packaged host-web UI with a deterministic RPC peer. The forge HTTPS suite checks the providers.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const {chromium} = require('playwright-core')

async function run() {
  const web = path.resolve(process.argv[2] || 'extensions/web/release-0.9.0')
  const viewport = {width:Number(process.env.LOOMGIT_TEST_VIEWPORT_WIDTH || 1130),height:850}
  const repoPath = 'D:/fixture/board'
  const sha = 'a'.repeat(40)
  const snap = {path: repoPath, name:'board', currentBranch:'feature', detached:false, head:sha, defaultRemote:'origin', commits:[],
    branches:[{name:'feature',hash:sha,current:true,remote:false}],remotes:[{name:'origin',url:'https://gitlab.test/group/sub/board.git'}],
    files:[{path:'board.ioc',index:' ',workingDir:'M'}],stashes:[],worktrees:[],ahead:0,behind:0}
  const request = {id:7,title:'复核时钟配置',head:'feature',base:'main',sha,body:'时钟树更新',state:'open'}
  const state = {plugins:[{id:'test',name:'工程插件',source:'repository',trusted:false,enabled:false,executable:true,patterns:['*.ioc'],capabilities:['diff.structured']}],resolved:false}
  const calls = []
  const status = {provider:'gitlab',host:'gitlab.test',project:'group/sub/board',authenticated:true,tlsVerifyDisabled:false,base:'main',branch:'feature',template:'项目模板'}
  const changes = [{key:'RCC.PLL',kind:'modified',old:'72',new:'84'}]
  const patch = 'diff --git a/board.ioc b/board.ioc\n--- a/board.ioc\n+++ b/board.ioc\n@@ -1 +1 @@\n-RCC.PLL=72\n+RCC.PLL=84\n'
  const handlers = {
    initialize:()=>({}), 'repository.open':()=>snap,'repository.snapshot':()=>snap,'recent.list':()=>[], 'recovery.list':()=>[],'changelist.list':()=>({baskets:[],assignments:{}}),
    'repository.diff':()=>({ok:true,text:patch,encoding:'UTF-8',hunks:[],structured:{pluginId:'test',groups:[{name:'RCC 时钟树',changes}],normalizedBefore:'RCC.PLL=72',normalizedAfter:'RCC.PLL=84',rawBefore:'RCC.PLL=72',rawAfter:'RCC.PLL=84'}}),
    'history.graph':()=>({commits:[],nextCursor:null}),'plugin.list':()=>state.plugins,
    'plugin.toggle':p=>{Object.assign(state.plugins[0],p.trusted === undefined ? {enabled:p.enabled} : {trusted:p.trusted});return state.plugins},
    'forge.status':()=>status, 'forge.listRequests':()=>({requests:[request]}),
    'forge.inspectRequest':()=>({request,files:[{path:'board.ioc',patch}],blockingDiscussionsResolved:state.resolved,
      approvals:{required:2,remaining:1,approvedBy:['chen'],rules:[{name:'Owners',required:2,remaining:1}]},
      threads:[{id:'thread1',resolved:state.resolved,notes:[{id:1,author:'owner',body:'建议再检查参数',suggestion:'RCC.PLL=96',path:'board.ioc',line:1,sha}]}]}),
    'forge.pipelines':()=>({pipelines:[{id:22,name:'build',status:'failed',stages:[{name:'编译',jobs:[{id:30,name:'固件',status:'failed'}]},
      {name:'部署',jobs:[{id:31,name:'台架调试',status:'manual'}]}]}]}),
    'forge.jobLog':()=>({log:'build failed at linker'}),'forge.runJob':()=>({}),'forge.applySuggestion':()=>({}),
    'forge.resolveThread':p=>{state.resolved=p.resolved;return {}},'forge.preflight':()=>({allowed:false,checks:[{name:'审批',ok:false,detail:'还需 1 人'}]}),
    'forge.checkoutRequest':()=>({ref:'refs/loomgit/review/7',sha}),'worktree.add':p=>({path:p.path}), 'host.openWorktree':p=>({path:p.path}),
  }
  const browser = await chromium.launch({headless:true,...(process.env.LOOMGIT_BROWSER && {executablePath:process.env.LOOMGIT_BROWSER})})
  try {
    const page = await browser.newPage({viewport})
    page.setDefaultTimeout(15000)
    const exceptions = []
    page.on('pageerror',e=>exceptions.push(String(e)))
    await page.exposeFunction('loomRpc', async frame => {
      if (!frame.jsonrpc) return
      calls.push(frame)
      const handler = handlers[frame.method]
      const reply = handler ? {id:frame.id,result:handler(frame.params)} : {id:frame.id,error:{message:'Unknown fixture method ' + frame.method}}
      await page.evaluate(data => window.dispatchEvent(new MessageEvent('message',{data})),reply)
    })
    await page.addInitScript(repo => {
      window.loomgitRepo=repo
      window.acquireVsCodeApi=()=>({postMessage: frame=>window.loomRpc(frame)})
    }, repoPath)
    await page.route('http://loomgit.test/**', async route => {
      const file=path.resolve(web,'.'+decodeURIComponent(new URL(route.request().url()).pathname))
      if (!file.startsWith(web + path.sep) || !fs.existsSync(file)) return route.abort()
      await route.fulfill({path:file})
    })
    await page.goto('http://loomgit.test/index.html')
    const button = name => page.getByRole('button',{name,exact:true})
    await page.getByRole('table',{name:'RCC 时钟树'}).waitFor()
    await button('原始文本').click()
    await page.getByRole('button',{name:'并排'}).waitFor()
    assert.equal(await page.getByRole('table',{name:'RCC 时钟树'}).count(),0)
    await page.getByText('RCC.PLL=84',{exact:false}).last().waitFor()
    await button('语义视图').click()
    await page.getByRole('cell',{name:'84',exact:true}).waitFor()
    assert.equal(calls.filter(f=>f.method.startsWith('forge.')).length,0)
    if (viewport.width <= 560) {
      const sections = await page.locator('.lg-stack [data-section]').evaluateAll(nodes => nodes.map(n => n.getBoundingClientRect().top))
      assert.equal(sections.length,6)
      assert.equal(new Set(sections).size,1)
    }
    await page.keyboard.press('6')
    await page.getByText('gitlab.test/group/sub/board',{exact:true}).waitFor()
    await page.getByText('插件管理',{exact:true}).first().click()
    const enabled = page.getByRole('checkbox',{name:'启用 工程插件'})
    assert(await enabled.isDisabled())
    await page.getByRole('checkbox',{name:'信任此仓库的 WASM 插件'}).click()
    await enabled.click()
    await page.waitForFunction(()=>document.querySelectorAll('.lg-plugin input:checked').length === 2)
    assert.equal(state.plugins[0].enabled,true)
    await page.getByText('评审与流水线',{exact:true}).first().click()
    await button('加载请求').click()
    await page.getByRole('button',{name:/复核时钟配置/}).click()
    await page.getByText('合并前需解决未完成的讨论。',{exact:true}).waitFor()
    await page.getByText('board.ioc',{exact:true}).last().click()
    await button('评论新行 1').click()
    await page.getByLabel('board.ioc / 新行 1').waitFor()
    await button('应用 Suggestion').click()
    await page.getByText('建议已应用到工作区：board.ioc',{exact:true}).waitFor()
    await button('标记为已解决').click()
    await button('重新打开讨论').waitFor()
    await button('查看流水线').click()
    await button('运行手动任务').click()
    await button('失败日志').click()
    await page.getByText('build failed at linker',{exact:true}).waitFor()
    if (process.argv[3]) await page.screenshot({path: path.resolve(process.argv[3])})
    await button('检出到新工作树审阅').click()
    await page.waitForFunction(()=>document.querySelector('.lg-status')?.textContent.includes('完成'))
    const open=calls.find(f=>f.method==='host.openWorktree')
    assert.equal(open.params.path,repoPath+'-review-7')
    assert.equal(calls.find(f=>f.method==='worktree.add').params.revision,sha)
    const applied = calls.find(f=>f.method==='forge.applySuggestion')
    assert.equal(applied.params.sha,sha);assert.equal(applied.params.startLine,1)
    assert.equal(calls.find(f=>f.method==='forge.runJob').params.job,31)
    await page.keyboard.press('2')
    assert.match(await button('打开评审 7').innerText(), /CI failed/)
    await button('打开评审 7').click()
    await page.getByText('复核时钟配置',{exact:false}).last().waitFor()
    await page.keyboard.press('p')
    await page.getByText('feature：分支保护阻止此操作',{exact:true}).waitFor()
    assert(await button('执行同步发布').isDisabled())
    assert.deepEqual(exceptions,[])
    console.log(JSON.stringify({rpcPeer:'fixture',viewport:page.viewportSize(),rawPatch:true,semanticSwitch:true,explicitTrust:true,reviewNavigation:true,suggestion:true,
      pipelineJobs:true,worktreeCheckout:true,protectedPlan:true,ordinaryViewForgeCalls:0,pageErrors:exceptions}))
  } finally { await browser.close() }
}
run().catch(e=>{console.error(e);process.exitCode=1})
