export const palettes = [
  { id: 'dark', label: '暗黑', color: '#080504' },
  { id: 'white', label: '纯白', color: '#ffffff' },
  { id: 'navy', label: '深蓝', color: '#0b1320' },
] as const

export type Palette = typeof palettes[number]['id']
export type Skin = Palette | 'custom'

export interface Appearance {
  palette: Palette
  skin: Skin
  image: Blob | null
}

const initialAppearance: Appearance = { palette: 'dark', skin: 'dark', image: null }
const imageTypes = ['image/jpeg', 'image/png', 'image/webp']
export const imageAccept = imageTypes.join(',')

async function accessAppearance(mode: IDBTransactionMode, value?: Appearance): Promise<Appearance | undefined> {
  const database = await new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open('loomgit-appearance', 1)
    request.onupgradeneeded = () => { request.result.createObjectStore('preferences') }
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
  try {
    return await new Promise<Appearance | undefined>((resolve, reject) => {
      const transaction = database.transaction('preferences', mode)
      const store = transaction.objectStore('preferences')
      const request = value ? store.put(value, 'appearance') : store.get('appearance')
      transaction.oncomplete = () => resolve(value ? undefined : request.result)
      transaction.onabort = () => reject(transaction.error)
    })
  } finally {
    database.close()
  }
}

export async function loadAppearance(): Promise<Appearance> {
  const stored = await accessAppearance('readonly')
  if (!stored || !palettes.some(({ id }) => id === stored.palette)) return initialAppearance
  const image = stored.image instanceof Blob && imageTypes.includes(stored.image.type) ? stored.image : null
  return { palette: stored.palette, skin: stored.skin === 'custom' && image ? 'custom' : stored.palette, image }
}

export async function saveAppearance(value: Appearance) {
  try { await accessAppearance('readwrite', value) }
  catch { throw new Error('无法保存皮肤设置，请检查应用的本地存储后重试。') }
}

export async function prepareBackground(file: File): Promise<Blob> {
  if (!imageTypes.includes(file.type)) throw new Error('请选择 JPG、PNG 或 WebP 图片。')
  if (file.size > 20 * 1024 * 1024) throw new Error('图片超过 20 MB，请选择较小的图片。')

  const bitmap = await createImageBitmap(file).catch(() => {
    throw new Error('无法读取这张图片，请更换文件。')
  })
  try {
    const scale = Math.min(1, 2560 / Math.max(bitmap.width, bitmap.height))
    const canvas = document.createElement('canvas')
    canvas.width = Math.max(1, Math.round(bitmap.width * scale))
    canvas.height = Math.max(1, Math.round(bitmap.height * scale))
    const context = canvas.getContext('2d')
    if (!context) throw new Error('无法处理图片，请重试。')
    context.drawImage(bitmap, 0, 0, canvas.width, canvas.height)
    return await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob((image) => {
        if (image) resolve(image)
        else reject(new Error('无法处理图片，请更换文件。'))
      }, 'image/webp', 0.88)
    })
  } finally {
    bitmap.close()
  }
}
