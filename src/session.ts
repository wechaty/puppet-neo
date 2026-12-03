import { createRequire } from 'node:module'
import { NeoHost } from './host.js'

/** Error message for a session that WeChat no longer accepts. */
export const SESSION_ENDED = 'Neo session ended by WeChat'

export interface SelfProfile {
  nickname: string | null
  alias: string | null
  avatar: string | null
}

export interface IncomingText {
  id: string
  /** Who wrote the message; in a group, the member who posted it. */
  talker: string
  /** The account that received a direct message. */
  listener?: string
  /** The group the message was posted in. */
  room?: string
  text: string
  timestamp: number
}

export interface Session {
  startLogin(): Promise<{ png: string }>
  pollLogin(): Promise<
    | { status: 'pending' | 'scanned' | 'retry' | 'expired' | 'cancelled' | 'rejected' }
    | { status: 'completed', username: string }
  >
  heartbeat(): Promise<{ sync: boolean, intervalMs: number }>
  pollIncoming(): Promise<boolean>
  sync(scene: 1 | 6 | 7): Promise<{ messages: IncomingText[], continuation: boolean }>
  sendText(destination: string, text: string): Promise<{ status: 'accepted' | 'rejected' | 'uncertain' }>
  lookupSelf(): Promise<SelfProfile>
  logout(): Promise<{ accepted: boolean }>
  close(): Promise<void>
}

type Bindings = {
  NeoSession: new (host: NeoHost) => { [K in keyof Session]: (...args: Parameters<Session[K]>) => Promise<string> }
}

/**
 * Open a WeChat session. The protocol runs in WebAssembly, so one build works on
 * every platform Node.js runs on; Node supplies the TCP connections.
 */
export function openSession(): Session {
  const require = createRequire(import.meta.url)
  let bindings: Bindings
  try {
    bindings = require('../wasm/pkg/neo.js') as Bindings
  } catch (error) {
    throw new Error('Neo WebAssembly session missing. Install the package from npm or run npm run build:wasm from a source checkout.', { cause: error })
  }
  const wasm = new bindings.NeoSession(new NeoHost())

  return {
    startLogin: async () => JSON.parse(await wasm.startLogin()),
    pollLogin: async () => JSON.parse(await wasm.pollLogin()),
    heartbeat: async () => JSON.parse(await wasm.heartbeat()),
    pollIncoming: async () => JSON.parse(await wasm.pollIncoming()),
    sync: async (scene) => JSON.parse(await wasm.sync(scene)),
    sendText: async (destination, text) => JSON.parse(await wasm.sendText(destination, text)),
    lookupSelf: async () => JSON.parse(await wasm.lookupSelf()),
    logout: async () => JSON.parse(await wasm.logout()),
    close: async () => { await wasm.close() },
  }
}
