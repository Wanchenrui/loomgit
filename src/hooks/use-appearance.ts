import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { loadAppearance, palettes, prepareBackground, saveAppearance, type Appearance, type Skin } from '@/lib/appearance'

export function useAppearance() {
  const [appearance, setAppearance] = useState<Appearance>({ palette: 'dark', skin: 'dark', image: null })
  const [imageUrl, setImageUrl] = useState('')
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const pending = useRef(false)

  useEffect(() => {
    let mounted = true
    void loadAppearance().then((stored) => {
      if (mounted) {
        setAppearance(stored)
        if (stored.image) setImageUrl(URL.createObjectURL(stored.image))
      }
    }).catch(() => {
      if (mounted) setError('无法读取已保存的皮肤设置。')
    }).finally(() => {
      if (mounted) setLoading(false)
    })
    return () => { mounted = false }
  }, [])

  const { palette, skin, image } = appearance
  useLayoutEffect(() => {
    document.documentElement.dataset.skin = skin
    document.querySelector('meta[name="theme-color"]')?.setAttribute('content',
      palettes.find(({ id }) => id === (skin === 'custom' ? 'dark' : palette))?.color ?? palettes[0].color)
  }, [skin, palette])

  useEffect(() => () => {
    if (imageUrl) URL.revokeObjectURL(imageUrl)
  }, [imageUrl])

  async function change(next: () => Promise<Appearance>) {
    if (loading || pending.current) return
    pending.current = true
    setSaving(true)
    setError('')
    try {
      const value = await next()
      await saveAppearance(value)
      setAppearance(value)
      if (value.image !== image) setImageUrl(value.image ? URL.createObjectURL(value.image) : '')
    } catch (error) {
      setError(error instanceof Error ? error.message : '无法更新皮肤设置。')
    } finally {
      pending.current = false
      setSaving(false)
    }
  }

  return {
    skin,
    imageUrl: image ? imageUrl : '',
    loading,
    saving,
    error,
    select: (value: Skin) => {
      if (skin === value || (value === 'custom' && !image)) return
      void change(async () => ({ ...appearance, palette: value === 'custom' ? palette : value, skin: value }))
    },
    upload: (file: File) => change(async () => ({ palette, skin: 'custom', image: await prepareBackground(file) })),
    remove: () => change(async () => ({ palette, skin: palette, image: null })),
  }
}
