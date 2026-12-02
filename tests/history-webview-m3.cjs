// Exercise the released desktop WebView2 with the 100,055-commit history-m3.cjs fixture.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const net = require('node:net')
const {spawn, execFileSync} = require('node:child_process')
const {once} = require('node:events')
const {setTimeout:delay} = require('node:timers/promises')
const {chromium} = require('playwright-core')

async function main() {
  const [exe, repo, report] = process.argv.slice(2).map(arg => path.resolve(arg))
  assert(exe && repo, 'node tests/history-webview-m3.cjs <desktop exe> <fixture>')
  const commits = Number(execFileSync('git',['-C',repo,'rev-list','--count','--all'],{encoding:'utf8',windowsHide:true}))
  assert(commits > 100000)
  const scratch = fs.mkdtempSync(path.join(fs.realpathSync.native(os.tmpdir()),'loomgit-graph-webview-'))
  const server = net.createServer()
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  const port = server.address().port
  await new Promise(resolve => server.close(resolve))
  const launched = Date.now()
  const child = spawn(exe,[repo],{windowsHide:true,env:{...process.env,
    WEBVIEW2_USER_DATA_FOLDER:path.join(scratch,'webview'), LOOMGIT_STATE_DIR:path.join(scratch,'state'),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--remote-debugging-address=127.0.0.1 --remote-debugging-port='+port}})
  const stopped = once(child,'close')
  let browser, page
  try {
    const deadline = Date.now()+60000
    while (Date.now()<deadline && !browser) {
      try { browser = await chromium.connectOverCDP('http://127.0.0.1:'+port,{timeout:1500}) }
      catch { await delay(80) }
      if (child.exitCode !== null) throw Error('Desktop exited '+child.exitCode)
    }
    assert(browser,'WebView2 debugger unavailable')
    page = browser.contexts()[0].pages().find(p => p.url().includes('tauri.localhost')) ?? browser.contexts()[0].pages()[0]
    await page.locator('.lg-repo-label').waitFor()
    const measured = await page.evaluate(async ({commits,launched}) => {
      const raf = () => new Promise(resolve => requestAnimationFrame(resolve))
      const wait = async (read, timeout) => {
        const end = performance.now()+timeout
        while (!read()) {
          if (performance.now()>end) throw Error('Graph UI timed out: '+JSON.stringify({
            count:document.querySelector('.lg-graph-scroll')?.dataset.historyCount,
            canvas:document.querySelector('.lg-canvas')?.textContent.slice(0,420),
            scroll:document.querySelector('.lg-graph-scroll')?.scrollTop}))
          await raf()
        }
      }
      const started = performance.now()
      const openToHistoryClickMs = performance.timeOrigin + started - launched
      document.querySelector('[data-section=history]').click()
      await wait(() => {
        const details = [...document.querySelectorAll('details')].find(d => d.querySelector('.lg-smartlog'))
        if (details && !details.open) details.open = true
        return document.querySelector('.lg-graph-row[data-hash]')?.getBoundingClientRect().height > 0
      }, 15000)
      // Two frames include layout and paint of the first populated viewport.
      await raf()
      await raf()
      const firstPaintMs = performance.now()-started
      const readCount = () => Number(document.querySelector('.lg-graph-scroll')?.dataset.historyCount)
      document.querySelector('.lg-history-search input[type=checkbox]').click()
      await raf()
      await wait(() => readCount() >= 250, 10000)
      let scroller = document.querySelector('.lg-graph-scroll')
      async function scrollSample() {
        const times = []
        let renderedFrames = 0, clampedFrames = 0
        const initialRows = readCount()
        for (let i=0; i<181; i++) {
          times.push(await raf())
          const hit = [...scroller.querySelectorAll('[data-hash]')].some(row =>
            row.offsetTop >= scroller.scrollTop && row.offsetTop < scroller.scrollTop + scroller.clientHeight)
          if (hit) renderedFrames++
          const next = scroller.scrollTop + 8*38
          scroller.scrollTop = next
          if (scroller.scrollTop + 1 < next) clampedFrames++
        }
        const deltas = times.slice(1).map((t,i) => t-times[i]).sort((a,b)=>a-b)
        return {fps:1000*(times.length-1)/(times.at(-1)-times[0]), p95FrameMs:deltas[Math.floor(deltas.length*.95)],
          maxFrameMs:deltas.at(-1), renderedFrames,clampedFrames,frames:times.length, initialRows,endRows:readCount()}
      }
      const streaming = await scrollSample()
      while (readCount() < commits) {
        scroller = document.querySelector('.lg-graph-scroll')
        const before = readCount()
        scroller.scrollTop = scroller.scrollHeight
        await wait(() => readCount() > before, 20000)
      }
      assertVisible()
      function assertVisible() {
        const nodes = scroller.querySelectorAll('[data-hash]')
        if (nodes.length > 64 || scroller.querySelectorAll('canvas').length !== 1)
          throw Error('Expected one canvas and bounded DOM; nodes='+nodes.length)
      }
      scroller.scrollTop = Math.floor(commits/2)*38
      for (let i=0; i<5; i++) await raf()
      const full = await scrollSample()
      assertVisible()
      const deepRow = [...scroller.querySelectorAll('[data-hash]')].find(row => row.offsetTop >= scroller.scrollTop)
      const selected = deepRow.dataset.hash
      deepRow.click()
      await wait(() => document.querySelector('.lg-canvas-title code')?.textContent === selected, 10000)
      if (readCount() !== commits) throw Error('Opening a deep commit discarded the loaded graph')
      return {commits:readCount(),selected,firstPaintMs,userAgent:navigator.userAgent,dpr:devicePixelRatio,
        viewport:[window.innerWidth,window.innerHeight],capturedAt:new Date().toISOString(),openToHistoryClickMs,openToFirstGraphMs:openToHistoryClickMs+firstPaintMs,
        ...full, streaming, domRows:scroller.querySelectorAll('[data-hash]').length}
    }, {commits,launched})
    measured.sha256 = require('node:crypto').createHash('sha256').update(fs.readFileSync(exe)).digest('hex')
    console.log(JSON.stringify(measured))
    assert(measured.firstPaintMs<250, 'first graph paint >=250ms')
    assert(measured.fps>=59.5 && measured.p95FrameMs < 18, '60 Hz sustained scrolling')
    assert.equal(measured.renderedFrames, measured.frames)
    assert(measured.streaming.endRows > measured.streaming.initialRows, 'scroll across real RPC pages')
    assert(measured.streaming.fps>=59.5 && measured.streaming.p95FrameMs<18, '60 Hz while streaming pages')
    assert.equal(measured.streaming.renderedFrames, measured.streaming.frames)
    assert.equal(measured.streaming.clampedFrames, 0, 'prefetch must keep up with scrolling')
    if (report) fs.writeFileSync(report,JSON.stringify(measured,null,2)+'\n')
  } finally {
    if (page) await page.evaluate(() => { void window.__TAURI_INTERNALS__.invoke('plugin:window|close',{label:'main'}) }).catch(()=>{})
    if (browser) await browser.close().catch(()=>{})
    for(let i=0; child.exitCode === null && i<30; i++) await delay(100)
    if (child.exitCode === null) child.kill()
    await stopped
    try { fs.rmSync(scratch,{recursive:true,force:true,maxRetries:6,retryDelay:200}) }
    catch (error) { console.warn('Test profile cleanup pending:',scratch,error.code) }
  }
}
main().catch(error=>{console.error(error);process.exitCode=1})
