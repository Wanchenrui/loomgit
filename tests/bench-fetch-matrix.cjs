const assert = require('node:assert/strict')
const { execFileSync } = require('node:child_process')
const { createHash } = require('node:crypto')
const fs = require('node:fs')
const path = require('node:path')

const [daemon, output] = process.argv.slice(2)
assert.ok(daemon && output, 'Supply a release daemon and a JSON report path')
const digest = file => createHash('sha256').update(fs.readFileSync(file)).digest('hex')
const daemonSha256 = digest(daemon)
const rounds = []
const samples = []
const limitMs = 15

for (const [index, eol] of ['LF', 'LF', 'LF', 'CRLF'].entries()) {
  const raw = execFileSync(process.execPath, [path.join(__dirname, 'bench-native.cjs'), daemon], {
    encoding: 'utf8',
    env: { ...process.env, LOOMGIT_BENCH_SAMPLES: '1', LOOMGIT_BENCH_CRLF: eol === 'CRLF' ? '1' : '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  const result = JSON.parse(raw)
  assert.equal(result.worktreeEol, eol)
  assert.equal(result.fetchActiveThroughLastDiff, true)
  for (const key of ['diffDuringFetchMs', 'editedDiffDuringFetchMs']) {
    const measurements = result[key].samples
    assert.equal(measurements.length, 25)
    assert.ok(measurements.every(value => Number.isFinite(value) && value >= 0))
    samples.push(...measurements)
  }
  rounds.push({ round: index + 1, ...result })
}
assert.equal(digest(daemon), daemonSha256, 'Daemon changed during measurement')
const ordered = [...samples].sort((a, b) => a - b)
const report = {
  daemonSha256, limitMs, samples: samples.length, underLimit: samples.filter(ms => ms < limitMs).length,
  medianMs: (ordered[99] + ordered[100]) / 2, p95Ms: ordered[189], maxMs: ordered[199], rounds,
}
fs.writeFileSync(output, JSON.stringify(report, null, 2) + '\n')
console.log(report.underLimit + '/' + report.samples + ' under ' + limitMs + ' ms, max ' + report.maxMs + ' ms')
assert.equal(report.samples, 200)
assert.equal(report.underLimit, 200, 'Every LF and CRLF diff must complete below 15 ms')
