import { connect as tcpConnect, type Socket } from 'node:net'
import { setTimeout as delay } from 'node:timers/promises'

/** Why a host operation failed, in the terms the protocol uses to decide retries. */
type FailureCode = 'timeout' | 'interrupted' | 'disconnected'

class HostError extends Error {
  readonly code: FailureCode

  constructor(code: FailureCode, message: string) {
    super(message)
    this.code = code
  }
}

// Stop reading from the socket while this much received data waits to be read.
const HIGH_WATER = 1024 * 1024

interface Stream {
  socket: Socket
  chunks: Buffer[]
  queued: number
  ended: boolean
  failure?: HostError
  wake?: () => void
}

/**
 * Network and time for Neo's WebAssembly session: TCP connections through
 * Node's `net` module and Node's clocks. Read results follow the session's
 * contract: bytes, `null` at the end of the stream, or `undefined` when
 * nothing arrived in time.
 */
export class NeoHost {
  #streams = new Map<number, Stream>()
  #nextId = 1

  connect(host: string, port: number, timeoutMs: number): Promise<number> {
    return new Promise((resolve, reject) => {
      const socket = tcpConnect({ host, port, noDelay: true })
      const timer = setTimeout(() => {
        socket.destroy()
        reject(new HostError('timeout', `Connecting to ${host}:${port} timed out`))
      }, timeoutMs)
      socket.once('error', (error) => {
        clearTimeout(timer)
        socket.destroy()
        reject(new HostError('disconnected', `Could not connect to ${host}:${port}: ${error.message}`))
      })
      socket.once('connect', () => {
        clearTimeout(timer)
        socket.removeAllListeners('error')
        const id = this.#nextId++
        this.#streams.set(id, this.#watch(socket))
        resolve(id)
      })
    })
  }

  async read(id: number, maxBytes: number, timeoutMs: number): Promise<Uint8Array | null | undefined> {
    const stream = this.#stream(id)
    if (!stream.queued && !stream.ended && !stream.failure) {
      const arrived = new Promise<void>(resolve => { stream.wake = resolve })
      const timeout = new AbortController()
      await Promise.race([arrived, delay(timeoutMs, undefined, { signal: timeout.signal }).catch(() => {})])
      timeout.abort()
      stream.wake = undefined
    }
    if (stream.queued) return this.#take(stream, maxBytes)
    if (stream.failure) throw stream.failure
    return stream.ended ? null : undefined
  }

  write(id: number, bytes: Uint8Array, timeoutMs: number): Promise<void> {
    const stream = this.#stream(id)
    if (stream.failure) return Promise.reject(stream.failure)
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new HostError('timeout', 'Writing to the connection timed out'))
      }, timeoutMs)
      stream.socket.write(bytes, (error) => {
        clearTimeout(timer)
        if (error) reject(new HostError('interrupted', `Writing to the connection failed: ${error.message}`))
        else resolve()
      })
    })
  }

  close(id: number): void {
    this.#streams.get(id)?.socket.destroy()
    this.#streams.delete(id)
  }

  monotonicMs(): number {
    return Math.floor(performance.now())
  }

  unixTimeMs(): number {
    return Date.now()
  }

  sleep(ms: number): Promise<void> {
    return delay(ms)
  }

  #watch(socket: Socket): Stream {
    const stream: Stream = { socket, chunks: [], queued: 0, ended: false }
    socket.on('data', (chunk: Buffer) => {
      stream.chunks.push(chunk)
      stream.queued += chunk.length
      if (stream.queued >= HIGH_WATER) socket.pause()
      stream.wake?.()
    })
    socket.on('end', () => {
      stream.ended = true
      stream.wake?.()
    })
    socket.on('error', (error) => {
      stream.failure = new HostError('interrupted', `The connection failed: ${error.message}`)
      stream.wake?.()
    })
    socket.on('close', () => {
      stream.ended = true
      stream.wake?.()
    })
    return stream
  }

  #take(stream: Stream, maxBytes: number): Uint8Array {
    const parts: Buffer[] = []
    let length = 0
    while (stream.chunks.length && length < maxBytes) {
      const chunk = stream.chunks[0]!
      const part = chunk.subarray(0, maxBytes - length)
      parts.push(part)
      length += part.length
      if (part.length === chunk.length) stream.chunks.shift()
      else stream.chunks[0] = chunk.subarray(part.length)
    }
    stream.queued -= length
    if (stream.queued < HIGH_WATER && stream.socket.isPaused()) stream.socket.resume()
    return Buffer.concat(parts, length)
  }

  #stream(id: number): Stream {
    const stream = this.#streams.get(id)
    if (!stream) throw new HostError('disconnected', 'The connection is closed')
    return stream
  }
}
