import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { streamEvents } from '../src/services/observe'

const headers = { 'content-type': 'text/event-stream; charset=utf-8' }
const send = vi.fn()
const state = vi.fn()
beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('fetch', send.mockReset())
  state.mockReset()
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it.each([401, 403])('stops after %i', async status => {
  send.mockResolvedValue(new Response(null, { status }))
  const stop = streamEvents(vi.fn(), state)
  await vi.advanceTimersByTimeAsync(60000)
  expect(state.mock.calls.flat()).toEqual(['connecting', status === 401 ? 'unauthorized' : 'forbidden'])
  expect(send).toHaveBeenCalledOnce()
  stop()
})

it.each([new Response('html'), new Response(null, { headers }), new Response(null, { status: 404 })])(
  'stops on an invalid stream response', async response => {
    send.mockResolvedValue(response)
    const stop = streamEvents(vi.fn(), state)
    await vi.advanceTimersByTimeAsync(60000)
    expect(state).toHaveBeenLastCalledWith('failed')
    expect(send).toHaveBeenCalledOnce()
    stop()
  },
)

it('backs off after transient errors and EOF, then resets after 30s', async () => {
  let close!: () => void
  const body = new ReadableStream({ start(c) { close = () => c.close() } })
  send.mockResolvedValueOnce(new Response(null, { status: 429 }))
    .mockResolvedValueOnce(new Response(null, { status: 503 }))
    .mockRejectedValueOnce(new Error('offline'))
    .mockImplementation(() => new Response('', { headers }))
  const stop = streamEvents(vi.fn(), state)
  await vi.advanceTimersByTimeAsync(0)
  expect(state.mock.calls.flat()).toEqual(['connecting', 'retrying'])
  for (const delay of [1, 2, 4, 8, 16, 30, 30]) {
    const count = send.mock.calls.length
    await vi.advanceTimersByTimeAsync(delay * 1000 - 1)
    expect(send).toHaveBeenCalledTimes(count)
    await vi.advanceTimersByTimeAsync(1)
    expect(send).toHaveBeenCalledTimes(count + 1)
  }
  send.mockResolvedValueOnce(new Response(body, { headers }))
  await vi.advanceTimersByTimeAsync(60000)
  expect(state).toHaveBeenLastCalledWith('live')
  close()
  await vi.advanceTimersByTimeAsync(0)
  expect(state).toHaveBeenLastCalledWith('retrying')
  const count = send.mock.calls.length
  await vi.advanceTimersByTimeAsync(1000)
  expect(send).toHaveBeenCalledTimes(count + 1)
  stop()
  await vi.advanceTimersByTimeAsync(60000)
  expect(send).toHaveBeenCalledTimes(count + 1)
})

it('parses split frames and cancels the reader on stop', async () => {
  const cancel = vi.fn()
  const event = vi.fn()
  send.mockResolvedValue(new Response(new ReadableStream({
    start(c) {
      for (const text of ['data: invalid\n\ndata: {"to', 'pic":"mail"}\r\n\r\n'])
        c.enqueue(new TextEncoder().encode(text))
    }, cancel,
  }), { headers }))
  const stop = streamEvents(event, state)
  await vi.advanceTimersByTimeAsync(0)
  expect(event).toHaveBeenCalledWith({ topic: 'mail' })
  stop()
  await vi.advanceTimersByTimeAsync(60000)
  expect(cancel).toHaveBeenCalledOnce()
  expect(state).toHaveBeenLastCalledWith('off')
  expect(send).toHaveBeenCalledOnce()
})
