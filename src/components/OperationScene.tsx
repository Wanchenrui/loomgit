import { useEffect, useRef, useState } from 'react'
import * as THREE from 'three'
import type { OperationId } from '@/types/git'
import { branchColors, operationMap } from '@/data/git-data'

interface OperationSceneProps {
  operation: OperationId
  className?: string
}

interface SceneNode {
  group: THREE.Group
  core: THREE.Mesh<THREE.SphereGeometry, THREE.MeshStandardMaterial>
  ring: THREE.Mesh<THREE.TorusGeometry, THREE.MeshBasicMaterial>
  base: THREE.Vector3
}

const ease = (value: number) => 1 - Math.pow(1 - Math.min(1, Math.max(0, value)), 3)
const phaseOf = (time: number, duration = 4) => (time % duration) / duration
const point = (index: number, lane: number, height = 0) => new THREE.Vector3((index - 2.2) * 1.05, height, (lane - 1) * 1.12)

export function OperationScene({ operation, className = '' }: OperationSceneProps) {
  const mountRef = useRef<HTMLDivElement>(null)
  const [failed, setFailed] = useState(false)

  useEffect(() => {
    const mount = mountRef.current
    if (!mount) return
    let renderer: THREE.WebGLRenderer
    let disposed = false
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, powerPreference: 'low-power' })
    } catch {
      queueMicrotask(() => { if (!disposed) setFailed(true) })
      return () => { disposed = true }
    }
    queueMicrotask(() => { if (!disposed) setFailed(false) })
    const motion = window.matchMedia('(prefers-reduced-motion: reduce)')
    const scene = new THREE.Scene()
    const camera = new THREE.PerspectiveCamera(34, 1, 0.1, 80)
    camera.position.set(0, 4.6, 8.2)
    camera.lookAt(0, -0.1, 0)
    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 1.5))
    renderer.setClearColor(0x000000, 0)
    renderer.outputColorSpace = THREE.SRGBColorSpace
    renderer.toneMapping = THREE.ACESFilmicToneMapping
    renderer.toneMappingExposure = 1.15
    renderer.domElement.setAttribute('aria-hidden', 'true')
    renderer.domElement.dataset.scene = operation
    mount.appendChild(renderer.domElement)

    scene.add(new THREE.HemisphereLight(0xe9e7e2, 0x181412, 2.2))
    const key = new THREE.DirectionalLight(0xffe4c2, 3.2)
    key.position.set(-3, 7, 5)
    scene.add(key)
    const rim = new THREE.DirectionalLight(0x8ab2d1, 2.4)
    rim.position.set(5, 2, -4)
    scene.add(rim)
    const grid = new THREE.GridHelper(11, 14, 0x4a4134, 0x2b251f)
    grid.position.y = -0.72
    const gridMaterial = grid.material as THREE.Material
    gridMaterial.transparent = true
    gridMaterial.opacity = 0.42
    scene.add(grid)

    const world = new THREE.Group()
    world.rotation.x = -0.06
    scene.add(world)
    const baseGroup = new THREE.Group()
    const remoteGroup = new THREE.Group()
    const workingGroup = new THREE.Group()
    const effectGroup = new THREE.Group()
    const ghostGroup = new THREE.Group()
    world.add(baseGroup, remoteGroup, workingGroup, effectGroup, ghostGroup)

    const makeNode = (color: string, radius = 0.18, parent = baseGroup, index = 0, lane = 1): SceneNode => {
      const group = new THREE.Group()
      const base = point(index, lane)
      group.position.copy(base)
      const core = new THREE.Mesh(
        new THREE.SphereGeometry(radius, 24, 18),
        new THREE.MeshStandardMaterial({ color, emissive: color, emissiveIntensity: 0.3, roughness: 0.28, metalness: 0.15 }),
      )
      const ring = new THREE.Mesh(
        new THREE.TorusGeometry(radius * 1.55, 0.015, 8, 40),
        new THREE.MeshBasicMaterial({ color, transparent: true, opacity: 0.58 }),
      )
      ring.rotation.x = Math.PI / 2
      group.add(core, ring)
      parent.add(group)
      return { group, core, ring, base }
    }
    const connect = (a: THREE.Vector3, b: THREE.Vector3, color: string, parent = baseGroup, bend = 0) => {
      const middle = a.clone().lerp(b, 0.5)
      middle.y += bend
      const curve = new THREE.CatmullRomCurve3([a, middle, b])
      const mesh = new THREE.Mesh(
        new THREE.TubeGeometry(curve, 24, 0.032, 7, false),
        new THREE.MeshStandardMaterial({ color, emissive: color, emissiveIntensity: 0.24, roughness: 0.5 }),
      )
      parent.add(mesh)
      return mesh
    }

    const mainNodes = Array.from({ length: 4 }, (_, index) => makeNode(branchColors.green, 0.18, baseGroup, index, 1))
    mainNodes.slice(1).forEach((node, index) => connect(mainNodes[index].base, node.base, branchColors.green))
    const featureNodes = [makeNode(branchColors.pink, 0.17, baseGroup, 2, 0), makeNode(branchColors.pink, 0.17, baseGroup, 3, 0)]
    connect(mainNodes[1].base, featureNodes[0].base, branchColors.pink, baseGroup, 0.12)
    connect(featureNodes[0].base, featureNodes[1].base, branchColors.pink)
    const remoteNodes = Array.from({ length: 4 }, (_, index) => makeNode(branchColors.blue, 0.14, remoteGroup, index, 2))
    remoteNodes.slice(1).forEach((node, index) => connect(remoteNodes[index].base, node.base, branchColors.blue, remoteGroup))

    const headRing = new THREE.Mesh(
      new THREE.TorusGeometry(0.33, 0.028, 10, 48),
      new THREE.MeshBasicMaterial({ color: branchColors.yellow, transparent: true, opacity: 0.95 }),
    )
    headRing.rotation.x = Math.PI / 2
    headRing.position.copy(mainNodes[3].base)
    baseGroup.add(headRing)

    const workCubes = Array.from({ length: 5 }, (_, index) => {
      const cube = new THREE.Mesh(
        new THREE.BoxGeometry(0.17, 0.17, 0.17),
        new THREE.MeshStandardMaterial({ color: index % 2 ? branchColors.orange : branchColors.yellow, roughness: 0.35 }),
      )
      cube.position.set((index - 2) * 0.38, -0.25 + (index % 2) * 0.16, 2.05)
      cube.rotation.set(index * 0.3, index * 0.5, index * 0.2)
      workingGroup.add(cube)
      return cube
    })
    const stashBox = new THREE.Mesh(
      new THREE.BoxGeometry(1.2, 0.16, 0.72),
      new THREE.MeshStandardMaterial({ color: branchColors.teal, transparent: true, opacity: 0.42, roughness: 0.4 }),
    )
    stashBox.position.set(0, 0.68, 1.85)
    workingGroup.add(stashBox)

    const newCommit = makeNode(branchColors.green, 0.22, effectGroup, 4, 1)
    connect(mainNodes[3].base, newCommit.base, branchColors.green, effectGroup, 0.1)
    const mergeCommit = makeNode(branchColors.orange, 0.23, effectGroup, 4, 1)
    connect(featureNodes[1].base, mergeCommit.base, branchColors.orange, effectGroup, 0.24)
    const rebaseNodes = [makeNode(branchColors.pink, 0.18, effectGroup, 4, 1), makeNode(branchColors.pink, 0.18, effectGroup, 5, 1)]
    connect(mainNodes[3].base, rebaseNodes[0].base, branchColors.pink, effectGroup)
    connect(rebaseNodes[0].base, rebaseNodes[1].base, branchColors.pink, effectGroup)
    const copiedCommit = makeNode(branchColors.yellow, 0.21, effectGroup, 4, 1)
    const inverseCommit = makeNode(branchColors.green, 0.22, effectGroup, 4, 1)
    const rescueNode = makeNode(branchColors.teal, 0.21, effectGroup, 2, 2)
    const ghostNodes = [makeNode(branchColors.pink, 0.17, ghostGroup, 2, 0), makeNode(branchColors.pink, 0.17, ghostGroup, 3, 0)]
    ghostNodes.forEach((node) => {
      node.core.material.transparent = true
      node.core.material.opacity = 0.22
      node.ring.material.opacity = 0.18
    })
    const flowNodes = Array.from({ length: 3 }, (_, index) => makeNode(branchColors.blue, 0.075 + index * 0.012, effectGroup, index, 2))

    const allEffects = [newCommit, mergeCommit, ...rebaseNodes, copiedCommit, inverseCommit, rescueNode, ...flowNodes]
    const setOnly = (visible: SceneNode[] = []) => {
      allEffects.forEach((node) => { node.group.visible = visible.includes(node) })
      effectGroup.children.forEach((child) => {
        if (child instanceof THREE.Mesh && child.geometry instanceof THREE.TubeGeometry) child.visible = false
      })
    }
    const showConnectionsFor = (node: SceneNode) => {
      effectGroup.children.forEach((child) => {
        if (child instanceof THREE.Mesh && child.geometry instanceof THREE.TubeGeometry) {
          const positions = child.geometry.parameters.path.getPoints(24)
          child.visible = positions.some((position) => position.distanceTo(node.base) < 0.01)
        }
      })
    }

    const setup = () => {
      remoteGroup.visible = ['fetch', 'push', 'pull'].includes(operation)
      workingGroup.visible = ['commit', 'stash', 'stash-pop'].includes(operation)
      ghostGroup.visible = ['rebase', 'reset-soft', 'reset-hard', 'reflog', 'recovery'].includes(operation)
      setOnly()
      featureNodes.forEach((node) => { node.group.visible = true })
      newCommit.core.material.color.set(branchColors.green)
      if (operation === 'commit') { setOnly([newCommit]); showConnectionsFor(newCommit) }
      if (operation === 'branch') { setOnly([newCommit]); newCommit.group.position.copy(point(4, 0)) }
      if (operation === 'merge' || operation === 'pull') { setOnly([mergeCommit]); showConnectionsFor(mergeCommit) }
      if (operation === 'rebase') { setOnly(rebaseNodes); featureNodes.forEach((node) => { node.group.visible = false }) }
      if (operation === 'cherry-pick') setOnly([copiedCommit])
      if (operation === 'revert') { setOnly([inverseCommit]); showConnectionsFor(inverseCommit) }
      if (operation === 'recovery' || operation === 'reflog') setOnly([rescueNode])
      if (operation === 'fetch' || operation === 'push') setOnly(flowNodes)
      if (operation === 'stash' || operation === 'stash-pop') setOnly([])
      if (operation === 'reset-soft' || operation === 'reset-hard') {
        ghostGroup.visible = true
        ghostNodes.forEach((node, index) => node.group.position.copy(mainNodes[index + 2].base))
      }
    }
    setup()

    const resize = () => {
      const width = Math.max(1, mount.clientWidth)
      const height = Math.max(1, mount.clientHeight)
      renderer.setSize(width, height, false)
      camera.aspect = width / height
      camera.updateProjectionMatrix()
    }
    const observer = new ResizeObserver(resize)
    observer.observe(mount)
    resize()

    const animate = (time: number) => {
      const phase = phaseOf(time)
      const wave = Math.sin(phase * Math.PI * 2)
      const travel = ease(phase < 0.82 ? phase / 0.82 : 1)
      world.rotation.y = -0.1 + wave * 0.025
      headRing.rotation.z = time * 0.35
      mainNodes.forEach((node, index) => { node.ring.scale.setScalar(1 + Math.sin(time * 1.4 + index) * 0.06) })
      newCommit.group.scale.setScalar(0.35 + travel * 0.65)
      mergeCommit.group.scale.setScalar(0.72 + Math.sin(Math.min(1, phase * 1.4) * Math.PI) * 0.28)
      inverseCommit.group.scale.setScalar(0.25 + travel * 0.75)
      inverseCommit.ring.rotation.z = -time * 1.2
      rescueNode.group.scale.setScalar(0.4 + travel * 0.6)
      rescueNode.group.position.y = rescueNode.base.y + Math.sin(travel * Math.PI) * 0.55

      if (operation === 'commit') {
        workCubes.forEach((cube, index) => {
          const start = new THREE.Vector3((index - 2) * 0.38, -0.25 + (index % 2) * 0.16, 2.05)
          cube.position.copy(start.lerp(newCommit.base, travel))
          cube.scale.setScalar(1 - travel * 0.72)
          cube.rotation.y += 0.012
        })
      }
      if (operation === 'stash' || operation === 'stash-pop') {
        workCubes.forEach((cube, index) => {
          const start = new THREE.Vector3((index - 2) * 0.38, -0.25 + (index % 2) * 0.16, 2.05)
          const target = stashBox.position.clone().add(new THREE.Vector3((index - 2) * 0.15, 0.2, 0))
          const amount = operation === 'stash' ? travel : 1 - travel
          cube.position.copy(start.lerp(target, amount))
          cube.rotation.y += 0.01
        })
        stashBox.scale.setScalar(0.9 + Math.sin(phase * Math.PI) * 0.1)
      }
      if (operation === 'fetch' || operation === 'push') {
        flowNodes.forEach((node, index) => {
          const offset = (phase + index * 0.18) % 1
          const amount = operation === 'fetch' ? offset : 1 - offset
          const from = remoteNodes[Math.min(3, index + 1)].base
          const to = mainNodes[Math.min(3, index + 1)].base
          node.group.position.copy(from.clone().lerp(to, ease(amount)))
          node.group.position.y += Math.sin(amount * Math.PI) * 0.55
          node.group.scale.setScalar(Math.sin(amount * Math.PI) * 0.7 + 0.3)
        })
      }
      if (operation === 'rebase') {
        rebaseNodes.forEach((node, index) => {
          const from = featureNodes[index].base
          node.group.position.copy(from.clone().lerp(node.base, travel))
          node.group.position.y += Math.sin(travel * Math.PI) * (0.8 + index * 0.15)
          node.group.scale.setScalar(0.65 + travel * 0.35)
        })
      }
      if (operation === 'cherry-pick') {
        copiedCommit.group.position.copy(featureNodes[1].base.clone().lerp(copiedCommit.base, travel))
        copiedCommit.group.position.y += Math.sin(travel * Math.PI) * 0.85
      }
      if (operation === 'reset-soft' || operation === 'reset-hard') {
        headRing.position.copy(mainNodes[3].base.clone().lerp(mainNodes[2].base, travel))
        ghostNodes.forEach((node) => { node.core.material.opacity = 0.2 + (1 - travel) * 0.65 })
      }
      if (operation === 'switch') {
        headRing.position.copy(mainNodes[3].base.clone().lerp(featureNodes[1].base, travel))
        headRing.position.y += Math.sin(travel * Math.PI) * 0.3
      }
      renderer.render(scene, camera)
    }

    let frame = 0
    const start = performance.now()
    const loop = (now: number) => {
      animate((now - start) / 1000)
      frame = requestAnimationFrame(loop)
    }
    const updateMotion = () => {
      cancelAnimationFrame(frame)
      if (document.hidden) return
      if (motion.matches) animate(2.8)
      else frame = requestAnimationFrame(loop)
    }
    const contextLost = (event: Event) => {
      event.preventDefault()
      cancelAnimationFrame(frame)
      setFailed(true)
    }
    const contextRestored = () => { setFailed(false); updateMotion() }
    motion.addEventListener('change', updateMotion)
    document.addEventListener('visibilitychange', updateMotion)
    renderer.domElement.addEventListener('webglcontextlost', contextLost)
    renderer.domElement.addEventListener('webglcontextrestored', contextRestored)
    updateMotion()
    mount.dataset.ready = 'true'

    return () => {
      cancelAnimationFrame(frame)
      observer.disconnect()
      motion.removeEventListener('change', updateMotion)
      document.removeEventListener('visibilitychange', updateMotion)
      renderer.domElement.removeEventListener('webglcontextlost', contextLost)
      renderer.domElement.removeEventListener('webglcontextrestored', contextRestored)
      scene.traverse((object) => {
        if (object instanceof THREE.Mesh || object instanceof THREE.Line) {
          object.geometry.dispose()
          const materials = Array.isArray(object.material) ? object.material : [object.material]
          materials.forEach((material) => material.dispose())
        }
      })
      renderer.dispose()
      renderer.forceContextLoss()
      renderer.domElement.remove()
    }
  }, [operation])

  const definition = operationMap[operation]
  return (
    <div className={`operation-scene ${className}`} data-palette="dark" role="img" aria-label={`${definition.english} 三维演示：${definition.result}`}>
      <div className="scene-label scene-label-remote">REMOTE</div>
      <div className="scene-label scene-label-local">LOCAL · HEAD</div>
      <div ref={mountRef} className="scene-mount" aria-hidden="true" />
      {failed && (
        <div className="scene-fallback" aria-hidden="true">
          <span className="fallback-line" />
          {[0, 1, 2, 3].map((node) => <span className="fallback-node" key={node} style={{ left: `${18 + node * 21}%` }} />)}
        </div>
      )}
      <div className="scene-caption"><span style={{ backgroundColor: definition.color }} />{definition.result}</div>
    </div>
  )
}
