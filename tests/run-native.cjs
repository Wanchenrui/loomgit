const path = require('node:path')
const { spawnSync } = require('node:child_process')

// Native journal failures and v0.3.1 history are exercised against real stores below.
const legacyOnly = [
  '^serializes repository mutations across aliases',
  '^serializes history updates',
  '^shares argument previews'
].join('|')
const root = path.resolve(__dirname, '..')
const suites = [
  ['--require', path.join(__dirname, 'register-native.cjs'), '--test-skip-pattern=' + legacyOnly, 'app/tests/git-workbench.test.cjs'],
  ['tests/native.test.cjs', 'tests/legacy.test.cjs', 'tests/daemon-m2.test.cjs'],
  ['tests/assets-m3.test.cjs','tests/asset-services-m3.test.cjs','tests/merge-m3.test.cjs','tests/rebase-m3.test.cjs'],
  ['tests/plugins-m4.test.cjs'],
  ['tests/m5.test.cjs']
]
for (const suite of suites) {
  const result = spawnSync(process.execPath, ['--test', ...suite], { cwd: root, stdio: 'inherit' })
  if (result.error) throw result.error
  if (result.status !== 0) process.exitCode = result.status ?? 1
}
