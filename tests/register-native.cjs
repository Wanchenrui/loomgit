// Register the suite-wide shutdown before any original test starts.
const baseline = require.resolve('../app/desktop/git-service.cjs')
const service = require(baseline)
const native = require('./native-service.cjs')
require.cache[baseline].exports = { ...service, createGitService: native.createGitService }
if (process.env.NODE_TEST_CONTEXT) {
  require('node:test').after(native.close)
  if (process.platform === 'win32') {
    const fs = require('node:fs/promises')
    const os = require('node:os')
    const path = require('node:path')
    const rm = fs.rm
    // Windows can briefly retain a just-written file after the last Git command exits.
    fs.rm = (file, options) => {
      if (typeof file === 'string' && path.dirname(file) === os.tmpdir() &&
          /^loomgit-test-[a-z0-9]{6}$/i.test(path.basename(file)) &&
          options?.recursive && options.force && options.maxRetries === undefined) {
        return rm(file, { ...options, maxRetries: 8, retryDelay: 100 })
      }
      return rm(file, options)
    }
  }
}
