const { createHash, randomUUID } = require('node:crypto')
const fs = require('node:fs/promises')
const path = require('node:path')

const keyFor = (value) => createHash('sha256').update(value).digest('hex')
const comparable = (value) => process.platform === 'win32' ? path.normalize(value).toLowerCase() : path.normalize(value)

function jsonStore(filename) {
  let pending = Promise.resolve()
  async function read() {
    const file = filename()
    try {
      const value = JSON.parse(await fs.readFile(file, 'utf8'))
      if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('无效的数据结构')
      return value
    } catch (error) {
      if (error.code === 'ENOENT') return {}
      throw new Error(`无法读取 ${path.basename(file)}：${error.message}`)
    }
  }
  function update(edit) {
    const write = pending.then(async () => {
      const data = await read()
      const result = edit(data)
      const file = filename()
      await fs.mkdir(path.dirname(file), { recursive: true })
      const temporary = `${file}.${randomUUID()}.tmp`
      try {
        await fs.writeFile(temporary, JSON.stringify(data, null, 2), { mode: 0o600, flag: 'wx' })
        await fs.rename(temporary, file)
      } finally { await fs.rm(temporary, { force: true }) }
      return result
    })
    pending = write.catch(() => {})
    return write
  }
  return { read: () => pending.then(read), update }
}

function recoveryStore(filename) {
  const store = jsonStore(filename)
  function findKeys(data, repoPath, alias) {
    const paths = new Set([repoPath, alias].filter(Boolean).map(comparable))
    return Object.keys(data).filter((key) => Array.isArray(data[key]) &&
      data[key].some((record) => typeof record?.repoPath === 'string' && paths.has(comparable(record.repoPath))))
  }
  function recordsFor(data, repoPath, alias) {
    return [...new Map(findKeys(data, repoPath, alias).flatMap((key) => data[key])
      .filter((record) => record && typeof record.id === 'string')
      .map((record) => [record.id, { ...record, repoPath }])).values()]
  }
  return {
    async list(repoPath, alias) { return recordsFor(await store.read(), repoPath, alias) },
    async put(record, alias) {
      return store.update((data) => {
        const records = recordsFor(data, record.repoPath, alias)
        const index = records.findIndex((entry) => entry.id === record.id)
        if (index >= 0) records[index] = record
        else records.unshift(record)
        for (const key of findKeys(data, record.repoPath, alias)) delete data[key]
        data[keyFor(record.repoPath)] = records
      })
    },
  }
}

module.exports = { jsonStore, recoveryStore, keyFor }
