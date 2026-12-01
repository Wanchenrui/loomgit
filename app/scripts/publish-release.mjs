import { spawnSync } from 'node:child_process'
import { readFile, stat } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const { version, build } = JSON.parse(await readFile(path.join(root, 'package.json'), 'utf8'))
const repository = `${build.publish.owner}/${build.publish.repo}`
const tag = `v${version}`
const releaseDirectory = path.join(root, build.directories.output)
const installer = `LoomGit-Setup-${version}.exe`
const assets = [installer, `${installer}.blockmap`, `LoomGit-${version}-Windows-x64-Portable.zip`, 'latest.yml']
const notes = process.argv[2]

if (!notes) throw new Error('Usage: npm run release:publish -- <release-notes.md>')
if (!(await stat(notes)).isFile()) throw new Error('Release notes must be a file.')
for (const filename of assets) {
  const file = await stat(path.join(releaseDirectory, filename))
  if (!file.isFile() || file.size === 0) throw new Error(`Release asset is missing or empty: ${filename}`)
}
const manifest = await readFile(path.join(releaseDirectory, 'latest.yml'), 'utf8')
if (!manifest.split(/\r?\n/).includes(`version: ${version}`) || !manifest.includes(installer)) {
  throw new Error('latest.yml does not match the current Windows build.')
}

function gh(args, { allowFailure = false, capture = false } = {}) {
  const result = spawnSync(process.env.LOOMGIT_GH || 'gh', [...args, '--repo', repository], {
    cwd: root,
    encoding: 'utf8',
    stdio: capture ? 'pipe' : 'inherit',
    windowsHide: true,
  })
  if (result.error) throw result.error
  if (result.status !== 0 && !allowFailure) throw new Error(`GitHub command failed: gh ${args.slice(0, 2).join(' ')}`)
  return result
}

const existing = gh(['release', 'view', tag, '--json', 'isDraft'], { capture: true, allowFailure: true })
if (existing.status === 0 && !JSON.parse(existing.stdout).isDraft) throw new Error(`${tag} is already published.`)
if (existing.status !== 0) gh(['release', 'create', tag, '--draft', '--title', `LoomGit ${version}`, '--notes-file', path.resolve(notes)])

gh(['release', 'upload', tag, ...assets.map((file) => path.join(releaseDirectory, file)), '--clobber'])
const draft = JSON.parse(gh(['release', 'view', tag, '--json', 'assets,isDraft'], { capture: true }).stdout)
if (!draft.isDraft || assets.some((file) => !draft.assets.some((asset) => asset.name === file && asset.size > 0))) {
  throw new Error('The draft does not contain all required update assets.')
}
gh(['release', 'edit', tag, '--draft=false', '--latest'])
console.log(`https://github.com/${repository}/releases/tag/${tag}`)
