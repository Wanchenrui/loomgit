export interface UpdateState {
  currentVersion: string
  mode: 'development' | 'installed' | 'portable'
  status: 'idle' | 'checking' | 'current' | 'available' | 'downloading' | 'ready' | 'installing' | 'error'
  version?: string
  percent?: number
  message?: string
}
