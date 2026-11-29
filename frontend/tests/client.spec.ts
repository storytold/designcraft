import { test, expect } from '@playwright/test';
import { ApiClient, ApiError, bytes, canonical } from '../src/api/client';

const original = globalThis.fetch;
test.afterEach(() => {
  globalThis.fetch = original;
});

test('authentication stays in the header and request bodies use JSON', async () => {
  let sent: RequestInit = {};
  globalThis.fetch = async (path, init) => {
    expect(path).toBe('/api/projects');
    sent = init || {};
    return Response.json({ id: 'synthetic' }, { status: 201 });
  };
  const result = await new ApiClient('local-test-token').send('/api/projects', {
    name: 'Synthetic',
  });
  expect(result).toEqual({ id: 'synthetic' });
  expect(new Headers(sent.headers).get('Authorization')).toBe('Bearer local-test-token');
  expect(new Headers(sent.headers).get('Content-Type')).toBe('application/json');
  expect(sent.body).toBe('{"name":"Synthetic"}');
});

test('download URLs cannot forward the bearer token to another origin', async () => {
  let called = false;
  globalThis.fetch = async () => {
    called = true;
    return Response.json({});
  };
  const client = new ApiClient('local-test-token');
  for (const path of [
    'https://example.invalid/api',
    '//example.invalid/file',
    'data:text/plain,test',
    '/unrelated',
  ]) {
    await expect(client.response(path)).rejects.toThrow('허용되지 않은 API 경로');
  }
  expect(called).toBe(false);
});

test('multipart uploads preserve their boundary and original file', async () => {
  const timeout = AbortSignal.timeout;
  const deadlines: number[] = [];
  AbortSignal.timeout = (milliseconds) => {
    deadlines.push(milliseconds);
    return timeout(milliseconds);
  };
  try {
    globalThis.fetch = async (_path, init) => {
      expect(new Headers(init?.headers).has('Content-Type')).toBe(false);
      const form = init?.body as FormData;
      expect(form.get('type')).toBe('photo');
      expect((form.get('file') as File).name).toBe('synthetic.png');
      return Response.json({ id: 'photo' });
    };
    await new ApiClient().upload('project', 'photo', new File(['synthetic'], 'synthetic.png'));
    expect(deadlines).toEqual([3_720_000]);
  } finally {
    AbortSignal.timeout = timeout;
  }
});

test('large upload limits display in gigabytes', () => {
  expect(bytes(2 * 1024 ** 3)).toBe('2.0 GB');
  expect(bytes(128 * 1024 ** 2)).toBe('128.0 MB');
});

test('version conflict is surfaced without retrying a mutation', async () => {
  let calls = 0;
  globalThis.fetch = async () => {
    calls++;
    return Response.json({ detail: 'version_conflict' }, { status: 409 });
  };
  try {
    await new ApiClient().send('/api/edit-jobs/synthetic/accept', { attempt: 1 });
    throw new Error('unexpected success');
  } catch (error) {
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).status).toBe(409);
  }
  expect(calls).toBe(1);
});

test('authentication and validation errors give readable messages', async () => {
  globalThis.fetch = async () => Response.json({ detail: 'Unauthorized' }, { status: 401 });
  await expect(new ApiClient().get('/api/projects')).rejects.toThrow('Bearer 토큰');
  globalThis.fetch = async () =>
    Response.json(
      { detail: [{ loc: ['body', 'text'], msg: 'invalid source field' }] },
      { status: 422 },
    );
  await expect(new ApiClient().get('/api/projects')).rejects.toThrow('invalid source field');
});

test('a non-JSON proxy failure is not presented as an empty object', async () => {
  globalThis.fetch = async () => new Response('', { status: 502 });
  await expect(new ApiClient().get('/api/projects')).rejects.toThrow('HTTP 502');
});

test('network failure and cancelled requests remain distinguishable', async () => {
  globalThis.fetch = async () => {
    throw new TypeError('Failed to fetch');
  };
  await expect(new ApiClient().get('/api/projects')).rejects.toThrow('서버에 연결할 수 없습니다');
  const controller = new AbortController();
  controller.abort();
  const failure = new DOMException('aborted', 'AbortError');
  globalThis.fetch = async () => {
    throw failure;
  };
  try {
    await new ApiClient().get('/api/projects', controller.signal);
  } catch (error) {
    expect(error).toBe(failure);
  }
});

test('UUIDs from typed article responses match resource IDs in photo checklists', () => {
  expect(canonical('12345678-1234-1234-1234-123456789abc')).toBe(
    '12345678123412341234123456789abc',
  );
});
