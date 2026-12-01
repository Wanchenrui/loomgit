import { useEffect, useRef } from 'react'
import * as THREE from 'three'
import type { PlanStep, Snapshot } from './types'

function revision(repo: Snapshot, ref: string): string {
  const match = /^HEAD(?:~(\d+))?$/.exec(ref)
  if (match) {
    let hash = repo.head
    for (let n = Number(match[1] || 0); n > 0 && hash; n--) hash = repo.commits.find((node) => node.hash === hash)?.parents[0] ?? ''
    return hash
  }
  return repo.branches.find((branch) => branch.name === ref)?.hash ?? repo.commits.find((node) => node.hash === ref || node.refs.includes(ref))?.hash ?? ''
}

export default function Sandbox({repo, step}: {repo: Snapshot; step?: PlanStep}) {
  const {commits, currentBranch: branch} = repo
  const push = step?.operation === 'push'
  const target = push ? 'HEAD' : String(step?.params?.target ?? '')
  const from = push ? repo.upstream?.head : repo.head
  const to = target ? revision(repo, target) : ''
  const caption = !step ? '当前提交关系' : push ? '远端引用更新到当前 HEAD' :
    step.operation === 'rebase' ? '提交将在目标基底上重放' : '分支引用移动到目标提交'
  const mount = useRef<HTMLDivElement>(null)
  const nodes = commits.filter((node, i) => i < 8 || node.hash === from || node.hash === to)
  useEffect(() => {
    const host = mount.current
    if (!host || !commits.length) return
    let renderer: THREE.WebGLRenderer
    try { renderer = new THREE.WebGLRenderer({alpha: true, antialias: true}) } catch { return }
    const scene = new THREE.Scene()
    const camera = new THREE.PerspectiveCamera(34, 1, .1, 60)
    const visible = commits.filter((node, i) => i < 8 || node.hash === from || node.hash === to)
    const objects = visible.map((commit, i) => ({
      commit, position: new THREE.Vector3(i - (visible.length - 1) / 2, (commit.lane ?? 0) * .7, (i % 3) * .25)
    }))
    const nodeGeometry = new THREE.SphereGeometry(.15, 16, 12)
    const normal = new THREE.MeshBasicMaterial({color: 0x83b493, wireframe: true})
    const tip = new THREE.MeshBasicMaterial({color: 0xb1f5ad})
    const targetMaterial = new THREE.MeshBasicMaterial({color: 0xedbb80})
    const lineMaterial = new THREE.LineBasicMaterial({color: 0x83b493})
    const lines: THREE.BufferGeometry[] = []
    for (const [i, item] of objects.entries()) {
      const node = new THREE.Mesh(nodeGeometry, item.commit.hash === to ? targetMaterial : i === 0 ? tip : normal)
      node.position.copy(item.position)
      scene.add(node)
      for (const hash of item.commit.parents) {
        const parent = objects.find((entry) => entry.commit.hash === hash)
        if (!parent) continue
        const line = new THREE.BufferGeometry().setFromPoints([item.position, parent.position])
        scene.add(new THREE.Line(line, lineMaterial))
        lines.push(line)
      }
    }
    const origin = objects.find((node) => node.commit.hash === from)
    const destination = objects.find((node) => node.commit.hash === to)
    if (origin && destination && origin !== destination) {
      const lift = new THREE.Vector3(0, .4, 0)
      const link = new THREE.BufferGeometry().setFromPoints([origin.position, origin.position.clone().add(lift), destination.position.clone().add(lift), destination.position])
      scene.add(new THREE.Line(link, targetMaterial))
      lines.push(link)
    }
    host.prepend(renderer.domElement)
    host.dataset.webgl = 'true'
    const draw = () => {
      const width = Math.max(1, host.clientWidth)
      camera.aspect = width / 112
      camera.position.set(0, 2.6, Math.max(5, visible.length * 1.9 / camera.aspect))
      camera.lookAt(0, 0, 0)
      camera.updateProjectionMatrix()
      renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2))
      renderer.setSize(width, 112)
      renderer.render(scene, camera)
    }
    const observer = new ResizeObserver(draw)
    observer.observe(host)
    draw()
    return () => {
      observer.disconnect()
      nodeGeometry.dispose()
      normal.dispose()
      tip.dispose()
      targetMaterial.dispose()
      lines.forEach((line) => line.dispose())
      lineMaterial.dispose()
      renderer.dispose()
      renderer.forceContextLoss()
      renderer.domElement.remove()
      delete host.dataset.webgl
    }
  }, [commits, from, to])
  return <figure className="lg-sandbox"><figcaption>{caption} · <code>{branch}{target && ' → ' + target}</code></figcaption><div ref={mount}>
    <svg viewBox={`0 0 ${Math.max(nodes.length, 1) * 32} 55`} role="img" aria-label="当前提交关系">
      {nodes.flatMap((node, i) => node.parents.map((hash) => {
        const parent = nodes.findIndex((entry) => entry.hash === hash)
        return parent < 0 ? null : <line key={node.hash + hash} x1={16 + i*32} x2={16 + parent*32} y1="28" y2="28" stroke="currentColor"/>
      }))}
      {from && to && from !== to && nodes.some((n) => n.hash === from) && nodes.some((n) => n.hash === to) &&
        <path d={`M ${16 + nodes.findIndex((n) => n.hash === from) * 32} 28 V 12 H ${16 + nodes.findIndex((n) => n.hash === to) * 32} V 28`} stroke="#edbb80" fill="none"/>}
      {nodes.map((node, i) => <circle key={node.hash} cx={16 + i*32} cy="28" r="5" fill={node.hash === to ? '#edbb80' : 'currentColor'}><title>{node.message}</title></circle>)}
    </svg></div></figure>
}
